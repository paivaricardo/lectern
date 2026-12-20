// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The size of an image, from the first bytes of its file.
//!
//! The file is never decoded: a file of 10 KB that says it is 16,383 by 16,383
//! pixels took 3 GB to draw in the review of TAR-075, so the size is read from
//! the header, and what is above [`MAX_IMAGE_PIXELS`] is not shown. Every type
//! that [`ImageCache`](crate::content::images::ImageCache) keeps is read: PNG,
//! JPEG (with the turn of its EXIF), GIF, `WebP`, AVIF, JPEG XL, BMP, ICO and
//! SVG. What the header does not say, or says wrong (a size of zero, a header
//! cut short), is `None`, and the image is shown with no size.
//!
//! The first bytes are somebody else's: every read is checked against the end
//! of what there is, and no loop goes on without moving forward.

use crate::content::images;
use crate::reader::ReaderError;

/// The most pixels that an image may have, as its header says: 36 million, the
/// limit that the reading of an article in `lectern-gtk` already had
/// (`article/pictures.rs`, TAR-075).
pub const MAX_IMAGE_PIXELS: u64 = 36_000_000;

/// How many bytes of the start of an image's file [`image_size`] is given: the
/// header of every type is in them, even a JPEG with the long EXIF of a camera
/// before its first frame. A header further on is a size that is not known.
pub const HEAD_BYTES: usize = 256 * 1024;

/// The width and height of the image whose first bytes are `head`, when it is
/// a PNG, a JPEG, a GIF, a WebP, an AVIF, a JPEG XL, a BMP, an ICO or an SVG
/// that says them; `None` when they are not there.
pub fn image_size(head: &[u8]) -> Result<Option<(u32, u32)>, ReaderError> {
    Ok(read(head).filter(|&(width, height)| width > 0 && height > 0))
}

fn read(head: &[u8]) -> Option<(u32, u32)> {
    match head {
        [0x89, b'P', b'N', b'G', ..] => png(head),
        [b'G', b'I', b'F', b'8', ..] => gif(head),
        [0xff, 0xd8, ..] => jpeg(head),
        [b'R', b'I', b'F', b'F', ..] => webp(head),
        [b'B', b'M', ..] => bmp(head),
        [0, 0, 1 | 2, 0, ..] => ico(head),
        [0xff, 0x0a, ..] => jxl(head),
        [0, 0, 0, 12, b'J', b'X', b'L', b' ', ..] => jxl_container(head),
        _ => avif(head).or_else(|| svg(head)),
    }
}

// --- Reading bytes ---------------------------------------------------------------

fn bytes<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn be16(data: &[u8], at: usize) -> Option<u32> {
    bytes(data, at).map(|b| u32::from(u16::from_be_bytes(b)))
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    bytes(data, at).map(u32::from_be_bytes)
}

fn le16(data: &[u8], at: usize) -> Option<u32> {
    bytes(data, at).map(|b| u32::from(u16::from_le_bytes(b)))
}

fn le32(data: &[u8], at: usize) -> Option<u32> {
    bytes(data, at).map(u32::from_le_bytes)
}

fn le24(data: &[u8], at: usize) -> Option<u32> {
    bytes(data, at).map(|[a, b, c]| u32::from_le_bytes([a, b, c, 0]))
}

// --- PNG, GIF, BMP, ICO -------------------------------------------------------------

fn png(head: &[u8]) -> Option<(u32, u32)> {
    // The signature, then the first chunk, which is IHDR: 13 bytes long.
    if head.get(8..16)? != b"\0\0\0\x0dIHDR" {
        return None;
    }
    Some((be32(head, 16)?, be32(head, 20)?))
}

fn gif(head: &[u8]) -> Option<(u32, u32)> {
    if !matches!(head.get(4..6)?, b"7a" | b"9a") {
        return None;
    }
    Some((le16(head, 6)?, le16(head, 8)?))
}

fn bmp(head: &[u8]) -> Option<(u32, u32)> {
    match le32(head, 14)? {
        // The old header: two 16-bit numbers.
        12 => Some((le16(head, 18)?, le16(head, 20)?)),
        // The others: two signed 32-bit numbers, and a height below zero is a
        // picture that is stored from the top.
        size if size >= 40 => {
            let width = i32::from_le_bytes(bytes(head, 18)?);
            let height = i32::from_le_bytes(bytes(head, 22)?);
            Some((u32::try_from(width).ok()?, height.unsigned_abs()))
        }
        _ => None,
    }
}

