// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The images of an article, read from the file that the core's cache holds:
//! never from the network, and never larger than the reader can afford.
//!
//! `decode` runs off the GTK thread (a `GdkTexture` is made and read there
//! without a display). The size is read from the header first, so an image of
//! a hundred thousand pixels a side is turned down without being decoded, and
//! one that is merely wide is scaled to [`MAX_WIDTH`] before it is kept.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use relm4::gtk::gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use relm4::gtk::prelude::*;
use relm4::gtk::{gdk, glib};

/// The widest picture that is kept, in pixels; wider ones are scaled down.
pub const MAX_WIDTH: i32 = 1_600;

/// The most pixels that an image may have to be read at all.
pub const MAX_PIXELS: i64 = 36_000_000;

/// Why an image is not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// Its file is missing, or no loader knows what it is.
    Unreadable,
    /// It has more pixels than [`MAX_PIXELS`].
    TooLarge,
    /// A drawing: it may refer to other files, so it is not read.
    Drawing,
}

/// An image decoded, in bytes that cross threads: four of premultiplied
/// alpha for each pixel.
#[derive(Debug, Clone)]
pub struct Decoded {
    bytes: glib::Bytes,
    pub width: i32,
    pub height: i32,
    stride: usize,
}

impl Decoded {
    /// What the picture takes in memory.
    pub fn size(&self) -> u64 {
        u64::try_from(self.bytes.len()).unwrap_or(u64::MAX)
    }

    /// The texture to show; made on the GTK thread.
    pub fn texture(&self) -> gdk::Texture {
        gdk::MemoryTexture::new(
            self.width,
            self.height,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &self.bytes,
            self.stride,
        )
        .upcast()
    }
}

/// The size a picture of `width` by `height` is kept at.
pub fn kept_size(width: i32, height: i32) -> (i32, i32) {
    if width <= MAX_WIDTH {
        return (width, height);
    }
    let scaled = i64::from(height) * i64::from(MAX_WIDTH) / i64::from(width);
    (MAX_WIDTH, i32::try_from(scaled.max(1)).unwrap_or(1))
}

/// Reads the image at `path`, which the core's cache says is of `media_type`.
pub fn decode(path: &Path, media_type: &str) -> Result<Decoded, Problem> {
    if media_type == "image/svg+xml" {
        return Err(Problem::Drawing);
    }
    let (width, height) = header_size(path).ok_or(Problem::Unreadable)?;
    if width == 0 || height == 0 {
        return Err(Problem::Unreadable);
    }
    if i64::from(width) * i64::from(height) > MAX_PIXELS {
        return Err(Problem::TooLarge);
    }
    let texture = gdk::Texture::from_filename(path).map_err(|_| Problem::Unreadable)?;
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8Premultiplied);
    let (bytes, stride) = downloader.download_bytes();
    let (width, height) = (texture.width(), texture.height());
    let (kept_width, kept_height) = kept_size(width, height);
    if (kept_width, kept_height) == (width, height) {
        return Ok(Decoded {
            bytes,
            width,
            height,
            stride,
        });
    }
    let whole = Pixbuf::from_bytes(
        &bytes,
        Colorspace::Rgb,
        true,
        8,
        width,
        height,
        i32::try_from(stride).map_err(|_| Problem::Unreadable)?,
    );
    let scaled = whole
        .scale_simple(kept_width, kept_height, InterpType::Bilinear)
        .ok_or(Problem::Unreadable)?;
    Ok(Decoded {
        bytes: scaled.read_pixel_bytes(),
        width: scaled.width(),
        height: scaled.height(),
        stride: usize::try_from(scaled.rowstride()).map_err(|_| Problem::Unreadable)?,
    })
}

