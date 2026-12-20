// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page of an article: its Markdown made into the HTML document that the
//! reader shows, which is the one thing the reader trusts from an article's
//! content, so it is the "generator" (L1) of the safety arrangement. Written by
//! TAR-092, with [`highlight`](super::highlight) and [`math`](super::math).
//!
//! What the proofs fix (`plans/TAR-083.md`, part 3, "The generator (L1)", and
//! `plans/TAR-084.md`, "What changes in the plan of the reader"):
//!
//! - raw HTML is escaped; images are only `lectern://image/…`; links only
//!   `http`, `https` and `mailto`;
//! - the document always carries the article's `lang` and `dir`;
//! - every image carries its `width` and `height` and `loading="lazy"`, set
//!   after the first `relocate` (`data-src`), since foliate waits for the
//!   images otherwise and a late image pulls a person who scrolls;
//! - the conversion runs under `catch_unwind`, with the hook that never prints
//!   the message: [`ReaderError::Page`](super::ReaderError::Page) when it fails;
//! - no style: the CSP has no `style-src 'unsafe-inline'`, and the style comes
//!   from a sheet of the shell's, in `adoptedStyleSheets`.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Once;
use std::time::{Duration, Instant};

mod body;
mod document;
mod markup;
mod sizes;

pub use self::sizes::{image_size, HEAD_BYTES, MAX_IMAGE_PIXELS};

use self::body::{Picture, Tools};
use super::scheme::{ImageId, Route};
use super::{highlight, math, ReaderError};
use crate::library::types::{Content, Item, TextDirection};

/// The largest Markdown that a page is made of: 16 MiB. A text of an article
/// is a few hundred kilobytes; what is larger is not an article, and the page
/// of it would cost more than the person would read.
const MAX_MARKDOWN: usize = 16 * 1024 * 1024;

/// How long the code and the formulas of one article may take, together: 3 s.
/// The limits of the highlighter and of the converter hold for one block or
/// one formula, and an article of a hundred hostile ones would take minutes.
const BUDGET: Duration = Duration::from_secs(3);

/// The sizes of the images of an article, by [`ImageId`] (the hash of the
/// address that the text cites), as `(width, height)` in pixels. The page
/// cannot hold the images' sizes in the library (`plans/TAR-088.md`, "No
/// migration"): they are read from the files of the cache of images, so
/// **the map says two things**:
///
/// - an id **in the map** is an image that is in the cache: with a size, it
///   gets its `width` and `height`; with `None`, its size could not be read
///   (a format that [`image_size`] does not know, or damage), and it is shown
///   all the same, lazy and with no size;
/// - an id **out of the map** is an image that is not in the cache, which the
///   page does not show: it becomes its alternative text.
pub type ImageSizes = BTreeMap<ImageId, Option<(u32, u32)>>;

/// The colour of the tile of a site: one of eight, by its number from 0 to 7
/// (as the interface counts them), so that the only class that comes out of the
/// page is one of ours: the generator writes `<span class="reader-tile tile-N"
/// aria-hidden="true">` with this number for `N`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileColor(u8);

impl TileColor {
    /// How many colours a tile may have.
    pub const COUNT: usize = 8;

    /// The colour `index`, or `None` when it is not below [`COUNT`](Self::COUNT).
    pub fn new(index: usize) -> Option<Self> {
        u8::try_from(index)
            .ok()
            .filter(|index| usize::from(*index) < Self::COUNT)
            .map(Self)
    }

    /// The number of the colour, from 0 to 7.
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// The tile of a site that the head of the article shows beside its name: its
/// letter on one of eight colours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    /// The letter, as the interface wrote it (put in the page as text, escaped).
    pub letter: String,
    pub color: TileColor,
}