/// The largest of the images that the icon holds, which is what is drawn.
fn ico(head: &[u8]) -> Option<(u32, u32)> {
    let count = usize::try_from(le16(head, 4)?.min(256)).ok()?;
    (0..count)
        .filter_map(|n| {
            let at = 6 + n * 16;
            // A side of 0 is 256.
            let side = |at: usize| {
                head.get(at)
                    .map(|&b| if b == 0 { 256 } else { u32::from(b) })
            };
            Some((side(at)?, side(at + 1)?))
        })
        .max_by_key(|&(width, height)| u64::from(width) * u64::from(height))
}

// --- JPEG ------------------------------------------------------------------------

fn jpeg(head: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    let mut orientation = 1;
    loop {
        // A marker is 0xff and its number, and 0xff again is a fill.
        if *head.get(at)? != 0xff {
            return None;
        }
        while *head.get(at)? == 0xff {
            at += 1;
        }
        let marker = *head.get(at)?;
        at += 1;
        // These have no length: the stuffed zero, TEM, RSTn, SOI and EOI.
        if matches!(marker, 0x00 | 0x01 | 0xd0..=0xd9) {
            continue;
        }
        let length = be16(head, at)? as usize;
        if length < 2 {
            return None;
        }
        match marker {
            // A start of frame, but for the table of Huffman, the extensions
            // and the arithmetic coding conditions.
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                let (height, width) = (be16(head, at + 3)?, be16(head, at + 5)?);
                // The orientations from 5 to 8 turn the picture a quarter.
                return Some(if orientation >= 5 {
                    (height, width)
                } else {
                    (width, height)
                });
            }
            0xe1 => {
                let end = (at + length).min(head.len());
                if let Some(turn) = head.get(at + 2..end).and_then(exif_orientation) {
                    orientation = turn;
                }
            }
            _ => {}
        }
        at = at.checked_add(length)?;
    }
}

/// The orientation (1 to 8) in the EXIF of an APP1 segment.
fn exif_orientation(segment: &[u8]) -> Option<u32> {
    let tiff = segment.strip_prefix(b"Exif\0\0")?;
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let b: [u8; 2] = bytes(tiff, at)?;
        Some(u32::from(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }))
    };
    let long = |at: usize| {
        let b: [u8; 4] = bytes(tiff, at)?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let first = long(4)? as usize;
    let count = short(first)?.min(128) as usize;
    (0..count).find_map(|n| {
        let entry = first.checked_add(2 + n * 12)?;
        // Tag 0x0112, of the type SHORT, and its value inside the entry.
        (short(entry)? == 0x0112 && short(entry + 2)? == 3)
            .then(|| short(entry + 8))
            .flatten()
            .filter(|turn| (1..=8).contains(turn))
    })
}

// --- WebP ------------------------------------------------------------------------

fn webp(head: &[u8]) -> Option<(u32, u32)> {
    if head.get(8..12)? != b"WEBP" {
        return None;
    }
    match head.get(12..16)? {
        // Lossy: the key frame begins with 9d 01 2a, then two 14-bit sides.
        b"VP8 " => {
            if head.get(23..26)? != [0x9d, 0x01, 0x2a] {
                return None;
            }
            Some((le16(head, 26)? & 0x3fff, le16(head, 28)? & 0x3fff))
        }
        // Lossless: a signature, then two 14-bit sides, less one.
        b"VP8L" => {
            if *head.get(20)? != 0x2f {
                return None;
            }
            let bits = le32(head, 21)?;
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        // Extended: the canvas, two 24-bit sides, less one.
        b"VP8X" => Some((le24(head, 24)? + 1, le24(head, 27)? + 1)),
        _ => None,
    }
}

// --- The boxes of the ISO base media format: AVIF and the container of JPEG XL ----

/// A box: its name and what it holds, as far as `data` goes.
struct Chunk<'a> {
    name: [u8; 4],
    payload: &'a [u8],
}