/// The size that the header of the file says. PNG, GIF, JPEG and WebP are read
/// here, a few bytes each, and the decoder is never asked about a picture that
/// is too large. Any other format (BMP, ICO, TIFF, AVIF, JPEG XL...) is asked
/// of gdk-pixbuf, which reads its header only; one that no loader knows is
/// turned down as unreadable, so it is never given to the decoder at all. The
/// orientation of EXIF is not read: the reader of the next stage does it.
pub fn header_size(path: &Path) -> Option<(u32, u32)> {
    let mut file = BufReader::new(File::open(path).ok()?);
    let mut start = [0_u8; 32];
    let read = file.read(&mut start).ok()?;
    let start = &start[..read];
    if start.starts_with(b"\x89PNG\r\n\x1a\n") && start.len() >= 24 {
        let at = |from: usize| {
            u32::from_be_bytes([
                start[from],
                start[from + 1],
                start[from + 2],
                start[from + 3],
            ])
        };
        return Some((at(16), at(20)));
    }
    if start.starts_with(b"GIF8") && start.len() >= 10 {
        let at = |from: usize| u32::from(u16::from_le_bytes([start[from], start[from + 1]]));
        return Some((at(6), at(8)));
    }
    if start.starts_with(b"RIFF") && start.get(8..12) == Some(b"WEBP") {
        return webp_size(start);
    }
    if start.starts_with(b"\xff\xd8") {
        return jpeg_size(&mut file);
    }
    Pixbuf::file_info(path).map(|(_, width, height)| {
        (
            u32::try_from(width).unwrap_or(0),
            u32::try_from(height).unwrap_or(0),
        )
    })
}

/// The size in the first chunk of a WebP: the extended header, the lossless
/// one or the lossy one.
fn webp_size(start: &[u8]) -> Option<(u32, u32)> {
    let chunk = start.get(12..16)?;
    let body = start.get(20..)?;
    let le24 = |at: usize| -> Option<u32> {
        let bytes = body.get(at..at + 3)?;
        Some(u32::from(bytes[0]) | u32::from(bytes[1]) << 8 | u32::from(bytes[2]) << 16)
    };
    match chunk {
        b"VP8X" => Some((le24(4)? + 1, le24(7)? + 1)),
        b"VP8L" => {
            let bits = body.get(..5).filter(|bits| bits[0] == 0x2f)?;
            let width = 1 + (u32::from(bits[1]) | (u32::from(bits[2]) & 0x3f) << 8);
            let height = 1
                + (u32::from(bits[2]) >> 6
                    | u32::from(bits[3]) << 2
                    | (u32::from(bits[4]) & 0x0f) << 10);
            Some((width, height))
        }
        b"VP8 " => {
            let frame = body
                .get(3..10)
                .filter(|frame| frame[..3] == [0x9d, 0x01, 0x2a])?;
            let at = |from: usize| {
                u32::from(u16::from_le_bytes([frame[from], frame[from + 1]])) & 0x3fff
            };
            Some((at(3), at(5)))
        }
        _ => None,
    }
}

