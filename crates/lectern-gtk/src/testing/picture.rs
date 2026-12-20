// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Writes the picture of a window to a PNG file, in `_build/pictures/`, light
//! and dark, wide and narrow, with no window ever on the owner's screen.
//!
//! The picture is not a screenshot: GTK draws the widget tree into a texture
//! by itself (`GtkWidgetPaintable`, then the renderer of the window's
//! surface), so it works on the headless display of `make test` and needs no
//! compositor. What it shows is what the window draws, not the pixels of a
//! screen, which is also what the approved screenshots of
//! `design/screenshots/` are: the page of the mockup in a browser.
//!
//! Use it from a test, after the window is on screen:
//!
//! ```ignore
//! for shot in picture::SHOTS {
//!     for look in [Look::Light, Look::Dark] {
//!         picture::photograph(&window, shot, look, "shell");
//!     }
//! }
//! ```
//!
//! and look at `_build/pictures/shell-wide-light.png` next to
//! `design/screenshots/shell/shell-wide-light.png`.

use std::path::{Path, PathBuf};

use adw::prelude::*;
use relm4::{adw, gtk};

use super::display::{require_headless, resize, wait_for_frames, Look};

/// A size at which the shell is photographed: the three of `shell.md`.
#[derive(Debug, Clone, Copy)]
pub struct Shot {
    /// The word in the file's name: `shell-wide-light.png`.
    pub name: &'static str,
    pub width: i32,
    pub height: i32,
}

/// Above 1180 sp, three panes side by side.
pub const WIDE: Shot = Shot {
    name: "wide",
    width: 1400,
    height: 900,
};
/// Up to 1180 sp, the sections pane is an overlay.
pub const MEDIUM: Shot = Shot {
    name: "medium",
    width: 1024,
    height: 768,
};
/// Up to 860 sp, three pages.
pub const NARROW: Shot = Shot {
    name: "narrow",
    width: 400,
    height: 800,
};
/// The three sizes, widest first.
pub const SHOTS: [Shot; 3] = [WIDE, MEDIUM, NARROW];

/// What a picture turned out to be, for a test to check that it is not blank.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub path: PathBuf,
    pub width: i32,
    pub height: i32,
    /// The mean brightness of the picture, from 0.0 (black) to 1.0 (white).
    pub brightness: f64,
    /// How many different colors it has, counted up to a thousand.
    pub colors: usize,
}

/// The folder of the pictures: `_build/pictures/` of the worktree, which git
/// ignores.
pub fn pictures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_build/pictures")
}

/// Draws `widget` as it is now and writes it to `_build/pictures/<name>.png`.
///
/// The widget must be on screen and laid out: wait for it with
/// `wait_for_frames` first, or use [`photograph`], which does.
pub fn save(widget: &impl IsA<gtk::Widget>, name: &str) -> Picture {
    save_scaled(widget, name, 1.0, &pictures_dir())
}

/// Like [`save`], into `dir`, with the snapshot scaled by `scale` before it is
/// rendered, so that the text is drawn sharp at that size and not stretched.
pub fn save_scaled(widget: &impl IsA<gtk::Widget>, name: &str, scale: f32, dir: &Path) -> Picture {
    require_headless();
    let widget = widget.upcast_ref::<gtk::Widget>();
    let (width, height) = (widget.width(), widget.height());
    assert!(
        width > 0 && height > 0,
        "{name}: the widget has no size yet"
    );

    let paintable = gtk::WidgetPaintable::new(Some(widget));
    let snapshot = gtk::Snapshot::new();
    snapshot.scale(scale, scale);
    paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
    let node = snapshot
        .to_node()
        .unwrap_or_else(|| panic!("{name}: the widget drew nothing"));
    let renderer = widget
        .native()
        .and_then(|native| native.renderer())
        .unwrap_or_else(|| panic!("{name}: the widget is not on a window with a renderer"));
    let texture = renderer.render_texture(&node, None);

    std::fs::create_dir_all(dir).expect("the folder of the pictures is made");
    let path = dir.join(format!("{name}.png"));
    texture
        .save_to_png(&path)
        .unwrap_or_else(|error| panic!("{name}: the PNG is not written: {error}"));

    let (brightness, colors) = measure(&texture);
    Picture {
        path,
        width: texture.width(),
        height: texture.height(),
        brightness,
        colors,
    }
}

/// Puts `window` at the size and the style of the shot, waits for it to be
/// laid out and drawn, and saves `<stem>-<size>-<look>.png`.
pub fn photograph(
    window: &(impl IsA<gtk::Window> + IsA<gtk::Widget>),
    shot: Shot,
    look: Look,
    stem: &str,
) -> Picture {
    resize(window, shot.width, shot.height);
    look.apply();
    // The new style and the new size need a frame each to reach the widgets.
    wait_for_frames(window, 2);
    save(window, &format!("{stem}-{}-{}", shot.name, look.name()))
}

/// The mean brightness and the number of colors (up to a thousand) of a
/// texture, read from its pixels.
fn measure(texture: &gtk::gdk::Texture) -> (f64, usize) {
    let width = usize::try_from(texture.width()).unwrap_or_default();
    let height = usize::try_from(texture.height()).unwrap_or_default();
    let stride = width * 4;
    let mut data = vec![0_u8; stride * height];
    texture.download(&mut data, stride);

    let mut sum = 0_f64;
    let mut seen = std::collections::HashSet::new();
    let (pixels, _) = data.as_chunks::<4>();
    for pixel in pixels {
        // The default memory format is B8G8R8A8 premultiplied.
        let (blue, green, red) = (
            f64::from(pixel[0]),
            f64::from(pixel[1]),
            f64::from(pixel[2]),
        );
        sum += 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        if seen.len() < 1000 {
            seen.insert([pixel[0], pixel[1], pixel[2]]);
        }
    }
    let count = (width * height).max(1);
    #[expect(
        clippy::cast_precision_loss,
        reason = "a pixel count is far below 2^52"
    )]
    let brightness = sum / count as f64 / 255.0;
    (brightness, seen.len())
}