/// The boxes of `data`, one after another. A box that is cut short ends the
/// list with what there is of it; one that cannot be (a size under the length
/// of its own header: its end is before where its payload starts) ends it with
/// none.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = Chunk<'_>> {
    std::iter::from_fn(move || {
        let size = be32(data, 0)?;
        let name: [u8; 4] = bytes(data, 4)?;
        let (header, size): (usize, u64) = match size {
            0 => (8, u64::try_from(data.len()).ok()?),
            1 => (16, u64::from_be_bytes(bytes(data, 8)?)),
            size => (8, u64::from(size)),
        };
        let end = usize::try_from(size).map_or(data.len(), |size| size.min(data.len()));
        let payload = data.get(header..end)?;
        data = data.get(end..).unwrap_or_default();
        Some(Chunk { name, payload })
    })
}

fn find(data: &[u8], name: [u8; 4]) -> Option<&[u8]> {
    boxes(data)
        .find(|chunk| chunk.name == name)
        .map(|chunk| chunk.payload)
}

/// An AVIF: `ftyp` with the brand, and under `meta`, `iprp` and `ipco`, the
/// `ispe` of each image (the first is the picture, and the others are the
/// thumbnails and the tiles of a grid). The largest is the image.
fn avif(head: &[u8]) -> Option<(u32, u32)> {
    let ftyp = find(head, *b"ftyp")?;
    // The major brand, the version, and then the brands that it is compatible
    // with, four bytes each.
    let is_avif = |brand: &[u8]| matches!(brand, b"avif" | b"avis");
    let (compatible, _) = ftyp.get(8..).unwrap_or_default().as_chunks::<4>();
    if !ftyp.get(..4).is_some_and(is_avif) && !compatible.iter().any(|brand| is_avif(brand)) {
        return None;
    }
    // `meta` is a box with a version and flags before its boxes.
    let meta = find(head, *b"meta")?.get(4..)?;
    let ipco = find(find(meta, *b"iprp")?, *b"ipco")?;
    boxes(ipco)
        .filter(|chunk| &chunk.name == b"ispe")
        .filter_map(|chunk| Some((be32(chunk.payload, 4)?, be32(chunk.payload, 8)?)))
        .max_by_key(|&(width, height)| u64::from(width) * u64::from(height))
}

// --- JPEG XL ---------------------------------------------------------------------

fn jxl_container(head: &[u8]) -> Option<(u32, u32)> {
    // The codestream is in `jxlc`, or in the first of the `jxlp`, which has the
    // number of the part before it.
    let code = boxes(head).find_map(|chunk| match &chunk.name {
        b"jxlc" => Some(chunk.payload),
        b"jxlp" => chunk.payload.get(4..),
        _ => None,
    })?;
    jxl(code)
}

/// The sides of the picture in the header of the codestream, which opens it
/// (`ff 0a`) and is read from the lowest bit of each byte.
fn jxl(code: &[u8]) -> Option<(u32, u32)> {
    if code.get(..2)? != [0xff, 0x0a] {
        return None;
    }
    let mut bits = Bits {
        data: code.get(2..)?,
        at: 0,
    };
    let small = bits.take(1)? == 1;
    let height = if small {
        (bits.take(5)? + 1) * 8
    } else {
        bits.side()?
    };
    let ratio = bits.take(3)?;
    let width = if ratio == 0 {
        if small {
            (bits.take(5)? + 1) * 8
        } else {
            bits.side()?
        }
    } else {
        // Width over height, as a fraction: 1:1, 12:10, 4:3, 3:2, 16:9, 5:4, 2:1.
        let (above, below) = [(1, 1), (12, 10), (4, 3), (3, 2), (16, 9), (5, 4), (2, 1)]
            .get(usize::try_from(ratio - 1).ok()?)
            .copied()?;
        u32::try_from(u64::from(height) * above / below).ok()?
    };
    Some((width, height))
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// The next `count` bits (at most 30) as a number, the first one lowest.
    fn take(&mut self, count: usize) -> Option<u32> {
        let mut value = 0;
        for bit in 0..count {
            let byte = *self.data.get(self.at / 8)?;
            value |= u32::from((byte >> (self.at % 8)) & 1) << bit;
            self.at += 1;
        }
        Some(value)
    }

    /// A side that is not small: a choice of 9, 13, 18 or 30 bits, plus one.
    fn side(&mut self) -> Option<u32> {
        let count = [9, 13, 18, 30][self.take(2)? as usize];
        Some(self.take(count)? + 1)
    }
}