/// The words around the title of an article, **written by the interface** (it
/// owns every sentence the person reads: "5 min", the date as the language of
/// the screen writes it) and put in the page as text. Every field is optional:
/// the page shows only what is there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    /// The site, or the name of the source: `Some("example.com")`.
    pub source: Option<String>,
    /// The tile of the site, beside its name.
    pub tile: Option<Tile>,
    pub author: Option<String>,
    /// The date, as the interface wrote it.
    pub date: Option<String>,
    /// The time to read, as the interface wrote it.
    pub reading_time: Option<String>,
    /// The tags of the article, in the order they are shown.
    pub tags: Vec<String>,
}

/// The document of an article, to serve at its [`Route::Article`] address.
///
/// [`Route::Article`]: super::scheme::Route::Article
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The whole document, `<!doctype html>` to `</html>`, in UTF-8.
    pub html: String,
    /// The article's language, a BCP 47 primary subtag, when it is known.
    pub language: Option<String>,
    /// The direction of the text: the shell gives it to foliate (`book.dir`)
    /// and the pages turn from right to left in right-to-left text.
    pub direction: TextDirection,
}

/// The page of `item`, from the text `content`, with the sizes of the images
/// that the cache has and the words of `header`. Every piece of `header` is
/// text in the page, escaped. Written by TAR-092.
pub fn render(
    item: &Item,
    content: &Content,
    sizes: &ImageSizes,
    header: &Header,
) -> Result<Page, ReaderError> {
    let start = Instant::now();
    make(
        item,
        content,
        sizes,
        header,
        &highlight::highlight,
        &|| start.elapsed(),
        BUDGET,
    )
}

/// [`render`] with the highlighter, the clock and the budget of the time that
/// the code and the formulas may take: the tests hold the clock, so that what
/// they prove does not depend on how busy the machine is.
fn make(
    item: &Item,
    content: &Content,
    sizes: &ImageSizes,
    header: &Header,
    highlight: &dyn Fn(&str, Option<&str>) -> body::Spans,
    clock: &dyn Fn() -> Duration,
    budget: Duration,
) -> Result<Page, ReaderError> {
    if content.markdown.len() > MAX_MARKDOWN {
        return Err(ReaderError::Page);
    }
    // An image is shown when its id is in the map, which is when its file is
    // in the cache, with the size that its head gave or none; any other is its
    // alternative text.
    let picture = |address: &str| -> Option<Picture> {
        let id = ImageId::of(address)?;
        let size = *sizes.get(&id)?;
        let url = Route::Image(id).address().ok()?;
        Some(Picture { url, size })
    };
    let tools = Tools {
        highlight,
        mathml: &math::mathml,
        picture: &picture,
        clock,
        budget,
    };
    let document = guarded(|| document::build(item, content, header, &tools))?;
    Ok(Page {
        html: document.html,
        language: document.language,
        direction: document.direction,
    })
}

thread_local! {
    /// Whether the thread is making a page, for the hook of the panics.
    static MAKING: Cell<bool> = const { Cell::new(false) };
}

/// Runs `work`, and a panic in it is [`ReaderError::Page`]. The app has to
/// unwind for this to hold: no profile of the workspace has `panic = "abort"`.
fn guarded<T>(work: impl FnOnce() -> T) -> Result<T, ReaderError> {
    install_quiet_hook();
    MAKING.with(|making| making.set(true));
    let result = panic::catch_unwind(AssertUnwindSafe(work));
    MAKING.with(|making| making.set(false));
    result.map_err(|_| ReaderError::Page)
}

/// Installs, once, a hook for the panics of the thread while it makes a page:
/// the log gets the place of the panic and never its message, which may be a
/// piece of the article. Any other panic goes to the hook that was there.
fn install_quiet_hook() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            if MAKING.with(Cell::get) {
                let place = info.location().map_or_else(String::new, |place| {
                    format!("{}:{}", place.file(), place.line())
                });
                tracing::warn!(place = %place, "the page of an article panicked");
            } else {
                previous(info);
            }
        }));
    });
}

#[cfg(test)]
mod tests;