/// The size in the first frame header of a JPEG, found by walking its
/// segments from the start; at most as many as a file can have.
fn jpeg_size(file: &mut (impl Read + Seek)) -> Option<(u32, u32)> {
    file.seek(SeekFrom::Start(2)).ok()?;
    for _ in 0..10_000 {
        let mut marker = [0_u8; 2];
        file.read_exact(&mut marker).ok()?;
        if marker[0] != 0xff {
            return None;
        }
        // Fill bytes before a marker, and markers with no length.
        if marker[1] == 0xff || (0xd0..=0xd8).contains(&marker[1]) || marker[1] == 0x01 {
            file.seek(SeekFrom::Current(if marker[1] == 0xff { -1 } else { 0 }))
                .ok()?;
            continue;
        }
        let mut length = [0_u8; 2];
        file.read_exact(&mut length).ok()?;
        let length = i64::from(u16::from_be_bytes(length));
        // The frame headers: not the tables (C4, CC) nor the extension (C8).
        if matches!(marker[1], 0xc0..=0xcf) && !matches!(marker[1], 0xc4 | 0xc8 | 0xcc) {
            let mut frame = [0_u8; 5];
            file.read_exact(&mut frame).ok()?;
            let height = u32::from(u16::from_be_bytes([frame[1], frame[2]]));
            let width = u32::from(u16::from_be_bytes([frame[3], frame[4]]));
            return Some((width, height));
        }
        if marker[1] == 0xda || length < 2 {
            return None;
        }
        file.seek(SeekFrom::Current(length - 2)).ok()?;
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;

    use relm4::gtk;

    use super::*;

    /// A folder of the test's own, that goes with it.
    pub struct Folder(pub PathBuf);

    impl Folder {
        pub fn new() -> Self {
            Self(
                glib::mkdtemp(std::env::temp_dir().join("lectern-pictures.XXXXXX"))
                    .expect("a folder"),
            )
        }

        /// A PNG of this size.
        pub fn png(&self, name: &str, width: i32, height: i32) -> PathBuf {
            let stride = usize::try_from(width).expect("a width") * 4;
            let pixels = vec![0xc0_u8; stride * usize::try_from(height).expect("a height")];
            let texture = gdk::MemoryTexture::new(
                width,
                height,
                gdk::MemoryFormat::R8g8b8a8Premultiplied,
                &glib::Bytes::from_owned(pixels),
                stride,
            );
            let path = self.0.join(name);
            texture.save_to_png(&path).expect("a PNG");
            path
        }

        /// A PNG that goes from blue to green, for a picture to show.
        pub fn gradient(&self, name: &str, width: i32, height: i32) -> PathBuf {
            let (w, h) = (
                usize::try_from(width).expect("a width"),
                usize::try_from(height).expect("a height"),
            );
            let mut pixels = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                for x in 0..w {
                    let (across, down) = (x * 255 / w, y * 255 / h);
                    pixels.extend([
                        u8::try_from(down / 3).unwrap_or(0),
                        u8::try_from(100 + across / 2).unwrap_or(255),
                        u8::try_from(255 - down / 2).unwrap_or(0),
                        255,
                    ]);
                }
            }
            let texture = gdk::MemoryTexture::new(
                width,
                height,
                gdk::MemoryFormat::R8g8b8a8Premultiplied,
                &glib::Bytes::from_owned(pixels),
                w * 4,
            );
            let path = self.0.join(name);
            texture.save_to_png(&path).expect("a PNG");
            path
        }

        pub fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).expect("a file");
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn crc(bytes: &[u8]) -> u32 {
        let mut crc = !0_u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    fn chunk(name: [u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(data.len())
            .expect("small")
            .to_be_bytes()
            .to_vec();
        let mut body = name.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc(&body).to_be_bytes());
        out
    }

    /// A PNG that says it is `width` by `height` pixels and has nothing more:
    /// the header is all that the size takes.
    pub fn png_that_says(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut header = width.to_be_bytes().to_vec();
        header.extend_from_slice(&height.to_be_bytes());
        header.extend_from_slice(&[8, 2, 0, 0, 0]);
        bytes.extend(chunk(*b"IHDR", &header));
        bytes.extend(chunk(*b"IDAT", &[0x78, 0x9c, 0, 0, 0, 0, 0, 0, 0, 0]));
        bytes
    }

    #[gtk::test]
    fn an_image_is_read_at_its_size_and_a_wide_one_is_scaled_down() {
        let folder = Folder::new();

        let small = decode(&folder.png("small.png", 40, 30), "image/png").expect("a small image");
        let wide = decode(&folder.png("wide.png", 3_200, 100), "image/png").expect("a wide image");

        assert_eq!((small.width, small.height), (40, 30));
        assert_eq!((wide.width, wide.height), (MAX_WIDTH, 50));
        assert_eq!(small.size(), 40 * 30 * 4);
        let texture = small.texture();
        assert_eq!((texture.width(), texture.height()), (40, 30));
    }

    #[gtk::test]
    fn an_image_of_a_hundred_thousand_pixels_a_side_is_turned_down_undecoded() {
        let folder = Folder::new();
        let path = folder.file("huge.png", &png_that_says(100_000, 100_000));

        assert_eq!(decode(&path, "image/png").unwrap_err(), Problem::TooLarge);
    }

    #[gtk::test]
    fn what_is_not_an_image_or_is_not_there_is_unreadable() {
        let folder = Folder::new();
        let garbage = folder.file("garbage.png", b"not an image at all");
        let empty = folder.file("empty.png", b"");
        let whole = std::fs::read(folder.png("whole.png", 200, 200)).expect("the file");
        let cut = folder.file("cut.png", &whole[..whole.len() / 2]);
        let lying = folder.file("lying.png", &png_that_says(50, 50));

        for path in [
            &garbage,
            &empty,
            &cut,
            &lying,
            &folder.0.join("missing.png"),
        ] {
            assert_eq!(
                decode(path, "image/png").unwrap_err(),
                Problem::Unreadable,
                "{path:?}"
            );
        }
    }

    #[gtk::test]
    fn a_drawing_is_not_read() {
        let folder = Folder::new();
        let svg = folder.file(
            "a.svg",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"/>",
        );

        assert_eq!(decode(&svg, "image/svg+xml").unwrap_err(), Problem::Drawing);
    }

    #[test]
    fn the_kept_size_never_exceeds_the_width_and_keeps_the_ratio() {
        assert_eq!(kept_size(800, 600), (800, 600));
        assert_eq!(kept_size(3_200, 1_600), (MAX_WIDTH, 800));
        assert_eq!(kept_size(1_000_000, 1), (MAX_WIDTH, 1));
    }

    #[test]
    fn the_header_of_a_png_a_gif_and_a_jpeg_tell_their_size() {
        let folder = Folder::new();
        assert_eq!(
            header_size(&folder.file("a.png", &png_that_says(640, 480))),
            Some((640, 480))
        );
        assert_eq!(
            header_size(&folder.file("a.gif", b"GIF89a\x20\x01\x10\x00\x00\x00")),
            Some((288, 16))
        );
        // SOI, an APP0 segment of 16 bytes, then SOF0 for 300 x 200.
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
        jpeg.extend([0_u8; 14]);
        jpeg.extend([0xff, 0xc0, 0x00, 0x11, 0x08, 0x00, 0xc8, 0x01, 0x2c, 0x03]);
        assert_eq!(header_size(&folder.file("a.jpg", &jpeg)), Some((300, 200)));
        assert_eq!(header_size(&folder.file("b.jpg", &jpeg[..10])), None);
        assert_eq!(header_size(&folder.file("c.jpg", b"\xff\xd8\xff")), None);
    }

    /// A WebP of the three kinds, with the header that says `width` by `height`
    /// and no more than a few bytes of image.
    fn webp(kind: &str, width: u32, height: u32) -> Vec<u8> {
        let mut file = b"RIFF\x30\x00\x00\x00WEBP".to_vec();
        match kind {
            "VP8X" => {
                file.extend(b"VP8X\x0a\x00\x00\x00\x00\x00\x00\x00");
                file.extend(&(width - 1).to_le_bytes()[..3]);
                file.extend(&(height - 1).to_le_bytes()[..3]);
            }
            "VP8L" => {
                file.extend(b"VP8L\x0a\x00\x00\x00\x2f");
                let bits = (width - 1) | (height - 1) << 14;
                file.extend(bits.to_le_bytes());
            }
            _ => {
                file.extend(b"VP8 \x0a\x00\x00\x00\x00\x00\x00\x9d\x01\x2a");
                file.extend(u16::try_from(width).unwrap().to_le_bytes());
                file.extend(u16::try_from(height).unwrap().to_le_bytes());
            }
        }
        file.extend([0_u8; 8]);
        file
    }

    #[test]
    fn the_header_of_a_webp_tells_its_size_in_each_of_its_three_kinds() {
        let folder = Folder::new();
        for kind in ["VP8X", "VP8L", "VP8 "] {
            let path = folder.file("a.webp", &webp(kind, 640, 480));
            assert_eq!(header_size(&path), Some((640, 480)), "{kind}");
        }
        let one = folder.file("b.webp", &webp("VP8X", 16_384, 1));
        assert_eq!(header_size(&one), Some((16_384, 1)));
        // The smallest lossless one that exists, 1 by 1.
        let tiny = b"RIFF\x1a\x00\x00\x00WEBPVP8L\x0d\x00\x00\x00\x2f\x00\x00\x00\x10\x07\x10\x11\x11\x88\x88\xfe\x07\x00";
        assert_eq!(header_size(&folder.file("c.webp", tiny)), Some((1, 1)));
    }

    #[gtk::test]
    fn a_webp_that_lies_about_its_size_is_turned_down_before_the_decoder() {
        let folder = Folder::new();
        for kind in ["VP8X", "VP8L"] {
            let path = folder.file("lie.webp", &webp(kind, 16_383, 16_383));
            let started = std::time::Instant::now();

            let problem = decode(&path, "image/webp").unwrap_err();

            assert_eq!(problem, Problem::TooLarge, "{kind}");
            assert!(started.elapsed() < std::time::Duration::from_millis(500));
        }
    }
}