// --- SVG -------------------------------------------------------------------------

/// The `width` and `height` of the root element of an SVG, or, when it has
/// none that is a length, what its `viewBox` says.
fn svg(head: &[u8]) -> Option<(u32, u32)> {
    let tag = images::svg_root_tag(head)?;
    let tag = std::str::from_utf8(tag)
        .or_else(|error| std::str::from_utf8(tag.get(..error.valid_up_to()).unwrap_or_default()));
    let tag = tag.ok()?;
    let (mut width, mut height, mut view_box) = (None, None, None);
    for (name, value) in attributes(tag) {
        match name {
            "width" => width = length(value),
            "height" => height = length(value),
            "viewBox" => view_box = view_box_sides(value),
            _ => {}
        }
    }
    let (width, height) = match (width, height, view_box) {
        (Some(width), Some(height), _) => (width, height),
        (Some(width), None, Some((across, down))) => (width, width * down / across),
        (None, Some(height), Some((across, down))) => (height * across / down, height),
        (None, None, Some(sides)) => sides,
        _ => return None,
    };
    Some((whole(width)?, whole(height)?))
}

/// The attributes of a start tag, `<svg a="1" b='2' c=3>`, as far as it goes:
/// each name and its value, with no references read.
fn attributes(tag: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    // The name of the element goes first.
    let mut rest = tag
        .split_once(|c: char| c.is_ascii_whitespace())
        .map_or("", |(_, rest)| rest);
    while let Some(start) = rest.find(|c: char| !c.is_ascii_whitespace()) {
        rest = &rest[start..];
        if rest.starts_with(['>', '/']) {
            break;
        }
        let end = rest
            .find(|c: char| c == '=' || c == '>' || c == '/' || c.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let name = &rest[..end];
        rest = rest[end..].trim_start();
        let Some(after) = rest.strip_prefix('=') else {
            continue;
        };
        rest = after.trim_start();
        let value = if let Some(quote @ ('"' | '\'')) = rest.chars().next() {
            let inside = &rest[1..];
            let Some(close) = inside.find(quote) else {
                break;
            };
            rest = &inside[close + 1..];
            &inside[..close]
        } else {
            let close = rest
                .find(|c: char| c == '>' || c.is_ascii_whitespace())
                .unwrap_or(rest.len());
            let value = &rest[..close];
            rest = &rest[close..];
            value
        };
        found.push((name, value));
    }
    found
}

/// A length in pixels: a number with no unit or with one of the absolute ones.
/// A percentage and the units of the font depend on where the image is put.
fn length(value: &str) -> Option<f64> {
    let value = value.trim();
    let end = value
        .find(|c: char| c.is_ascii_alphabetic() || c == '%')
        .unwrap_or(value.len());
    let number: f64 = value[..end].trim_end().parse().ok()?;
    let scale = match &value[end..] {
        "" | "px" => 1.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "in" => 96.0,
        _ => return None,
    };
    let pixels = number * scale;
    (pixels.is_finite() && pixels > 0.0).then_some(pixels)
}

fn view_box_sides(value: &str) -> Option<(f64, f64)> {
    let mut numbers = value
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|part| !part.is_empty())
        .map(str::parse::<f64>);
    let _origin = (numbers.next()?.ok()?, numbers.next()?.ok()?);
    let (across, down) = (numbers.next()?.ok()?, numbers.next()?.ok()?);
    (numbers.next().is_none()
        && across.is_finite()
        && down.is_finite()
        && across > 0.0
        && down > 0.0)
        .then_some((across, down))
}

/// A side as a whole number of pixels, at least one.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is between one and the largest u32, checked above"
)]
fn whole(side: f64) -> Option<u32> {
    let side = side.round();
    (side >= 1.0 && side <= f64::from(u32::MAX)).then_some(side as u32)
}

#[cfg(test)]
mod tests;
