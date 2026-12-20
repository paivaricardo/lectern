// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The thumbnails of the rows: the image of an article, from the core's cache
//! of images, made a small square texture.
//!
//! Nothing here waits on the GTK thread. The core's `image` is awaited on the
//! loop, and the decoding of the file, which is the slow part, runs on a
//! thread of GLib's pool and hands back the pixels as bytes (a texture is
//! made on the GTK thread, from them). A row that leaves the screen before its
//! thumbnail comes gives the work up: the future is aborted and the answer
//! goes to nobody.
//!
//! A texture is kept by the address of its image, a few hundred of them, so
//! that scrolling back to a row does not decode its image again. An address
//! with no image in the cache is remembered too, until the core says that
//! images came.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;

use relm4::gtk::prelude::*;
use relm4::gtk::{gdk, gio, glib};

use crate::contract::AppCore;

/// How many textures to keep.
const KEPT: usize = 400;

/// The side of the texture, in pixels: twice the 64 of the design, for a
/// screen that scales.
const SIDE: usize = 128;

/// What the pool decoded: the pixels of a square, as bytes.
struct Decoded {
    bytes: glib::Bytes,
    side: i32,
    stride: usize,
}

/// What the cache holds for an address.
#[derive(Clone)]
pub enum Cached {
    Image(gdk::Texture),
    /// Tried, and there is no image (or it cannot be read).
    Missing,
}

/// The thumbnails of a list.
pub struct Thumbs {
    core: AppCore,
    /// `None` is an address whose image is not in the cache.
    cache: RefCell<HashMap<String, Cached>>,
    order: RefCell<VecDeque<String>>,
}

impl Thumbs {
    pub fn new(core: AppCore) -> Self {
        Self {
            core,
            cache: RefCell::default(),
            order: RefCell::default(),
        }
    }

    /// What is kept for `address`: nothing, if it was not tried yet.
    pub fn cached(&self, address: &str) -> Option<Cached> {
        self.cache.borrow().get(address).cloned()
    }

    /// Forgets the addresses that had no image, since some came.
    pub fn forget_misses(&self) {
        self.cache
            .borrow_mut()
            .retain(|_, kept| matches!(kept, Cached::Image(_)));
    }

    /// Asks for the texture of `address` and calls `done` with it, or with
    /// `None` when there is no image or it cannot be read. Aborting the handle
    /// gives the answer up.
    pub fn load(
        self: &Rc<Self>,
        address: String,
        done: impl FnOnce(Option<gdk::Texture>) + 'static,
    ) -> glib::JoinHandle<()> {
        let thumbs = Rc::clone(self);
        glib::spawn_future_local(async move {
            let texture = thumbs.fetch(&address).await;
            thumbs.keep(address, texture.clone());
            done(texture);
        })
    }

    async fn fetch(&self, address: &str) -> Option<gdk::Texture> {
        let image = self.core.image(address.to_owned()).await.ok()??;
        let decoded = gio::spawn_blocking(move || decode(&image.path))
            .await
            .ok()??;
        Some(
            gdk::MemoryTexture::new(
                decoded.side,
                decoded.side,
                gdk::MemoryFormat::B8g8r8a8Premultiplied,
                &decoded.bytes,
                decoded.stride,
            )
            .upcast(),
        )
    }

    fn keep(&self, address: String, texture: Option<gdk::Texture>) {
        let mut order = self.order.borrow_mut();
        let mut cache = self.cache.borrow_mut();
        let kept = texture.map_or(Cached::Missing, Cached::Image);
        if cache.insert(address.clone(), kept).is_none() {
            order.push_back(address);
        }
        while order.len() > KEPT {
            if let Some(old) = order.pop_front() {
                cache.remove(&old);
            }
        }
    }
}

/// The most pixels of an image that is worth decoding for a thumbnail.
const MOST_PIXELS: usize = 64_000_000;

/// Reads the file, cuts the square from the middle and scales it down to
/// [`SIDE`] (never up) by averaging the pixels that fall in each one of the new.
///
/// GTK's own loaders read the file (PNG, JPEG and TIFF itself, the others
/// through glycin) and the pixels are read from the texture: a texture does not
/// need a display, and the work is on this thread, not the GTK one.
fn decode(path: &PathBuf) -> Option<Decoded> {
    let texture = gdk::Texture::from_filename(path).ok()?;
    let (width, height) = (
        usize::try_from(texture.width()).ok()?,
        usize::try_from(texture.height()).ok()?,
    );
    if width == 0 || height == 0 || width.checked_mul(height)? > MOST_PIXELS {
        return None;
    }
    // Four bytes a pixel, blue, green, red, alpha, premultiplied: the format
    // that `download` gives.
    let mut pixels = vec![0_u8; width * height * 4];
    texture.download(&mut pixels, width * 4);

    let short = width.min(height);
    let side = short.min(SIDE);
    let (left, top) = ((width - short) / 2, (height - short) / 2);
    let mut out = vec![0_u8; side * side * 4];
    for y in 0..side {
        let from_y = top + y * short / side;
        let to_y = (top + (y + 1) * short / side).max(from_y + 1);
        for x in 0..side {
            let from_x = left + x * short / side;
            let to_x = (left + (x + 1) * short / side).max(from_x + 1);
            let mut sum = [0_u32; 4];
            for row in from_y..to_y {
                let line = &pixels[(row * width + from_x) * 4..(row * width + to_x) * 4];
                for pixel in line.as_chunks::<4>().0 {
                    for (total, channel) in sum.iter_mut().zip(pixel) {
                        *total += u32::from(*channel);
                    }
                }
            }
            let count = u32::try_from((to_y - from_y) * (to_x - from_x)).ok()?;
            for (channel, total) in out[(y * side + x) * 4..][..4].iter_mut().zip(sum) {
                *channel = u8::try_from(total / count).unwrap_or(u8::MAX);
            }
        }
    }
    Some(Decoded {
        bytes: glib::Bytes::from_owned(out),
        side: i32::try_from(side).ok()?,
        stride: side * 4,
    })
}

#[cfg(test)]
mod tests {
    use relm4::gtk;

    use super::*;

    /// A picture of `width` x `height` made by `paint(x, y)` as [red, green,
    /// blue], in a file.
    fn picture(width: usize, height: usize, paint: impl Fn(usize, usize) -> [u8; 3]) -> PathBuf {
        let mut pixels = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                let [red, green, blue] = paint(x, y);
                pixels.extend([red, green, blue, 255]);
            }
        }
        let texture = gdk::MemoryTexture::new(
            i32::try_from(width).expect("a width"),
            i32::try_from(height).expect("a height"),
            gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_owned(pixels),
            width * 4,
        );
        let path = std::env::temp_dir().join(format!(
            "lectern-thumbs-{}-{width}x{height}.png",
            std::process::id()
        ));
        texture.save_to_png(&path).expect("a file");
        path
    }

    /// The color of the pixel `(x, y)` of what was decoded, as [red, green, blue].
    fn pixel(decoded: &Decoded, x: usize, y: usize) -> [u8; 3] {
        let at = y * decoded.stride + x * 4;
        let bytes = &decoded.bytes[at..at + 4];
        [bytes[2], bytes[1], bytes[0]]
    }

    #[gtk::test]
    fn a_wide_picture_is_cut_in_a_square_from_the_middle() {
        // Red on the left, green in the middle, blue on the right.
        let path = picture(40, 20, |x, _| match x {
            0..10 => [255, 0, 0],
            10..30 => [0, 255, 0],
            _ => [0, 0, 255],
        });

        let decoded = decode(&path).expect("a picture");

        assert_eq!(decoded.side, 20);
        for (x, y) in [(0, 0), (19, 0), (0, 19), (19, 19), (10, 10)] {
            assert_eq!(pixel(&decoded, x, y), [0, 255, 0], "({x}, {y})");
        }
    }

    #[gtk::test]
    fn a_tall_picture_is_cut_from_the_middle_and_a_big_one_is_scaled_down() {
        let path = picture(300, 600, |_, y| match y {
            0..150 => [255, 0, 0],
            150..450 => [0, 255, 0],
            _ => [0, 0, 255],
        });

        let decoded = decode(&path).expect("a picture");

        assert_eq!(decoded.side, 128, "never bigger than the thumbnail asks");
        assert_eq!(pixel(&decoded, 0, 0), [0, 255, 0]);
        assert_eq!(pixel(&decoded, 127, 127), [0, 255, 0]);
    }
}
