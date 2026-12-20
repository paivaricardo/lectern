// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The messages between the page and the app: what the shell in the page says
//! to the app (a place, a selection, a link, a key) and what the app says to
//! the shell (open an article, a style sheet, a turn of page, a search).
//! `reader/PROTOCOL.md` is the same thing for the people who write the
//! JavaScript, and `reader/protocol/golden/` has one example of each, which the
//! tests here and the tests of the page both read. Written by TAR-089.
//!
//! One message is one JSON object, with `v` (the version of the protocol) and
//! `type`; the rest of its fields belong to its type. [`Message`] is what goes
//! from the page to the app and [`Command`] what goes from the app to the page.
//! The transport (the script message handler of WebKit today, another one
//! in 2028) carries the text and nothing else: it is no part of this file.
//!
//! The text that reaches [`Message::decode`] is **hostile**: the shell runs in
//! a page that shows somebody else's article. The decoder takes bytes, never a
//! trusted string; refuses what is over a fixed size, deeper than a fixed depth
//! or not UTF-8; checks every text, number and list against its limit; and
//! answers a typed [`ProtocolError`], never a panic. A message that does not
//! decode is dropped and counted ([`Intake`]). The error says which field and
//! which rule, and holds nothing of what the page sent.
//!
//! What the other end does with a field it does not know is **ignore** it, and
//! with a `type` it does not know, drop the message. A new optional field or a
//! new type does not change `v`; anything else does (`PROTOCOL.md`, "Versions").
//! The messages carry from the core what is already fixed: the place, as
//! [`ReadingPlace`] reads it (0 to 1, and what was seen is not behind it), and
//! the address of an article, as [`Route::Article`](super::scheme::Route::Article)
//! writes it.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::progress::ReadingPlace;
use super::style::{PageAttrs, Styles};

// --- The limits ---------------------------------------------------------------

/// The version that this file writes and reads: the `v` of every message.
pub const VERSION: u64 = 1;

/// The most bytes of one message, in either direction (a megabyte). The longest
/// legitimate one, a selection of [`MAX_SELECTION_CHARS`] characters all written
/// as escapes of four-byte characters, is under it.
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;
/// How deep the brackets of a message may go, the object itself counted as 1.
/// The deepest one of the protocol, a footnote's span, is 4.
pub const MAX_DEPTH: usize = 6;
/// The characters of a selection's text; a longer one is cut by the page, which
/// says so (`truncated`).
pub const MAX_SELECTION_CHARS: usize = 50_000;
/// The rectangles of a selection: one for each line **in view**, which is what
/// the bar points at. With more lines in view than this, the page keeps the
/// first half and the last half of those that are in view.
pub const MAX_RECTS: usize = 64;
/// The characters of the word under the pointer.
pub const MAX_WORD_CHARS: usize = 128;
/// The characters of an address that a link or a note carries.
pub const MAX_HREF_CHARS: usize = 2048;
/// The characters of the `key` of a key event (`ArrowLeft`, `g`, a space).
pub const MAX_KEY_CHARS: usize = 32;
/// The spans of a footnote's note.
pub const MAX_NOTE_SPANS: usize = 128;
/// The characters of one span of a note.
pub const MAX_SPAN_CHARS: usize = 4_000;
/// The characters of a whole note, all its spans together.
pub const MAX_NOTE_CHARS: usize = 16_000;
/// The font families that `fonts-missing` names, and the characters of each.
pub const MAX_FAMILIES: usize = 16;
pub const MAX_FAMILY_CHARS: usize = 128;
/// The characters of an error's text and of the name of its module.
pub const MAX_ERROR_CHARS: usize = 2_000;
pub const MAX_MODULE_CHARS: usize = 64;
/// The characters of what is searched for.
pub const MAX_QUERY_CHARS: usize = 256;
/// The characters of the style sheet of the `style` command.
pub const MAX_CSS_CHARS: usize = 128 * 1024;
/// The margin and the width of the column of the `style` command: pixels and
/// characters. Wider than the settings let a person choose, so that the
/// protocol never has to move with them.
pub const MAX_MARGIN: u16 = 200;
pub const MAX_COLUMN_WIDTH: u16 = 200;
/// The largest `visit`: the largest whole number that JavaScript holds exactly.
pub const MAX_VISIT: u64 = (1 << 53) - 1;
/// The characters of a language tag (BCP 47 allows 35 of a well-formed one).
pub const MAX_LANGUAGE_CHARS: usize = 35;
/// The digits of the id in the address of an article.
pub const MAX_ID_DIGITS: usize = 20;
/// The pages of an article.
pub const MAX_PAGES: u32 = 100_000;
/// The matches of a search that the page counts: it stops here, so a `total`
/// of this many means "this many or more" ([`Message::match_count`]).
pub const MAX_MATCHES: u32 = 10_000;
/// How far from the origin a point or a rectangle may be, in pixels: far more
/// than any window, and a number that floating point still holds exactly.
pub const MAX_COORDINATE: f64 = 1_000_000.0;

/// The address of every article that the shell may be told to open: the route
/// of [`Route::Article`](super::scheme::Route::Article), then the id.
pub const ARTICLE_PREFIX: &str = "lectern://reader/article/";

// --- Why a message was refused --------------------------------------------------

/// Why a message could not be read or written. It names a rule and, for a
/// field, the field: never a value that the page sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    /// More than [`MAX_MESSAGE_BYTES`].
    #[error("the message is too big")]
    TooBig,
    /// The bytes are not UTF-8.
    #[error("the message is not UTF-8")]
    NotUtf8,
    /// Brackets deeper than [`MAX_DEPTH`].
    #[error("the message is nested too deep")]
    TooDeep,
    /// Not JSON, not an object, no `v` or no `type`, or a field that is missing
    /// or of the wrong type.
    #[error("the message is malformed")]
    Malformed,
    /// A `v` other than [`VERSION`].
    #[error("the message is of another version")]
    Version,
    /// A `type` that this end does not know.
    #[error("the message is of an unknown type")]
    UnknownType,
    /// A field that breaks a rule.
    #[error("the field `{field}` is refused: {problem}")]
    Field {
        field: &'static str,
        problem: Problem,
    },
}

/// The rule that a field broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    #[error("too long")]
    TooLong,
    #[error("too many")]
    TooMany,
    #[error("not a finite number")]
    NotFinite,
    #[error("out of its range")]
    OutOfRange,
    /// Empty where a text is needed, or a character that the field cannot
    /// hold (a NUL anywhere, a control character in an address).
    #[error("not valid")]
    Invalid,
}

fn refuse(field: &'static str, problem: Problem) -> ProtocolError {
    ProtocolError::Field { field, problem }
}

// --- The pieces -----------------------------------------------------------------

/// A rectangle in CSS pixels, from the top left of the page's viewport and
/// **not** multiplied by the zoom of the view: the app does that.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    fn validate(self, field: &'static str) -> Result<(), ProtocolError> {
        coordinate(field, self.x)?;
        coordinate(field, self.y)?;
        extent(field, self.width)?;
        extent(field, self.height)
    }
}

/// Page `page` of `pages`, both counted from 1, in the paged layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageOf {
    pub page: u32,
    pub pages: u32,
}

/// A stretch of a footnote's note, with the marks that the design has: bold,
/// italic, code and link. No HTML anywhere: the app draws the marks itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub code: bool,
    /// The address, when the stretch is a link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

/// Where a click on a link goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum LinkTarget {
    /// Out of the article (`http`, `https` or `mailto`, and nothing else): the
    /// app decides whether and how to open it.
    External { href: String },
    /// Inside the article, as the text wrote it (`#section-2`). The page goes
    /// there by itself; the message is only a notice.
    Internal { href: String },
    /// A note of the article (a footnote or an endnote): the app opens its
    /// popover, with the text of the note.
    Footnote { href: String, note: Vec<Span> },
}

/// How many matches a search has, as the page counted them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchCount {
    Exact(u32),
    /// The page stopped counting: there are this many or more.
    AtLeast(u32),
}

// --- From the page to the app ------------------------------------------------------

/// What the page tells the app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Message {
    /// The shell is loaded and its modules are installed: it takes commands.
    Ready,
    /// The view moved: the place (the first visible line) and what was seen
    /// (the end of the last), both 0 to 1 of the text, and `seen` never behind
    /// `place`; the page of the paged layouts; and whether the end of the
    /// article is in view.
    Relocate {
        /// The opening that this message is from ([`MAX_VISIT`]); the shell
        /// stamps it, and the app drops what is from another one.
        visit: u64,
        place: f64,
        seen: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<PageOf>,
        end_in_view: bool,
        /// True only after a gesture of the person (a key, the wheel, a touch,
        /// the caret, a link); false, and left out, for the page's own moves
        /// (a restore, a new layout, a late image). The app saves a place only
        /// when it is true.
        #[serde(default, skip_serializing_if = "is_false")]
        moved: bool,
        /// The columns in use: 1 or 2.
        columns: u8,
    },
    /// The selection changed. `collapsed` is the selection gone, with no text
    /// and no rectangle. The text is cut at [`MAX_SELECTION_CHARS`] and
    /// `truncated` says so.
    Selection {
        /// The opening that this message is from ([`MAX_VISIT`]); the shell
        /// stamps it, and the app drops what is from another one.
        visit: u64,
        text: String,
        rects: Vec<Rect>,
        collapsed: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        truncated: bool,
    },
    /// The reader asked for a menu (a right click or a long touch) at a point,
    /// and what is there: the selection, an external link, the word.
    ContextMenu {
        /// The opening that this message is from ([`MAX_VISIT`]); the shell
        /// stamps it, and the app drops what is from another one.
        visit: u64,
        x: f64,
        y: f64,
        on_selection: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        word: Option<String>,
    },
    /// A key that the page does not consume and gives back to the app.
    Key {
        /// The opening that this message is from ([`MAX_VISIT`]); the shell
        /// stamps it, and the app drops what is from another one.
        visit: u64,
        /// The `key` of the DOM event.
        key: String,
        #[serde(default, skip_serializing_if = "is_false")]
        ctrl: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        alt: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        shift: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        meta: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        repeat: bool,
    },
    /// A click on a link, and where the link is (for a popover to point at).
    Link {
        /// The opening that this message is from ([`MAX_VISIT`]); the shell
        /// stamps it, and the app drops what is from another one.
        visit: u64,
        target: LinkTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Rect>,
    },
    /// The answer to a `find`: the match that is current (from 0; none when
    /// there are none) and how many there are. `id` is the one of the command.
    /// The count stops at [`MAX_MATCHES`]: see [`Message::match_count`].
    FindResult {
        /// The opening that this message is from ([`MAX_VISIT`]); the shell
        /// stamps it, and the app drops what is from another one.
        visit: u64,
        id: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
        total: u32,
    },
    /// Fonts that the style asked for and the page could not load.
    FontsMissing {
        /// The opening that this message is from ([`MAX_VISIT`]); the shell
        /// stamps it, and the app drops what is from another one.
        visit: u64,
        families: Vec<String>,
    },
    /// A module of the page failed, or one is missing. For the log: the text is
    /// built from the name and the message of the exception, never shown to the
    /// reader and never stored.
    Error {
        /// The opening, when the shell knows one: an error before the first
        /// `open` has none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        visit: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        module: Option<String>,
        text: String,
    },
}

impl Message {
    /// The types that the page may send, as they are written in `type`.
    pub const TYPES: &'static [&'static str] = &[
        "ready",
        "relocate",
        "selection",
        "context-menu",
        "key",
        "link",
        "find-result",
        "fonts-missing",
        "error",
    ];

    /// Reads a message that the page sent.
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        decode(bytes)
    }

    /// Writes the message as the page does (the examples and the tests of the
    /// page use it); refuses what the decoder would.
    pub fn encode(&self) -> Result<String, ProtocolError> {
        encode(self)
    }

    /// The opening that the message is from: none for `ready`, and for an
    /// `error` that the shell sent before any `open`.
    pub fn visit(&self) -> Option<u64> {
        match self {
            Self::Ready => None,
            Self::Error { visit, .. } => *visit,
            Self::Relocate { visit, .. }
            | Self::Selection { visit, .. }
            | Self::ContextMenu { visit, .. }
            | Self::Key { visit, .. }
            | Self::Link { visit, .. }
            | Self::FindResult { visit, .. }
            | Self::FontsMissing { visit, .. } => Some(*visit),
        }
    }

    /// The count of a `find-result`: exact, or "at least" when the page stopped
    /// counting at [`MAX_MATCHES`] (the bar shows "10,000+").
    pub fn match_count(&self) -> Option<MatchCount> {
        match self {
            Self::FindResult { total, .. } if *total >= MAX_MATCHES => {
                Some(MatchCount::AtLeast(MAX_MATCHES))
            }
            Self::FindResult { total, .. } => Some(MatchCount::Exact(*total)),
            _ => None,
        }
    }

    /// The place and what was seen of a `relocate`, which the decoder has
    /// already checked.
    pub fn reading_place(&self) -> Option<ReadingPlace> {
        match self {
            Self::Relocate { place, seen, .. } => ReadingPlace::new(*place, *seen),
            _ => None,
        }
    }
}

impl Wire for Message {
    const TYPES: &'static [&'static str] = Self::TYPES;

    fn validate(&self) -> Result<(), ProtocolError> {
        match self {
            Self::Ready => Ok(()),
            Self::Relocate {
                visit,
                place,
                seen,
                page,
                columns,
                ..
            } => {
                check_visit(*visit)?;
                if !(1..=2).contains(columns) {
                    return Err(refuse("columns", Problem::OutOfRange));
                }
                validate_place(*place, *seen)?;
                page.map_or(Ok(()), validate_page)
            }
            Self::Selection {
                visit,
                text,
                rects,
                collapsed,
                ..
            } => {
                check_visit(*visit)?;
                validate_selection(text, rects, *collapsed)
            }
            Self::ContextMenu {
                visit,
                x,
                y,
                link,
                word,
                ..
            } => {
                check_visit(*visit)?;
                coordinate("x", *x)?;
                coordinate("y", *y)?;
                if let Some(link) = link {
                    web_address("link", link)?;
                }
                if let Some(word) = word {
                    filled("word", word, MAX_WORD_CHARS)?;
                }
                Ok(())
            }
            Self::Key { visit, key, .. } => {
                check_visit(*visit)?;
                address_like("key", key, MAX_KEY_CHARS)
            }
            Self::Link {
                visit,
                target,
                rect,
            } => {
                check_visit(*visit)?;
                validate_target(target)?;
                rect.map_or(Ok(()), |rect| rect.validate("rect"))
            }
            Self::FindResult {
                visit,
                index,
                total,
                ..
            } => {
                check_visit(*visit)?;
                validate_matches(*index, *total)
            }
            Self::FontsMissing { visit, families } => {
                check_visit(*visit)?;
                validate_families(families)
            }
            Self::Error {
                visit,
                module,
                text,
            } => {
                if let Some(visit) = visit {
                    check_visit(*visit)?;
                }
                if let Some(module) = module {
                    address_like("module", module, MAX_MODULE_CHARS)?;
                }
                filled("text", text, MAX_ERROR_CHARS)
            }
        }
    }
}

fn validate_place(place: f64, seen: f64) -> Result<(), ProtocolError> {
    unit("place", place)?;
    unit("seen", seen)?;
    if place > seen {
        return Err(refuse("seen", Problem::OutOfRange));
    }
    Ok(())
}

fn validate_selection(text: &str, rects: &[Rect], collapsed: bool) -> Result<(), ProtocolError> {
    limited("text", text, MAX_SELECTION_CHARS)?;
    count("rects", rects.len(), MAX_RECTS)?;
    for rect in rects {
        rect.validate("rects")?;
    }
    if collapsed && !(text.is_empty() && rects.is_empty()) {
        return Err(refuse("collapsed", Problem::Invalid));
    }
    Ok(())
}

fn validate_matches(index: Option<u32>, total: u32) -> Result<(), ProtocolError> {
    if total > MAX_MATCHES {
        return Err(refuse("total", Problem::OutOfRange));
    }
    match index {
        Some(index) if index >= total => Err(refuse("index", Problem::OutOfRange)),
        _ => Ok(()),
    }
}

fn validate_families(families: &[String]) -> Result<(), ProtocolError> {
    if families.is_empty() {
        return Err(refuse("families", Problem::Invalid));
    }
    count("families", families.len(), MAX_FAMILIES)?;
    families
        .iter()
        .try_for_each(|family| filled("families", family, MAX_FAMILY_CHARS))
}

fn validate_page(page: PageOf) -> Result<(), ProtocolError> {
    if page.pages == 0 || page.pages > MAX_PAGES {
        return Err(refuse("pages", Problem::OutOfRange));
    }
    if page.page == 0 || page.page > page.pages {
        return Err(refuse("page", Problem::OutOfRange));
    }
    Ok(())
}

fn validate_target(target: &LinkTarget) -> Result<(), ProtocolError> {
    match target {
        LinkTarget::External { href } => web_address("href", href),
        LinkTarget::Internal { href } => address("href", href),
        LinkTarget::Footnote { href, note } => {
            address("href", href)?;
            if note.is_empty() {
                return Err(refuse("note", Problem::Invalid));
            }
            count("note", note.len(), MAX_NOTE_SPANS)?;
            let mut characters = 0;
            for span in note {
                limited("note", &span.text, MAX_SPAN_CHARS)?;
                if let Some(href) = &span.href {
                    web_address("note", href)?;
                }
                characters += span.text.chars().count();
            }
            if characters > MAX_NOTE_CHARS {
                return Err(refuse("note", Problem::TooLong));
            }
            Ok(())
        }
    }
}

// --- From the app to the page ----------------------------------------------------------

/// The direction of the article's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Dir {
    Ltr,
    Rtl,
}

/// Where `goto` goes. `next` and `previous` are a page when paged and a screen
/// when scrolled.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Goto {
    Next,
    Previous,
    Start,
    End,
    /// A place, 0 to 1 of the text, as [`ReadingPlace::place`] holds it.
    Place(f64),
}

/// Which match a `find` goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FindStep {
    /// A new search: the first match from where the reader is.
    First,
    Next,
    Previous,
}

/// What the app tells the page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Command {
    /// Opens the article at `address` (one of [`ARTICLE_PREFIX`]), in its
    /// language and direction, at the stored `place` when there is one.
    Open {
        /// The opening, raised by one at each `open` (also when the same
        /// article is opened again), from 1 to [`MAX_VISIT`]: the page stamps
        /// it on what it sends back.
        visit: u64,
        address: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        dir: Dir,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<f64>,
    },
    /// The style: the sheet of the settings, and the attributes of the root of
    /// the page and the numbers of the paginator (`style::Styles`).
    Style { css: String, attrs: PageAttrs },
    /// Turns or jumps.
    Goto { to: Goto },
    /// Searches the article; the page answers with `find-result` and the same
    /// `id`.
    Find {
        id: u32,
        query: String,
        step: FindStep,
    },
    /// Clears the marks of the search.
    FindClear,
    /// Clears the selection.
    ClearSelection,
    /// The wheel, in the paged layouts, where GTK takes it: the page scrolls
    /// the table, the code or the formula under the pointer (`x`, `y`, in CSS
    /// pixels of the view) if it still can, and turns the page otherwise.
    /// `dx` and `dy` are the deltas of the wheel. In the scrolled layout the
    /// wheel is WebKit's and this is not sent.
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
        /// True for a notch of a mouse wheel (GTK's unit `Wheel`), which is one
        /// page each; false for a touchpad (`Surface`), whose pixels add up to
        /// a page. The page cannot tell them apart by the pixels.
        notch: bool,
    },
    /// Turns the text cursor on or off (F7).
    Caret { on: bool },
}

impl From<Styles> for Command {
    fn from(styles: Styles) -> Self {
        Self::Style {
            css: styles.css,
            attrs: styles.attrs,
        }
    }
}

impl Command {
    /// The types that the app may send, as they are written in `type`.
    pub const TYPES: &'static [&'static str] = &[
        "open",
        "style",
        "goto",
        "find",
        "find-clear",
        "clear-selection",
        "wheel",
        "caret",
    ];

    /// Reads a command (the tests of the page and of the app use it).
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        decode(bytes)
    }

    /// Writes the command as the text that the app hands to the page: the
    /// JSON of one object, which is also a JavaScript expression.
    pub fn encode(&self) -> Result<String, ProtocolError> {
        encode(self)
    }
}

impl Wire for Command {
    const TYPES: &'static [&'static str] = Self::TYPES;

    fn validate(&self) -> Result<(), ProtocolError> {
        match self {
            Self::Open {
                visit,
                address,
                language,
                place,
                ..
            } => {
                check_visit(*visit)?;
                validate_article(address)?;
                if let Some(language) = language {
                    validate_language(language)?;
                }
                place.map_or(Ok(()), |place| unit("place", place))
            }
            Self::Style { css, attrs } => {
                limited("css", css, MAX_CSS_CHARS)?;
                if attrs.margin > MAX_MARGIN {
                    return Err(refuse("margin", Problem::OutOfRange));
                }
                if attrs.column_width == 0 || attrs.column_width > MAX_COLUMN_WIDTH {
                    return Err(refuse("column_width", Problem::OutOfRange));
                }
                Ok(())
            }
            Self::Goto { to } => match to {
                Goto::Place(place) => unit("to", *place),
                _ => Ok(()),
            },
            Self::Find { query, .. } => filled("query", query, MAX_QUERY_CHARS),
            Self::Wheel { x, y, dx, dy, .. } => {
                coordinate("x", *x)?;
                coordinate("y", *y)?;
                coordinate("dx", *dx)?;
                coordinate("dy", *dy)
            }
            Self::FindClear | Self::ClearSelection | Self::Caret { .. } => Ok(()),
        }
    }
}

fn validate_article(address: &str) -> Result<(), ProtocolError> {
    let Some(id) = address.strip_prefix(ARTICLE_PREFIX) else {
        return Err(refuse("address", Problem::Invalid));
    };
    if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(refuse("address", Problem::Invalid));
    }
    if id.len() > MAX_ID_DIGITS {
        return Err(refuse("address", Problem::TooLong));
    }
    Ok(())
}

fn validate_language(language: &str) -> Result<(), ProtocolError> {
    if language.is_empty()
        || !language
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(refuse("language", Problem::Invalid));
    }
    if language.chars().count() > MAX_LANGUAGE_CHARS {
        return Err(refuse("language", Problem::TooLong));
    }
    Ok(())
}

// --- The rules of a field --------------------------------------------------------

#[allow(clippy::trivially_copy_pass_by_ref)] // the signature serde's `skip_serializing_if` calls
fn is_false(flag: &bool) -> bool {
    !*flag
}

/// A number from `low` to `high`.
fn number(field: &'static str, value: f64, low: f64, high: f64) -> Result<(), ProtocolError> {
    if !value.is_finite() {
        Err(refuse(field, Problem::NotFinite))
    } else if value < low || value > high {
        Err(refuse(field, Problem::OutOfRange))
    } else {
        Ok(())
    }
}

/// A fraction of the text: 0 to 1.
fn unit(field: &'static str, value: f64) -> Result<(), ProtocolError> {
    number(field, value, 0.0, 1.0)
}

/// A position on the page, which may be a little outside it.
fn coordinate(field: &'static str, value: f64) -> Result<(), ProtocolError> {
    number(field, value, -MAX_COORDINATE, MAX_COORDINATE)
}

/// A width or a height.
fn extent(field: &'static str, value: f64) -> Result<(), ProtocolError> {
    number(field, value, 0.0, MAX_COORDINATE)
}

fn count(field: &'static str, len: usize, most: usize) -> Result<(), ProtocolError> {
    if len > most {
        Err(refuse(field, Problem::TooMany))
    } else {
        Ok(())
    }
}

/// A text of at most `most` characters, with no NUL (it may be empty).
fn limited(field: &'static str, text: &str, most: usize) -> Result<(), ProtocolError> {
    // Counting stops one past the limit: a hostile text is not walked whole.
    if text.chars().take(most + 1).count() > most {
        Err(refuse(field, Problem::TooLong))
    } else if text.contains('\0') {
        Err(refuse(field, Problem::Invalid))
    } else {
        Ok(())
    }
}

/// A text that is not empty, at most `most` characters, with no NUL.
fn filled(field: &'static str, text: &str, most: usize) -> Result<(), ProtocolError> {
    limited(field, text, most)?;
    if text.is_empty() {
        Err(refuse(field, Problem::Invalid))
    } else {
        Ok(())
    }
}

/// A text that is not empty and has no control character: a key, an address.
fn address_like(field: &'static str, text: &str, most: usize) -> Result<(), ProtocolError> {
    filled(field, text, most)?;
    if text.chars().any(char::is_control) {
        Err(refuse(field, Problem::Invalid))
    } else {
        Ok(())
    }
}

/// A `visit`: from 1 to [`MAX_VISIT`].
fn check_visit(visit: u64) -> Result<(), ProtocolError> {
    if (1..=MAX_VISIT).contains(&visit) {
        Ok(())
    } else {
        Err(refuse("visit", Problem::OutOfRange))
    }
}

/// An address that the app may open: `http`, `https` or `mailto`, and
/// something after the scheme. Nothing else: not `javascript:`, `data:`,
/// `file:`, `blob:` or `lectern:`, and not a relative address.
fn web_address(field: &'static str, text: &str) -> Result<(), ProtocolError> {
    address(field, text)?;
    let allowed = text.split_once(':').is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && ["http", "https", "mailto"]
                .iter()
                .any(|known| scheme.eq_ignore_ascii_case(known))
    });
    if allowed {
        Ok(())
    } else {
        Err(refuse(field, Problem::Invalid))
    }
}

/// The address of a link.
fn address(field: &'static str, text: &str) -> Result<(), ProtocolError> {
    address_like(field, text, MAX_HREF_CHARS)
}

// --- Reading and writing -----------------------------------------------------------

/// What [`Message`] and [`Command`] have in common: the types they carry and
/// the rules their fields follow.
trait Wire: Serialize + DeserializeOwned {
    const TYPES: &'static [&'static str];

    fn validate(&self) -> Result<(), ProtocolError>;
}

fn decode<T: Wire>(bytes: &[u8]) -> Result<T, ProtocolError> {
    if bytes.len() > MAX_MESSAGE_BYTES {
        return Err(ProtocolError::TooBig);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ProtocolError::NotUtf8)?;
    if depth(text) > MAX_DEPTH {
        return Err(ProtocolError::TooDeep);
    }
    let Ok(Value::Object(mut object)) = serde_json::from_str::<Value>(text) else {
        return Err(ProtocolError::Malformed);
    };
    match object.remove("v") {
        Some(Value::Number(version)) if version.as_u64() == Some(VERSION) => {}
        // Another whole number is another version; a fraction is no version at all.
        Some(Value::Number(version)) if version.is_u64() || version.is_i64() => {
            return Err(ProtocolError::Version)
        }
        _ => return Err(ProtocolError::Malformed),
    }
    match object.get("type") {
        Some(Value::String(name)) if T::TYPES.contains(&name.as_str()) => {}
        Some(Value::String(_)) => return Err(ProtocolError::UnknownType),
        _ => return Err(ProtocolError::Malformed),
    }
    let value: T =
        serde_json::from_value(Value::Object(object)).map_err(|_| ProtocolError::Malformed)?;
    value.validate()?;
    Ok(value)
}

fn encode<T: Wire>(value: &T) -> Result<String, ProtocolError> {
    // `serde_json` writes a number that is not finite as `null`: refuse it first.
    value.validate()?;
    let Ok(Value::Object(mut object)) = serde_json::to_value(value) else {
        return Err(ProtocolError::Malformed);
    };
    object.insert("v".to_owned(), VERSION.into());
    let text =
        serde_json::to_string(&Value::Object(object)).map_err(|_| ProtocolError::Malformed)?;
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(ProtocolError::TooBig);
    }
    Ok(text)
}

/// How deep the brackets of a JSON text go (the text may not be valid JSON:
/// this is a pass before the parser, which has a limit of its own, much higher).
fn depth(text: &str) -> usize {
    let (mut now, mut deepest) = (0_usize, 0_usize);
    let (mut in_string, mut escaped) = (false, false);
    for byte in text.bytes() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                now += 1;
                deepest = deepest.max(now);
            }
            b'}' | b']' => now = now.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

// --- What arrives from the page --------------------------------------------------------

/// The door of what the page sends: it decodes, counts and drops. The app holds
/// one for each view; a message that does not decode is never an error of the
/// app, only a number here and a line in the log (with the rule, not the text).
///
/// It also keeps the **visit**: the number of the last `open`, which the app
/// raises by one at each one ([`Intake::open`]). A message that is from another visit (an article
/// that was closed, a page that was still answering the one before) is dropped
/// and counted as `stale`.
#[derive(Debug, Default)]
pub struct Intake {
    visit: u64,
    accepted: u64,
    dropped: u64,
    stale: u64,
    last_drop: Option<ProtocolError>,
}

impl Intake {
    pub fn new() -> Self {
        Self::default()
    }

    /// Writes the `open` of the next visit and, only when it was written,
    /// makes that visit the current one. `make` gets the number (from 1, and
    /// again from 1 after [`MAX_VISIT`]) and builds the command, which must be
    /// an `Open` that carries it. If the command cannot be written (a limit, a
    /// bad address), the visit does not change: the article on the screen goes
    /// on with its own, and what it sends is still taken.
    pub fn open(&mut self, make: impl FnOnce(u64) -> Command) -> Result<String, ProtocolError> {
        let next = if self.visit >= MAX_VISIT {
            1
        } else {
            self.visit + 1
        };
        let command = make(next);
        if !matches!(command, Command::Open { visit, .. } if visit == next) {
            return Err(refuse("visit", Problem::Invalid));
        }
        let text = command.encode()?;
        self.visit = next;
        Ok(text)
    }

    /// The visit of the last `open`; 0 before the first.
    pub fn visit(&self) -> u64 {
        self.visit
    }

    /// The message that `bytes` hold, or `None` when it was dropped: it does
    /// not decode, or it is from another visit than the current one.
    pub fn receive(&mut self, bytes: &[u8]) -> Option<Message> {
        match Message::decode(bytes) {
            Ok(message) if message.visit().is_some_and(|visit| visit != self.visit) => {
                self.stale += 1;
                tracing::debug!(
                    "dropped a message of another visit of the page (it is {:?}, the current one is {})",
                    message.visit(),
                    self.visit
                );
                None
            }
            Ok(message) => {
                self.accepted += 1;
                Some(message)
            }
            Err(error) => {
                self.dropped += 1;
                self.last_drop = Some(error);
                // A page of another version is not a bug of one message.
                if error == ProtocolError::Version {
                    tracing::warn!(%error, "the page speaks another version of the protocol");
                } else {
                    tracing::debug!(%error, "dropped a message of the page");
                }
                None
            }
        }
    }

    /// How many messages were taken.
    pub fn accepted(&self) -> u64 {
        self.accepted
    }

    /// How many messages did not decode.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// How many messages were from another visit than the current one.
    pub fn stale(&self) -> u64 {
        self.stale
    }

    /// Why the last message that did not decode was dropped.
    pub fn last_drop(&self) -> Option<ProtocolError> {
        self.last_drop
    }
}
#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::*;

    // --- The examples ---------------------------------------------------------

    fn golden_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reader/protocol/golden")
    }

    /// The examples, as (file name, text), without the index.
    fn goldens() -> Vec<(String, String)> {
        let mut found = Vec::new();
        for entry in fs::read_dir(golden_dir()).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if name != "index.json" && entry.path().is_file() {
                let text = fs::read_to_string(golden_dir().join(&name)).unwrap();
                found.push((name, text));
            }
        }
        found.sort();
        found
    }

    fn of_kind(kind: &str) -> Vec<(String, String)> {
        goldens()
            .into_iter()
            .filter(|(name, _)| name.starts_with(kind))
            .collect()
    }

    /// The same JSON, whatever the order of the keys and whether a whole number
    /// was written `24` or `24.0`.
    fn same_json(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
            (Value::Array(a), Value::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_json(a, b))
            }
            (Value::Object(a), Value::Object(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .all(|(key, a)| b.get(key).is_some_and(|b| same_json(a, b)))
            }
            _ => a == b,
        }
    }

    fn types_of(files: &[(String, String)]) -> BTreeSet<String> {
        files
            .iter()
            .map(|(_, text)| {
                let value: Value = serde_json::from_str(text).unwrap();
                value["type"].as_str().unwrap().to_owned()
            })
            .collect()
    }

    #[test]
    fn every_message_example_becomes_its_type_and_goes_back_equal() {
        let messages = of_kind("message-");
        assert!(!messages.is_empty());
        for (name, text) in messages {
            let decoded =
                Message::decode(text.as_bytes()).unwrap_or_else(|e| panic!("{name}: {e}"));
            let again = decoded.encode().unwrap();
            let (before, after) = (
                serde_json::from_str::<Value>(&text).unwrap(),
                serde_json::from_str::<Value>(&again).unwrap(),
            );
            assert!(same_json(&before, &after), "{name}: {again}");
            assert_eq!(
                Message::decode(again.as_bytes()).unwrap(),
                decoded,
                "{name}"
            );
        }
    }

    #[test]
    fn every_command_example_becomes_its_type_and_goes_back_equal() {
        let commands = of_kind("command-");
        assert!(!commands.is_empty());
        for (name, text) in commands {
            let decoded =
                Command::decode(text.as_bytes()).unwrap_or_else(|e| panic!("{name}: {e}"));
            let again = decoded.encode().unwrap();
            let (before, after) = (
                serde_json::from_str::<Value>(&text).unwrap(),
                serde_json::from_str::<Value>(&again).unwrap(),
            );
            assert!(same_json(&before, &after), "{name}: {again}");
            assert_eq!(
                Command::decode(again.as_bytes()).unwrap(),
                decoded,
                "{name}"
            );
        }
    }

    #[test]
    fn the_examples_cover_every_type_of_both_directions() {
        let wanted = |types: &[&str]| types.iter().map(|t| (*t).to_owned()).collect();
        assert_eq!(types_of(&of_kind("message-")), wanted(Message::TYPES));
        assert_eq!(types_of(&of_kind("command-")), wanted(Command::TYPES));
        let all = goldens().len();
        assert_eq!(all, of_kind("message-").len() + of_kind("command-").len());
    }

    #[test]
    fn the_index_names_every_example_once() {
        let text = fs::read_to_string(golden_dir().join("index.json")).unwrap();
        let listed: Vec<String> = serde_json::from_str(&text).unwrap();
        let found: Vec<String> = goldens().into_iter().map(|(name, _)| name).collect();
        assert_eq!(listed, found);
    }

    #[test]
    fn a_message_is_not_a_command_and_the_other_way_around() {
        for (_, text) in of_kind("message-") {
            assert_eq!(
                Command::decode(text.as_bytes()),
                Err(ProtocolError::UnknownType)
            );
        }
        for (_, text) in of_kind("command-") {
            assert_eq!(
                Message::decode(text.as_bytes()),
                Err(ProtocolError::UnknownType)
            );
        }
    }

    // --- Helpers --------------------------------------------------------------------

    fn bytes(value: &Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    /// The messages that say which visit they are from.
    const VISITED: &[&str] = &[
        "relocate",
        "selection",
        "context-menu",
        "key",
        "link",
        "find-result",
        "fonts-missing",
    ];

    /// Reads a message built by a test; the fields that every test would
    /// repeat (`visit`, and `columns` of a `relocate`) are put in when the test
    /// did not say them. `raw_message` reads what it is given.
    fn message(value: &Value) -> Result<Message, ProtocolError> {
        let mut value = value.clone();
        let kind = value["type"].as_str().unwrap_or("").to_owned();
        if VISITED.contains(&kind.as_str()) && value.get("visit").is_none() {
            value["visit"] = json!(1);
        }
        if kind == "relocate" && value.get("columns").is_none() {
            value["columns"] = json!(1);
        }
        raw_message(&value)
    }

    fn raw_message(value: &Value) -> Result<Message, ProtocolError> {
        Message::decode(&bytes(value))
    }

    /// Reads a command built by a test, with the `visit` of an `open` put in.
    fn command(value: &Value) -> Result<Command, ProtocolError> {
        let mut value = value.clone();
        if value["type"] == "open" && value.get("visit").is_none() {
            value["visit"] = json!(1);
        }
        Command::decode(&bytes(&value))
    }

    fn field(field: &'static str, problem: Problem) -> ProtocolError {
        ProtocolError::Field { field, problem }
    }

    fn decode_either(value: &Value) -> Result<(), ProtocolError> {
        if Message::TYPES.contains(&value["type"].as_str().unwrap_or("")) {
            message(value).map(|_| ())
        } else {
            command(value).map(|_| ())
        }
    }

    fn decodes(value: &Value) -> bool {
        decode_either(value).is_ok()
    }

    /// The limit and one past it: `make(limit)` is accepted, `make(limit + 1)`
    /// is refused as `refused`.
    fn at_the_limit(limit: usize, make: impl Fn(usize) -> Value, refused: ProtocolError) {
        let at = make(limit);
        assert_eq!(decode_either(&at), Ok(()), "at the limit ({limit})");
        let past = make(limit + 1);
        assert_eq!(decode_either(&past), Err(refused), "one past {limit}");
    }

    type Maker = dyn Fn(&str) -> Value;

    fn selection(text: &str) -> Value {
        json!({"v": 1, "type": "selection", "text": text, "rects": [], "collapsed": false})
    }

    fn rect() -> Value {
        json!({"x": 1, "y": 2, "width": 3, "height": 4})
    }

    fn footnote(note: &Value) -> Value {
        json!({"v": 1, "type": "link", "target": {"kind": "footnote", "href": "#n", "note": note}})
    }

    fn open(address: &str) -> Value {
        json!({"v": 1, "type": "open", "address": address, "dir": "ltr"})
    }

    fn with(mut value: Value, key: &str, new: Value) -> Value {
        value[key] = new;
        value
    }

    #[test]
    fn the_limits_are_the_ones_of_the_document() {
        let document = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reader/PROTOCOL.md"),
        )
        .unwrap();
        let said = |number: usize| {
            let digits = number.to_string();
            let mut grouped = String::new();
            for (index, digit) in digits.chars().enumerate() {
                if index > 0 && (digits.len() - index).is_multiple_of(3) {
                    grouped.push(',');
                }
                grouped.push(digit);
            }
            grouped
        };
        for (name, limit, row) in [
            ("MAX_DEPTH", MAX_DEPTH, "Depth of the brackets"),
            (
                "MAX_SELECTION_CHARS",
                MAX_SELECTION_CHARS,
                "Text of a selection",
            ),
            ("MAX_RECTS", MAX_RECTS, "Rectangles of a selection"),
            (
                "MAX_WORD_CHARS",
                MAX_WORD_CHARS,
                "The word under the pointer",
            ),
            ("MAX_HREF_CHARS", MAX_HREF_CHARS, "An address"),
            ("MAX_KEY_CHARS", MAX_KEY_CHARS, "The `key` of a key event"),
            ("MAX_NOTE_SPANS", MAX_NOTE_SPANS, "Spans of a note"),
            ("MAX_SPAN_CHARS", MAX_SPAN_CHARS, "Spans of a note"),
            ("MAX_NOTE_CHARS", MAX_NOTE_CHARS, "Spans of a note"),
            ("MAX_FAMILIES", MAX_FAMILIES, "Families of"),
            ("MAX_FAMILY_CHARS", MAX_FAMILY_CHARS, "Families of"),
            ("MAX_ERROR_CHARS", MAX_ERROR_CHARS, "Text of an `error`"),
            ("MAX_MODULE_CHARS", MAX_MODULE_CHARS, "Text of an `error`"),
            ("MAX_QUERY_CHARS", MAX_QUERY_CHARS, "What is searched for"),
            ("MAX_CSS_CHARS", MAX_CSS_CHARS, "The style sheet"),
            ("MAX_MARGIN", usize::from(MAX_MARGIN), "Margin and column"),
            (
                "MAX_COLUMN_WIDTH",
                usize::from(MAX_COLUMN_WIDTH),
                "Margin and column",
            ),
            ("MAX_LANGUAGE_CHARS", MAX_LANGUAGE_CHARS, "Language tag"),
            ("MAX_ID_DIGITS", MAX_ID_DIGITS, "Digits of the id"),
            (
                "MAX_PAGES",
                usize::try_from(MAX_PAGES).unwrap(),
                "Pages; matches",
            ),
            (
                "MAX_MATCHES",
                usize::try_from(MAX_MATCHES).unwrap(),
                "Pages; matches",
            ),
            ("MAX_COORDINATE", 1_000_000, "A coordinate"),
        ] {
            let line = document
                .lines()
                .find(|line| line.starts_with('|') && line.contains(row))
                .unwrap_or_else(|| panic!("{name}: no row {row:?} in PROTOCOL.md"));
            assert!(
                line.contains(&said(limit)),
                "{name} is {limit}, and the row of PROTOCOL.md says: {line}"
            );
        }
        assert!((MAX_COORDINATE - 1_000_000.0).abs() < f64::EPSILON);
        assert_eq!(MAX_MESSAGE_BYTES, 1 << 20);
        assert!(document.contains("1 MiB (`MAX_MESSAGE_BYTES`)"));
        assert_eq!(VERSION, 1);
    }

    // --- The limits and the refused messages, as data ---------------------------------------

    fn protocol_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reader/protocol")
    }

    /// `reader/protocol/limits.json`, which the page reads too.
    fn limits_file() -> serde_json::Map<String, Value> {
        let text = fs::read_to_string(protocol_dir().join("limits.json")).unwrap();
        match serde_json::from_str(&text).unwrap() {
            Value::Object(map) => map,
            other => panic!("limits.json is not an object: {other}"),
        }
    }

    #[test]
    fn the_limits_file_holds_the_constants_and_only_them() {
        let from_file = limits_file();
        #[allow(clippy::cast_precision_loss)]
        let number = |value: u64| value as f64;
        let constants: Vec<(&str, f64)> = vec![
            ("version", number(VERSION)),
            ("max_message_bytes", number(MAX_MESSAGE_BYTES as u64)),
            ("max_depth", number(MAX_DEPTH as u64)),
            ("max_selection_chars", number(MAX_SELECTION_CHARS as u64)),
            ("max_rects", number(MAX_RECTS as u64)),
            ("max_word_chars", number(MAX_WORD_CHARS as u64)),
            ("max_href_chars", number(MAX_HREF_CHARS as u64)),
            ("max_key_chars", number(MAX_KEY_CHARS as u64)),
            ("max_note_spans", number(MAX_NOTE_SPANS as u64)),
            ("max_span_chars", number(MAX_SPAN_CHARS as u64)),
            ("max_note_chars", number(MAX_NOTE_CHARS as u64)),
            ("max_families", number(MAX_FAMILIES as u64)),
            ("max_family_chars", number(MAX_FAMILY_CHARS as u64)),
            ("max_error_chars", number(MAX_ERROR_CHARS as u64)),
            ("max_module_chars", number(MAX_MODULE_CHARS as u64)),
            ("max_query_chars", number(MAX_QUERY_CHARS as u64)),
            ("max_css_chars", number(MAX_CSS_CHARS as u64)),
            ("max_margin", f64::from(MAX_MARGIN)),
            ("max_column_width", f64::from(MAX_COLUMN_WIDTH)),
            ("max_visit", number(MAX_VISIT)),
            ("max_language_chars", number(MAX_LANGUAGE_CHARS as u64)),
            ("max_id_digits", number(MAX_ID_DIGITS as u64)),
            ("max_pages", f64::from(MAX_PAGES)),
            ("max_matches", f64::from(MAX_MATCHES)),
            ("max_coordinate", MAX_COORDINATE),
        ];
        for (name, value) in &constants {
            let said = from_file
                .get(*name)
                .and_then(Value::as_f64)
                .unwrap_or_else(|| panic!("limits.json has no number {name}"));
            assert!(
                (said - value).abs() < f64::EPSILON,
                "{name}: {said} and {value}"
            );
        }
        let names: BTreeSet<&str> = constants.iter().map(|(name, _)| *name).collect();
        let listed: BTreeSet<&str> = from_file.keys().map(String::as_str).collect();
        assert_eq!(
            listed, names,
            "a limit is in one place and not in the other"
        );
    }

    /// The text of a refused message, built from its file: what it holds, with
    /// its `fill` (a string or a list of the length that the file says, in
    /// terms of the limit it names). `over` builds it one past the limit, as the
    /// file says; otherwise at the limit, which must be read.
    fn refused_bytes(file: &Value, over: bool) -> Vec<u8> {
        if let Some(text) = file.get("text").and_then(Value::as_str) {
            return text.as_bytes().to_vec();
        }
        let limits = limits_file();
        let mut value = file["input"].clone();
        for fill in file
            .get("fill")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let limit = file["limit"]
                .as_str()
                .map(|name| usize::try_from(limits[name].as_u64().unwrap()).unwrap());
            let length = match &fill["length"] {
                Value::String(rule) if rule == "limit+1" => limit.unwrap() + usize::from(over),
                Value::Number(number) => usize::try_from(number.as_u64().unwrap()).unwrap(),
                other => panic!("a length that nobody knows: {other}"),
            };
            let prefix = fill.get("prefix").and_then(Value::as_str).unwrap_or("");
            let built = if fill.get("as").and_then(Value::as_str) == Some("array") {
                Value::Array(vec![fill["with"].clone(); length])
            } else {
                let counted = if fill.get("prefix_counts").is_some() {
                    prefix.chars().count()
                } else {
                    0
                };
                let word = fill["with"].as_str().unwrap();
                Value::String(format!("{prefix}{}", word.repeat(length - counted)))
            };
            let mut pointer = String::new();
            for step in fill["path"].as_array().unwrap() {
                pointer.push('/');
                pointer.push_str(
                    &step
                        .as_str()
                        .map_or_else(|| step.to_string(), str::to_owned),
                );
            }
            *value
                .pointer_mut(&pointer)
                .unwrap_or_else(|| panic!("no {pointer}")) = built;
        }
        bytes(&value)
    }

    /// Names the refusal as the files do: `malformed`, `version`, `too-deep`,
    /// `unknown-type`, or the field and its problem.
    fn named(error: ProtocolError) -> Value {
        match error {
            ProtocolError::TooBig => json!({"error": "too-big"}),
            ProtocolError::NotUtf8 => json!({"error": "not-utf-8"}),
            ProtocolError::TooDeep => json!({"error": "too-deep"}),
            ProtocolError::Malformed => json!({"error": "malformed"}),
            ProtocolError::Version => json!({"error": "version"}),
            ProtocolError::UnknownType => json!({"error": "unknown-type"}),
            ProtocolError::Field { field, problem } => json!({
                "error": "field",
                "field": field,
                "problem": match problem {
                    Problem::TooLong => "too-long",
                    Problem::TooMany => "too-many",
                    Problem::NotFinite => "not-finite",
                    Problem::OutOfRange => "out-of-range",
                    Problem::Invalid => "invalid",
                },
            }),
        }
    }

    fn refused_files() -> Vec<(String, Value)> {
        let dir = golden_dir().join("refused");
        let mut found = Vec::new();
        for entry in fs::read_dir(&dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if name != "index.json" {
                let text = fs::read_to_string(dir.join(&name)).unwrap();
                found.push((name, serde_json::from_str(&text).unwrap()));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    fn read_as(file: &Value, bytes: &[u8]) -> Result<(), ProtocolError> {
        match file["direction"].as_str().unwrap() {
            "message" => Message::decode(bytes).map(drop),
            "command" => Command::decode(bytes).map(drop),
            other => panic!("a direction that nobody knows: {other}"),
        }
    }

    #[test]
    fn every_refused_message_is_refused_for_the_reason_its_file_gives() {
        let files = refused_files();
        assert!(files.len() > 50, "{} files", files.len());
        for (name, file) in &files {
            let said = &file["refused"];
            let got =
                read_as(file, &refused_bytes(file, true)).expect_err(&format!("{name} was read"));
            assert_eq!(&named(got), said, "{name}");
            assert!(
                file["why"].as_str().is_some_and(|why| !why.is_empty()),
                "{name}"
            );
        }
    }

    #[test]
    fn what_is_at_the_limit_of_a_refused_message_is_read() {
        let mut tried = 0;
        for (name, file) in refused_files() {
            let by_rule = file
                .get("fill")
                .and_then(Value::as_array)
                .is_some_and(|fills| fills.iter().any(|fill| fill["length"] == "limit+1"));
            if by_rule {
                let at = refused_bytes(&file, false);
                assert_eq!(read_as(&file, &at), Ok(()), "{name} at the limit");
                tried += 1;
            }
        }
        assert!(tried >= 15, "{tried} files built at the limit");
    }

    #[test]
    fn the_refused_messages_try_every_limit_that_a_file_can_hold() {
        let named: BTreeSet<String> = refused_files()
            .iter()
            .filter_map(|(_, file)| file["limit"].as_str().map(str::to_owned))
            .collect();
        // A message of a megabyte is not kept in a file: its test is in this one.
        let apart = ["version", "max_message_bytes"];
        for key in limits_file().keys() {
            if !apart.contains(&key.as_str()) {
                assert!(named.contains(key), "no refused message for {key}");
            }
        }
        for key in &named {
            assert!(
                limits_file().contains_key(key),
                "{key} is not in limits.json"
            );
        }
    }

    #[test]
    fn a_refused_message_that_a_page_cannot_tell_says_why() {
        // `core_only` is for what JavaScript cannot see (`JSON.parse` reads 1.0
        // as 1): the core refuses it, the page has no way to.
        let files = refused_files();
        let only: Vec<&str> = files
            .iter()
            .filter(|(_, file)| file.get("core_only").is_some())
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(only, ["visit-with-a-point.json"]);
        for (name, file) in &files {
            if let Some(why) = file.get("core_only") {
                assert!(why.as_str().is_some_and(|why| why.len() > 20), "{name}");
            }
        }
    }

    #[test]
    fn the_index_of_the_refused_names_every_file() {
        let dir = golden_dir().join("refused");
        let text = fs::read_to_string(dir.join("index.json")).unwrap();
        let listed: Vec<String> = serde_json::from_str(&text).unwrap();
        let found: Vec<String> = refused_files().into_iter().map(|(name, _)| name).collect();
        assert_eq!(listed, found);
    }

    #[test]
    fn the_examples_hold_every_value_of_a_choice() {
        let values = |kind: &str, path: &[&str]| -> BTreeSet<String> {
            of_kind(kind)
                .into_iter()
                .filter_map(|(_, text)| {
                    let mut value: Value = serde_json::from_str(&text).unwrap();
                    for step in path {
                        value = value.get(step)?.clone();
                    }
                    Some(match value {
                        Value::String(text) => text,
                        other => other.to_string(),
                    })
                })
                .collect()
        };
        let set = |names: &[&str]| -> BTreeSet<String> {
            names.iter().map(|n| (*n).to_owned()).collect()
        };
        assert_eq!(
            values("command-style", &["attrs", "layout"]),
            set(&["scrolled", "paged", "two"])
        );
        assert_eq!(
            values("command-style", &["attrs", "background"]),
            set(&["system", "light", "sepia", "dark", "black"])
        );
        assert_eq!(
            values("command-style", &["attrs", "theme"]),
            set(&["light", "dark"])
        );
        assert_eq!(
            values("command-style", &["attrs", "indent"]),
            set(&["true", "false"])
        );
        assert_eq!(values("command-open", &["dir"]), set(&["ltr", "rtl"]));
        assert_eq!(
            values("command-find", &["step"]),
            set(&["first", "previous"])
                .union(&set(&["next"]))
                .cloned()
                .collect()
        );
        assert_eq!(values("message-relocate", &["moved"]), set(&["true"]));
        assert_eq!(values("message-relocate", &["columns"]), set(&["1", "2"]));
        assert_eq!(
            values("message-link", &["target", "kind"]),
            set(&["external", "internal", "footnote"])
        );
    }

    // --- The visit, who moved, the wheel, the addresses ---------------------------------------

    /// The example of each message that carries a visit, as JSON.
    fn visited_examples() -> Vec<(String, Value)> {
        let found: Vec<_> = of_kind("message-")
            .into_iter()
            .map(|(name, text)| (name, serde_json::from_str::<Value>(&text).unwrap()))
            .filter(|(_, value)| VISITED.contains(&value["type"].as_str().unwrap()))
            .collect();
        assert_eq!(
            found
                .iter()
                .map(|(_, v)| v["type"].as_str().unwrap())
                .collect::<BTreeSet<_>>()
                .len(),
            VISITED.len()
        );
        found
    }

    #[test]
    fn a_visit_is_a_whole_number_from_one_to_the_largest_that_javascript_holds() {
        for (name, example) in visited_examples() {
            let with_visit = |visit: Value| raw_message(&with(example.clone(), "visit", visit));
            for good in [1, 2, 3, MAX_VISIT] {
                assert!(with_visit(json!(good)).is_ok(), "{name}: {good}");
            }
            for bad in [0, MAX_VISIT + 1, u64::MAX] {
                assert_eq!(
                    with_visit(json!(bad)),
                    Err(field("visit", Problem::OutOfRange)),
                    "{name}: {bad}"
                );
            }
            // No point, no sign, no string, no null: it is a whole number.
            for bad in [
                json!(1.0),
                json!(1.5),
                json!(-1),
                json!("1"),
                json!(null),
                json!(true),
                json!([1]),
            ] {
                assert_eq!(
                    with_visit(bad.clone()),
                    Err(ProtocolError::Malformed),
                    "{name}: {bad}"
                );
            }
            let mut missing = example.clone();
            missing.as_object_mut().unwrap().remove("visit");
            assert_eq!(
                raw_message(&missing),
                Err(ProtocolError::Malformed),
                "{name}"
            );
        }
        // `1.0` written by hand, not by `json!`.
        let text = r#"{"v":1,"type":"fonts-missing","visit":1.0,"families":["a"]}"#;
        assert_eq!(
            Message::decode(text.as_bytes()),
            Err(ProtocolError::Malformed)
        );
    }

    #[test]
    fn a_ready_has_no_visit_and_an_error_may_have_one() {
        assert_eq!(
            Message::decode(br#"{"v":1,"type":"ready"}"#)
                .unwrap()
                .visit(),
            None
        );
        let ready = br#"{"v":1,"type":"ready","visit":7}"#;
        assert_eq!(Message::decode(ready).unwrap().visit(), None);
        let error = |visit: Option<Value>| {
            let mut value = json!({"v": 1, "type": "error", "text": "x"});
            if let Some(visit) = visit {
                value["visit"] = visit;
            }
            raw_message(&value)
        };
        assert_eq!(error(None).unwrap().visit(), None);
        assert_eq!(error(Some(json!(4))).unwrap().visit(), Some(4));
        assert_eq!(
            error(Some(json!(0))),
            Err(field("visit", Problem::OutOfRange))
        );
        assert_eq!(
            error(Some(json!(MAX_VISIT + 1))),
            Err(field("visit", Problem::OutOfRange))
        );
        assert_eq!(error(Some(json!(1.5))), Err(ProtocolError::Malformed));
        for (name, example) in visited_examples() {
            let visit = example["visit"].as_u64();
            assert_eq!(raw_message(&example).unwrap().visit(), visit, "{name}");
        }
    }

    #[test]
    fn an_open_says_its_visit() {
        let open_with = |visit: Value| {
            let mut value = open("lectern://reader/article/1");
            value["visit"] = visit;
            Command::decode(&bytes(&value))
        };
        assert!(open_with(json!(1)).is_ok());
        assert!(open_with(json!(MAX_VISIT)).is_ok());
        assert_eq!(
            open_with(json!(0)),
            Err(field("visit", Problem::OutOfRange))
        );
        assert_eq!(
            open_with(json!(MAX_VISIT + 1)),
            Err(field("visit", Problem::OutOfRange))
        );
        assert_eq!(open_with(json!(2.0)), Err(ProtocolError::Malformed));
        assert_eq!(open_with(json!("2")), Err(ProtocolError::Malformed));
        let without = bytes(&open("lectern://reader/article/1"));
        assert_eq!(Command::decode(&without), Err(ProtocolError::Malformed));
    }

    #[test]
    fn a_relocate_says_who_moved_and_how_many_columns() {
        let relocate = |extra: Value| {
            let mut value = json!({"v": 1, "type": "relocate", "visit": 1, "place": 0.1, "seen": 0.2, "end_in_view": false});
            for (key, new) in extra.as_object().unwrap() {
                value[key] = new.clone();
            }
            raw_message(&value)
        };
        let Ok(Message::Relocate { moved, columns, .. }) = relocate(json!({"columns": 2})) else {
            panic!("not a relocate");
        };
        assert!(!moved, "missing means false");
        assert_eq!(columns, 2);
        let Ok(Message::Relocate { moved, .. }) = relocate(json!({"columns": 1, "moved": true}))
        else {
            panic!("not a relocate");
        };
        assert!(moved);
        assert!(relocate(json!({"columns": 1, "moved": false})).is_ok());
        for bad in [0, 3, 255] {
            assert_eq!(
                relocate(json!({"columns": bad})),
                Err(field("columns", Problem::OutOfRange))
            );
        }
        assert_eq!(relocate(json!({})), Err(ProtocolError::Malformed));
        assert_eq!(
            relocate(json!({"columns": 1.5})),
            Err(ProtocolError::Malformed)
        );
        assert_eq!(
            relocate(json!({"columns": 1, "moved": "yes"})),
            Err(ProtocolError::Malformed)
        );
        assert_eq!(
            relocate(json!({"columns": 1, "moved": 1})),
            Err(ProtocolError::Malformed)
        );
    }

    #[test]
    fn the_wheel_has_a_point_and_two_deltas_that_are_finite() {
        let wheel = |x: f64, y: f64, dx: f64, dy: f64| json!({"v": 1, "type": "wheel", "x": x, "y": y, "dx": dx, "dy": dy, "notch": false});
        assert!(decodes(&wheel(0.0, 0.0, 0.0, 0.0)));
        assert!(decodes(&wheel(-5.5, 300.0, -120.0, 120.0)));
        assert!(decodes(&wheel(
            MAX_COORDINATE,
            -MAX_COORDINATE,
            MAX_COORDINATE,
            -MAX_COORDINATE
        )));
        let past = MAX_COORDINATE + 0.5;
        for (value, name) in [
            (wheel(past, 0.0, 0.0, 0.0), "x"),
            (wheel(0.0, -past, 0.0, 0.0), "y"),
            (wheel(0.0, 0.0, past, 0.0), "dx"),
            (wheel(0.0, 0.0, 0.0, -past), "dy"),
        ] {
            assert_eq!(
                command(&value),
                Err(field(name, Problem::OutOfRange)),
                "{value}"
            );
        }
        assert_eq!(
            command(&json!({"v": 1, "type": "wheel", "x": 1, "y": 1, "dx": 0, "notch": true})),
            Err(ProtocolError::Malformed)
        );
        // `notch` is required, and a boolean.
        let notched = |notch: Value| json!({"v": 1, "type": "wheel", "x": 1, "y": 1, "dx": 0, "dy": 1, "notch": notch});
        assert!(decodes(&notched(json!(true))));
        assert!(decodes(&notched(json!(false))));
        assert_eq!(command(&notched(json!(1))), Err(ProtocolError::Malformed));
        assert_eq!(
            command(&notched(json!("true"))),
            Err(ProtocolError::Malformed)
        );
        assert_eq!(
            command(&notched(json!(null))),
            Err(ProtocolError::Malformed)
        );
        let mut without = notched(json!(true));
        without.as_object_mut().unwrap().remove("notch");
        assert_eq!(command(&without), Err(ProtocolError::Malformed));
        assert_eq!(
            command(&json!({"v": 1, "type": "wheel", "x": 1, "y": 1, "dx": 0})),
            Err(ProtocolError::Malformed)
        );
        for bad in [f64::NAN, f64::INFINITY] {
            for (index, name) in ["x", "y", "dx", "dy"].into_iter().enumerate() {
                let mut numbers = [1.0; 4];
                numbers[index] = bad;
                let [x, y, dx, dy] = numbers;
                assert_eq!(
                    Command::Wheel {
                        x,
                        y,
                        dx,
                        dy,
                        notch: false
                    }
                    .encode(),
                    Err(field(name, Problem::NotFinite))
                );
            }
        }
    }

    /// The addresses that a person's click may open: the three schemes, and
    /// nothing that runs code, reads a file or goes back into the app.
    const OPENED: [&str; 7] = [
        "http://example.org/a",
        "https://example.org/a?b=c#d",
        "HTTPS://EXAMPLE.ORG/",
        "Http://example.org",
        "mailto:ines@example.org",
        "MAILTO:ines@example.org?subject=hi",
        "https://example.org/\u{e9}\u{4e16}",
    ];
    const NOT_OPENED: [&str; 21] = [
        // A scheme that only begins like an accepted one.
        "httpx://example.org/",
        "https2://example.org/",
        "mailtox:ines@example.org",
        "htt:",
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        "data:text/html,<b>x</b>",
        "file:///etc/passwd",
        "blob:lectern://reader/1",
        "lectern://reader/article/1",
        "lectern://image/aa",
        "ftp://example.org/",
        "tel:+5511",
        "//example.org/a",
        "/a/b",
        "#section",
        "example.org",
        "http:",
        "mailto:",
        " https://example.org/",
        "https",
    ];

    #[test]
    fn a_link_to_the_web_is_http_https_or_mailto_and_nothing_else() {
        let external = |href: &str| json!({"v": 1, "type": "link", "target": {"kind": "external", "href": href}});
        let menu = |href: &str| json!({"v": 1, "type": "context-menu", "x": 1, "y": 1, "on_selection": false, "link": href});
        let span = |href: &str| footnote(&json!([{"text": "a", "href": href}]));
        let makers: [(&Maker, &str); 3] = [(&external, "href"), (&menu, "link"), (&span, "note")];
        for (make, name) in makers {
            for good in OPENED {
                assert_eq!(decode_either(&make(good)), Ok(()), "{name}: {good}");
            }
            for bad in NOT_OPENED {
                assert_eq!(
                    decode_either(&make(bad)),
                    Err(field(name, Problem::Invalid)),
                    "{name}: {bad}"
                );
            }
            for bad in ["java\tscript:alert(1)", "https://a.b/\n", "http://a\u{0}b"] {
                assert!(decode_either(&make(bad)).is_err(), "{name}: {bad:?}");
            }
        }
    }

    #[test]
    fn a_link_inside_the_article_is_as_the_text_wrote_it() {
        let internal = |href: &str| json!({"v": 1, "type": "link", "target": {"kind": "internal", "href": href}});
        for href in [
            "#section-2",
            "chapter.html#x",
            "../a",
            "lectern://reader/article/1#a",
        ] {
            assert!(decodes(&internal(href)), "{href}");
        }
        // The address of a note is the one of its mark in the text.
        assert!(decodes(&footnote(&json!([{"text": "a"}]))));
    }

    #[test]
    fn a_module_has_a_name_with_no_control_character() {
        let error = |module: &str| json!({"v": 1, "type": "error", "module": module, "text": "x"});
        assert!(decodes(&error("selection")));
        for bad in ["a\nb", "a\u{1b}[31m", "a\tb", "\u{7f}"] {
            assert_eq!(
                message(&error(bad)),
                Err(field("module", Problem::Invalid)),
                "{bad:?}"
            );
        }
        // The text may have several lines (a stack); it is the log that escapes it.
        let stack =
            json!({"v": 1, "type": "error", "text": "TypeError: x\n    at a.js:1\u{1b}[0m"});
        assert!(decodes(&stack));
    }

    /// The `open` of an article, with the visit that the intake gives.
    fn open_of(visit: u64, id: &str) -> Command {
        Command::Open {
            visit,
            address: format!("{ARTICLE_PREFIX}{id}"),
            language: None,
            dir: Dir::Ltr,
            place: None,
        }
    }

    #[test]
    fn the_intake_drops_what_is_from_another_visit() {
        let message = |visit: u64| {
            format!(r#"{{"v":1,"type":"fonts-missing","visit":{visit},"families":["a"]}}"#)
        };
        let mut intake = Intake::new();
        assert_eq!(intake.visit(), 0);
        // Before the first `open`, nothing that carries a visit is current.
        assert_eq!(intake.receive(message(1).as_bytes()), None);
        assert_eq!(intake.stale(), 1);
        intake.open(|visit| open_of(visit, "1")).unwrap();
        assert!(intake.receive(message(1).as_bytes()).is_some());
        intake.open(|visit| open_of(visit, "1")).unwrap();
        assert_eq!(intake.visit(), 2, "the same article, a new visit");
        assert_eq!(intake.receive(message(1).as_bytes()), None);
        assert_eq!(intake.receive(message(3).as_bytes()), None);
        assert!(intake.receive(message(2).as_bytes()).is_some());
        // A `ready` and an `error` with no visit belong to no visit.
        assert_eq!(
            intake.receive(br#"{"v":1,"type":"ready"}"#),
            Some(Message::Ready)
        );
        assert!(intake
            .receive(br#"{"v":1,"type":"error","text":"x"}"#)
            .is_some());
        let other = br#"{"v":1,"type":"error","visit":9,"text":"x"}"#;
        assert_eq!(intake.receive(other), None);
        assert_eq!(
            (intake.accepted(), intake.stale(), intake.dropped()),
            (4, 4, 0)
        );
        // What is stale is not a failure of the decoder.
        assert_eq!(intake.last_drop(), None);
        // A page of another version is dropped, and the intake knows why.
        assert_eq!(intake.receive(br#"{"v":2,"type":"ready"}"#), None);
        assert_eq!(intake.last_drop(), Some(ProtocolError::Version));
    }

    #[test]
    fn the_visits_count_by_one_and_start_again_after_the_largest() {
        let mut intake = Intake::new();
        let mut seen = Vec::new();
        for _ in 0..5 {
            let text = intake
                .open(|visit| {
                    seen.push(visit);
                    open_of(visit, "7")
                })
                .unwrap();
            // What is written is the `open` of that visit.
            let Ok(Command::Open { visit, .. }) = Command::decode(text.as_bytes()) else {
                panic!("not an open: {text}");
            };
            assert_eq!(Some(&visit), seen.last());
        }
        assert_eq!(seen, [1, 2, 3, 4, 5]);
        intake.visit = MAX_VISIT - 1;
        intake.open(|visit| open_of(visit, "7")).unwrap();
        assert_eq!(intake.visit(), MAX_VISIT);
        intake.open(|visit| open_of(visit, "7")).unwrap();
        assert_eq!(intake.visit(), 1);
    }

    #[test]
    fn an_open_that_cannot_be_written_leaves_the_visit_where_it_was() {
        let from_the_page = |visit: u64| {
            format!(r#"{{"v":1,"type":"fonts-missing","visit":{visit},"families":["a"]}}"#)
        };
        let mut intake = Intake::new();
        intake.open(|visit| open_of(visit, "1")).unwrap();
        // An address that the protocol refuses.
        let refused = intake.open(|visit| open_of(visit, "not a number"));
        assert_eq!(refused, Err(field("address", Problem::Invalid)));
        assert_eq!(intake.visit(), 1);
        assert!(
            intake.receive(from_the_page(1).as_bytes()).is_some(),
            "the article on the screen still speaks"
        );
        // A command that is not an `open`, or that carries another visit.
        let wrong = intake.open(|_| Command::FindClear);
        assert_eq!(wrong, Err(field("visit", Problem::Invalid)));
        let other = intake.open(|visit| open_of(visit + 1, "1"));
        assert_eq!(other, Err(field("visit", Problem::Invalid)));
        assert_eq!(intake.visit(), 1);
        assert!(intake.receive(from_the_page(1).as_bytes()).is_some());
        // The next one that can be written takes the number the refused one would have had.
        intake.open(|visit| open_of(visit, "2")).unwrap();
        assert_eq!(intake.visit(), 2);
        assert_eq!(intake.receive(from_the_page(1).as_bytes()), None);
    }

    #[test]
    fn a_key_says_each_modifier_it_holds() {
        let held = |name: &str| {
            let text =
                fs::read_to_string(golden_dir().join(format!("message-key-{name}.json"))).unwrap();
            match Message::decode(text.as_bytes()).unwrap() {
                Message::Key {
                    ctrl,
                    alt,
                    shift,
                    meta,
                    repeat,
                    ..
                } => [ctrl, alt, shift, meta, repeat],
                other => panic!("not a key: {other:?}"),
            }
        };
        assert_eq!(held("repeat"), [false, false, false, false, true]);
        assert_eq!(held("alt"), [false, true, false, false, false]);
        assert_eq!(held("meta"), [false, false, false, true, false]);
        // A flag that is false is left out when the message is written.
        let key = Message::Key {
            visit: 1,
            key: "a".to_owned(),
            ctrl: false,
            alt: true,
            shift: false,
            meta: true,
            repeat: true,
        };
        let written: Value = serde_json::from_str(&key.encode().unwrap()).unwrap();
        for name in ["alt", "meta", "repeat"] {
            assert_eq!(written[name], true, "{name}");
        }
        for name in ["ctrl", "shift"] {
            assert!(written.get(name).is_none(), "{name}");
        }
    }

    // --- The size and the depth of a message --------------------------------------------

    #[test]
    fn a_message_is_refused_one_byte_past_the_size() {
        let base = br#"{"v":1,"type":"ready","pad":""}"#;
        let pad = |len: usize| {
            let mut text = br#"{"v":1,"type":"ready","pad":""#.to_vec();
            text.extend(std::iter::repeat_n(b'x', len));
            text.extend_from_slice(b"\"}");
            text
        };
        let at = pad(MAX_MESSAGE_BYTES - base.len());
        assert_eq!(at.len(), MAX_MESSAGE_BYTES);
        assert_eq!(Message::decode(&at), Ok(Message::Ready));
        let past = pad(MAX_MESSAGE_BYTES - base.len() + 1);
        assert_eq!(Message::decode(&past), Err(ProtocolError::TooBig));
    }

    #[test]
    fn a_message_is_refused_one_level_past_the_depth() {
        let nested = |levels: usize| {
            format!(
                r#"{{"v":1,"type":"ready","extra":{}0{}}}"#,
                "[".repeat(levels),
                "]".repeat(levels)
            )
            .into_bytes()
        };
        // The object is level 1, so `levels` brackets more make MAX_DEPTH at most.
        assert_eq!(Message::decode(&nested(MAX_DEPTH - 1)), Ok(Message::Ready));
        assert_eq!(
            Message::decode(&nested(MAX_DEPTH)),
            Err(ProtocolError::TooDeep)
        );
        // Brackets in a string are not brackets.
        let text = format!(r#"{{"v":1,"type":"ready","x":"{}"}}"#, "[".repeat(100));
        assert_eq!(Message::decode(text.as_bytes()), Ok(Message::Ready));
        let escaped = r#"{"v":1,"type":"ready","x":"\"[[[[[[[[[["}"#;
        assert_eq!(Message::decode(escaped.as_bytes()), Ok(Message::Ready));
        // An escape ends with the next character: what comes after the string
        // is counted again (a mark that stayed on would hide the brackets).
        let after = format!(
            r#"{{"v":1,"type":"ready","x":"a\nb","y":{}0{}}}"#,
            "[".repeat(MAX_DEPTH),
            "]".repeat(MAX_DEPTH)
        );
        assert_eq!(
            Message::decode(after.as_bytes()),
            Err(ProtocolError::TooDeep)
        );
        // A deep text that is no JSON is told apart from a deep one.
        let deep = "[".repeat(10_000);
        assert_eq!(
            Message::decode(deep.as_bytes()),
            Err(ProtocolError::TooDeep)
        );
    }

    // --- What is not JSON, and what is not a message -----------------------------------------

    #[test]
    fn what_is_not_utf8_is_refused() {
        let mut text = br#"{"v":1,"type":"ready","x":""#.to_vec();
        text.extend_from_slice(&[0xff, 0xfe]);
        text.extend_from_slice(b"\"}");
        assert_eq!(Message::decode(&text), Err(ProtocolError::NotUtf8));
        // A character cut in two, as a text cut at a byte limit would leave it.
        let cut = &"é".as_bytes()[..1];
        assert_eq!(Message::decode(cut), Err(ProtocolError::NotUtf8));
        // Overlong and surrogate forms are not UTF-8 either.
        assert_eq!(
            Message::decode(&[b'{', 0xc0, 0x80, b'}']),
            Err(ProtocolError::NotUtf8)
        );
        assert_eq!(
            Message::decode(&[b'{', 0xed, 0xa0, 0x80, b'}']),
            Err(ProtocolError::NotUtf8)
        );
    }

    #[test]
    fn what_is_not_a_json_object_is_malformed() {
        for text in [
            "",
            "   ",
            "null",
            "true",
            "7",
            "\"ready\"",
            "[]",
            r#"[{"v":1,"type":"ready"}]"#,
            "{",
            r#"{"v":1,"type":"ready""#,
            r#"{"v":1,"type":"ready"} {"v":1}"#,
            r#"{"v":1,"type":"ready",}"#,
            "\u{feff}{\"v\":1,\"type\":\"ready\"}",
        ] {
            assert_eq!(
                Message::decode(text.as_bytes()),
                Err(ProtocolError::Malformed),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_lone_surrogate_is_refused() {
        let text = r#"{"v":1,"type":"error","text":"\ud800"}"#;
        assert_eq!(
            Message::decode(text.as_bytes()),
            Err(ProtocolError::Malformed)
        );
        // A pair is a character.
        let pair = r#"{"v":1,"type":"error","text":"\ud83d\ude00"}"#;
        assert!(Message::decode(pair.as_bytes()).is_ok());
    }

    #[test]
    fn the_version_is_checked_before_the_type() {
        for text in [
            r#"{"type":"ready"}"#,
            r#"{"v":"1","type":"ready"}"#,
            r#"{"v":null,"type":"ready"}"#,
            r#"{"v":true,"type":"ready"}"#,
            // A whole number has no point.
            r#"{"v":1.5,"type":"ready"}"#,
            r#"{"v":1.0,"type":"ready"}"#,
        ] {
            assert_eq!(
                Message::decode(text.as_bytes()),
                Err(ProtocolError::Malformed),
                "{text}"
            );
        }
        for text in [
            r#"{"v":0,"type":"ready"}"#,
            r#"{"v":2,"type":"ready"}"#,
            r#"{"v":-1,"type":"ready"}"#,
            r#"{"v":2,"type":"never-heard-of"}"#,
        ] {
            assert_eq!(
                Message::decode(text.as_bytes()),
                Err(ProtocolError::Version),
                "{text}"
            );
        }
    }

    #[test]
    fn an_unknown_type_is_told_apart_from_a_missing_one() {
        for text in [
            r#"{"v":1,"type":"teleport"}"#,
            r#"{"v":1,"type":"READY"}"#,
            r#"{"v":1,"type":""}"#,
        ] {
            assert_eq!(
                Message::decode(text.as_bytes()),
                Err(ProtocolError::UnknownType),
                "{text}"
            );
        }
        for text in [
            r#"{"v":1}"#,
            r#"{"v":1,"type":7}"#,
            r#"{"v":1,"type":null}"#,
            r#"{"v":1,"type":["ready"]}"#,
        ] {
            assert_eq!(
                Message::decode(text.as_bytes()),
                Err(ProtocolError::Malformed),
                "{text}"
            );
        }
    }

    #[test]
    fn a_field_that_is_missing_or_of_the_wrong_type_is_malformed() {
        for value in [
            json!({"v": 1, "type": "relocate", "seen": 0.5, "end_in_view": false}),
            json!({"v": 1, "type": "relocate", "place": "0.1", "seen": 0.5, "end_in_view": false}),
            json!({"v": 1, "type": "relocate", "place": 0.1, "seen": 0.5}),
            json!({"v": 1, "type": "relocate", "place": 0.1, "seen": 0.5, "end_in_view": "no"}),
            json!({"v": 1, "type": "relocate", "place": 0.1, "seen": 0.5, "end_in_view": 0}),
            json!({"v": 1, "type": "relocate", "place": 0.1, "seen": 0.5, "end_in_view": false, "page": 3}),
            json!({"v": 1, "type": "relocate", "place": 0.1, "seen": 0.5, "end_in_view": false, "page": {"page": 1}}),
            json!({"v": 1, "type": "relocate", "place": 0.1, "seen": 0.5, "end_in_view": false, "page": {"page": -1, "pages": 3}}),
            json!({"v": 1, "type": "relocate", "place": 0.1, "seen": 0.5, "end_in_view": false, "page": {"page": 1.5, "pages": 3}}),
            json!({"v": 1, "type": "selection", "text": "a", "rects": [], "collapsed": null}),
            json!({"v": 1, "type": "selection", "text": 7, "rects": [], "collapsed": false}),
            json!({"v": 1, "type": "selection", "text": "a", "rects": {}, "collapsed": false}),
            json!({"v": 1, "type": "selection", "text": "a", "rects": [{"x": 1}], "collapsed": false}),
            json!({"v": 1, "type": "key"}),
            json!({"v": 1, "type": "key", "key": "a", "ctrl": "yes"}),
            json!({"v": 1, "type": "link"}),
            json!({"v": 1, "type": "link", "target": "https://example.org"}),
            json!({"v": 1, "type": "link", "target": {"kind": "teleport", "href": "#a"}}),
            json!({"v": 1, "type": "link", "target": {"kind": "external"}}),
            json!({"v": 1, "type": "link", "target": {"kind": "footnote", "href": "#a"}}),
            json!({"v": 1, "type": "find-result", "id": 1, "total": -1}),
            json!({"v": 1, "type": "find-result", "total": 1}),
            json!({"v": 1, "type": "fonts-missing", "families": "Charis"}),
            json!({"v": 1, "type": "fonts-missing", "families": [1]}),
            json!({"v": 1, "type": "error"}),
            json!({"v": 1, "type": "context-menu", "x": 1, "y": 2}),
            json!({"v": 1, "type": "context-menu", "x": "1", "y": 2, "on_selection": false}),
        ] {
            assert_eq!(message(&value), Err(ProtocolError::Malformed), "{value}");
        }
        for value in [
            json!({"v": 1, "type": "open", "address": "lectern://reader/article/1"}),
            json!({"v": 1, "type": "open", "dir": "ltr"}),
            json!({"v": 1, "type": "open", "address": "lectern://reader/article/1", "dir": "up"}),
            json!({"v": 1, "type": "goto"}),
            json!({"v": 1, "type": "goto", "to": "sideways"}),
            json!({"v": 1, "type": "goto", "to": {"place": "0.5"}}),
            json!({"v": 1, "type": "goto", "to": {"other": 0.5}}),
            json!({"v": 1, "type": "find", "id": 1, "query": "a"}),
            json!({"v": 1, "type": "find", "id": 1, "query": "a", "step": "last"}),
            json!({"v": 1, "type": "caret"}),
            json!({"v": 1, "type": "caret", "on": "yes"}),
        ] {
            assert_eq!(command(&value), Err(ProtocolError::Malformed), "{value}");
        }
    }

    #[test]
    fn a_field_that_is_not_known_is_ignored() {
        let relocate = message(&json!({
            "v": 1, "type": "relocate", "place": 0.1, "seen": 0.5, "end_in_view": false,
            "page": {"page": 1, "pages": 3, "extra": [1, 2]}, "from_the_future": {"a": 1},
        }));
        assert_eq!(
            relocate,
            Ok(Message::Relocate {
                visit: 1,
                moved: false,
                columns: 1,
                place: 0.1,
                seen: 0.5,
                page: Some(PageOf { page: 1, pages: 3 }),
                end_in_view: false,
            })
        );
        let link = json!({"v": 1, "type": "link", "extra": 1, "target": {"kind": "external", "href": "https://a.b", "extra": 2}, "rect": {"x": 1, "y": 1, "width": 1, "height": 1, "z": 1}});
        assert!(message(&link).is_ok());
        let ready = json!({"v": 1, "type": "ready", "from_the_future": true});
        assert_eq!(message(&ready), Ok(Message::Ready));
        let clear = json!({"v": 1, "type": "find-clear", "from_the_future": true});
        assert_eq!(command(&clear), Ok(Command::FindClear));
        let goto = json!({"v": 1, "type": "goto", "to": "next", "animated": true});
        assert_eq!(command(&goto), Ok(Command::Goto { to: Goto::Next }));
        let span = footnote(&json!([{"text": "a", "color": "red", "bold": true}]));
        assert!(message(&span).is_ok());
    }

    #[test]
    fn a_missing_optional_field_is_its_default() {
        let key = message(&json!({"v": 1, "type": "key", "key": "a"})).unwrap();
        assert_eq!(
            key,
            Message::Key {
                visit: 1,
                key: "a".into(),
                ctrl: false,
                alt: false,
                shift: false,
                meta: false,
                repeat: false
            }
        );
        let span = footnote(&json!([{"text": "a"}]));
        let Ok(Message::Link {
            visit: 1,
            target: LinkTarget::Footnote { note, .. },
            rect: None,
            ..
        }) = message(&span)
        else {
            panic!("not a footnote");
        };
        assert_eq!(
            note,
            vec![Span {
                text: "a".into(),
                bold: false,
                italic: false,
                code: false,
                href: None
            }]
        );
    }

    #[test]
    fn a_duplicate_key_takes_the_last_value_and_still_obeys_the_rules() {
        let text = r#"{"v":1,"type":"find-result","visit":1,"id":1,"total":5,"total":9999999}"#;
        assert_eq!(
            Message::decode(text.as_bytes()),
            Err(field("total", Problem::OutOfRange))
        );
    }

    // --- The numbers -----------------------------------------------------------------------

    #[test]
    fn a_number_that_is_not_finite_is_refused() {
        // JSON cannot write one; what is out of the range of a double is no number either.
        for text in [
            r#"{"v":1,"type":"context-menu","x":1e999,"y":0,"on_selection":false}"#,
            r#"{"v":1,"type":"context-menu","x":-1e999,"y":0,"on_selection":false}"#,
            r#"{"v":1,"type":"context-menu","x":NaN,"y":0,"on_selection":false}"#,
            r#"{"v":1,"type":"context-menu","x":Infinity,"y":0,"on_selection":false}"#,
            r#"{"v":1,"type":"context-menu","x":-Infinity,"y":0,"on_selection":false}"#,
            r#"{"v":1,"type":"relocate","place":1e999,"seen":1,"end_in_view":false}"#,
        ] {
            assert_eq!(
                Message::decode(text.as_bytes()),
                Err(ProtocolError::Malformed),
                "{text}"
            );
        }
        // And a value that was built in Rust is refused before it is written.
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let not_finite = |name| Err(field(name, Problem::NotFinite));
            let relocate = |place, seen| Message::Relocate {
                visit: 1,
                moved: false,
                columns: 1,
                place,
                seen,
                page: None,
                end_in_view: false,
            };
            assert_eq!(relocate(bad, 1.0).encode(), not_finite("place"));
            assert_eq!(relocate(0.0, bad).encode(), not_finite("seen"));
            let menu = |x, y| Message::ContextMenu {
                visit: 1,
                x,
                y,
                on_selection: false,
                link: None,
                word: None,
            };
            assert_eq!(menu(bad, 0.0).encode(), not_finite("x"));
            assert_eq!(menu(0.0, bad).encode(), not_finite("y"));
            let (x, y, width, height) = (0.0, 0.0, 1.0, 1.0);
            for rect in [
                Rect {
                    x: bad,
                    y,
                    width,
                    height,
                },
                Rect {
                    x,
                    y: bad,
                    width,
                    height,
                },
                Rect {
                    x,
                    y,
                    width: bad,
                    height,
                },
                Rect {
                    x,
                    y,
                    width,
                    height: bad,
                },
            ] {
                let selection = Message::Selection {
                    visit: 1,
                    text: "a".into(),
                    rects: vec![rect],
                    collapsed: false,
                    truncated: false,
                };
                assert_eq!(selection.encode(), not_finite("rects"));
                let link = Message::Link {
                    visit: 1,
                    target: LinkTarget::Internal { href: "#a".into() },
                    rect: Some(rect),
                };
                assert_eq!(link.encode(), not_finite("rect"));
            }
            let open = |place| Command::Open {
                visit: 1,
                address: format!("{ARTICLE_PREFIX}1"),
                language: None,
                dir: Dir::Ltr,
                place: Some(place),
            };
            assert_eq!(open(bad).encode(), not_finite("place"));
            let goto = Command::Goto {
                to: Goto::Place(bad),
            };
            assert_eq!(goto.encode(), not_finite("to"));
        }
    }

    #[test]
    fn a_place_is_a_fraction_and_what_was_seen_is_not_behind_it() {
        let relocate = |place: f64, seen: f64| json!({"v": 1, "type": "relocate", "place": place, "seen": seen, "end_in_view": false});
        assert!(decodes(&relocate(0.0, 0.0)));
        assert!(decodes(&relocate(1.0, 1.0)));
        assert!(decodes(&relocate(0.25, 0.25)));
        assert_eq!(
            message(&relocate(-0.000_001, 0.5)),
            Err(field("place", Problem::OutOfRange))
        );
        assert_eq!(
            message(&relocate(1.000_001, 2.0)),
            Err(field("place", Problem::OutOfRange))
        );
        assert_eq!(
            message(&relocate(0.0, 1.000_001)),
            Err(field("seen", Problem::OutOfRange))
        );
        assert_eq!(
            message(&relocate(0.5, 0.499_999)),
            Err(field("seen", Problem::OutOfRange))
        );
        let Ok(relocate @ Message::Relocate { .. }) = message(&relocate(0.25, 0.5)) else {
            panic!("not a relocate");
        };
        let place = relocate.reading_place().unwrap();
        assert!((place.place() - 0.25).abs() < f64::EPSILON);
        assert!((place.seen() - 0.5).abs() < f64::EPSILON);
        assert_eq!(Message::Ready.reading_place(), None);
    }

    #[test]
    fn the_page_of_the_paged_layouts_is_inside_the_article() {
        let relocate = |page: u32, pages: u32| json!({"v": 1, "type": "relocate", "place": 0.1, "seen": 0.2, "end_in_view": false, "page": {"page": page, "pages": pages}});
        assert!(decodes(&relocate(1, 1)));
        assert!(decodes(&relocate(7, 7)));
        assert!(decodes(&relocate(1, MAX_PAGES)));
        assert!(decodes(&relocate(MAX_PAGES, MAX_PAGES)));
        assert_eq!(
            message(&relocate(1, MAX_PAGES + 1)),
            Err(field("pages", Problem::OutOfRange))
        );
        assert_eq!(
            message(&relocate(1, 0)),
            Err(field("pages", Problem::OutOfRange))
        );
        assert_eq!(
            message(&relocate(0, 5)),
            Err(field("page", Problem::OutOfRange))
        );
        assert_eq!(
            message(&relocate(6, 5)),
            Err(field("page", Problem::OutOfRange))
        );
    }

    #[test]
    fn a_point_and_a_rectangle_stay_inside_the_coordinates() {
        let menu = |x: f64, y: f64| json!({"v": 1, "type": "context-menu", "x": x, "y": y, "on_selection": false});
        assert!(decodes(&menu(MAX_COORDINATE, -MAX_COORDINATE)));
        assert!(decodes(&menu(-MAX_COORDINATE, MAX_COORDINATE)));
        assert_eq!(
            message(&menu(MAX_COORDINATE + 0.5, 0.0)),
            Err(field("x", Problem::OutOfRange))
        );
        assert_eq!(
            message(&menu(-MAX_COORDINATE - 0.5, 0.0)),
            Err(field("x", Problem::OutOfRange))
        );
        assert_eq!(
            message(&menu(0.0, MAX_COORDINATE + 0.5)),
            Err(field("y", Problem::OutOfRange))
        );
        assert_eq!(
            message(&menu(0.0, -MAX_COORDINATE - 0.5)),
            Err(field("y", Problem::OutOfRange))
        );
        let with_rect = |x: f64, y: f64, width: f64, height: f64| {
            let rect = json!({"x": x, "y": y, "width": width, "height": height});
            json!({"v": 1, "type": "selection", "text": "a", "rects": [rect], "collapsed": false})
        };
        let top = MAX_COORDINATE;
        assert!(decodes(&with_rect(top, -top, top, 0.0)));
        assert!(decodes(&with_rect(-top, top, 0.0, top)));
        for rect in [
            with_rect(top + 0.5, 0.0, 1.0, 1.0),
            with_rect(0.0, -top - 0.5, 1.0, 1.0),
            with_rect(0.0, 0.0, -0.5, 1.0),
            with_rect(0.0, 0.0, 1.0, -0.5),
            with_rect(0.0, 0.0, top + 0.5, 1.0),
            with_rect(0.0, 0.0, 1.0, top + 0.5),
        ] {
            assert_eq!(
                message(&rect),
                Err(field("rects", Problem::OutOfRange)),
                "{rect}"
            );
        }
        // The rectangle of a link is checked as well.
        let link = json!({"v": 1, "type": "link", "target": {"kind": "internal", "href": "#a"}, "rect": {"x": 0, "y": 0, "width": -1, "height": 1}});
        assert_eq!(message(&link), Err(field("rect", Problem::OutOfRange)));
    }

    #[test]
    fn a_count_that_stopped_says_so() {
        let result = |total: u32| Message::FindResult {
            visit: 1,
            id: 1,
            index: None,
            total,
        };
        assert_eq!(result(0).match_count(), Some(MatchCount::Exact(0)));
        assert_eq!(
            result(MAX_MATCHES - 1).match_count(),
            Some(MatchCount::Exact(MAX_MATCHES - 1))
        );
        assert_eq!(
            result(MAX_MATCHES).match_count(),
            Some(MatchCount::AtLeast(10_000))
        );
        assert_eq!(MAX_MATCHES, 10_000);
        assert_eq!(Message::Ready.match_count(), None);
    }

    #[test]
    fn a_find_result_has_an_index_inside_its_total() {
        let result = |index: Option<u32>, total: u32| {
            let mut value = json!({"v": 1, "type": "find-result", "id": 3, "total": total});
            if let Some(index) = index {
                value["index"] = json!(index);
            }
            value
        };
        assert!(decodes(&result(None, 0)));
        assert!(decodes(&result(Some(0), 1)));
        assert!(decodes(&result(Some(9), 10)));
        assert!(decodes(&result(Some(MAX_MATCHES - 1), MAX_MATCHES)));
        assert!(decodes(&result(None, MAX_MATCHES)));
        assert_eq!(
            message(&result(Some(10), 10)),
            Err(field("index", Problem::OutOfRange))
        );
        assert_eq!(
            message(&result(Some(0), 0)),
            Err(field("index", Problem::OutOfRange))
        );
        assert_eq!(
            message(&result(None, MAX_MATCHES + 1)),
            Err(field("total", Problem::OutOfRange))
        );
    }

    // --- The texts and the lists of a message ---------------------------------------------------

    #[test]
    fn a_selection_has_a_limit_of_characters_not_of_bytes() {
        // Two bytes each, so a count of bytes would stop at half.
        at_the_limit(
            MAX_SELECTION_CHARS,
            |n| selection(&"é".repeat(n)),
            field("text", Problem::TooLong),
        );
        assert!(decodes(&selection("")));
    }

    #[test]
    fn a_selection_has_a_limit_of_rectangles() {
        at_the_limit(
            MAX_RECTS,
            |n| {
                let rects = vec![rect(); n];
                json!({"v": 1, "type": "selection", "text": "a", "rects": rects, "collapsed": false})
            },
            field("rects", Problem::TooMany),
        );
    }

    #[test]
    fn a_collapsed_selection_holds_nothing() {
        let collapsed = |text: &str, rects: &Value| json!({"v": 1, "type": "selection", "text": text, "rects": rects, "collapsed": true});
        assert!(decodes(&collapsed("", &json!([]))));
        assert_eq!(
            message(&collapsed("a", &json!([]))),
            Err(field("collapsed", Problem::Invalid))
        );
        assert_eq!(
            message(&collapsed("", &json!([rect()]))),
            Err(field("collapsed", Problem::Invalid))
        );
    }

    #[test]
    fn a_text_with_a_nul_is_refused_everywhere() {
        let nul = "a\0b";
        for (value, name) in [
            (selection(nul), "text"),
            (
                json!({"v": 1, "type": "context-menu", "x": 1, "y": 1, "on_selection": false, "word": nul}),
                "word",
            ),
            (json!({"v": 1, "type": "error", "text": nul}), "text"),
            (
                json!({"v": 1, "type": "error", "module": nul, "text": "a"}),
                "module",
            ),
            (
                json!({"v": 1, "type": "fonts-missing", "families": [nul]}),
                "families",
            ),
            (footnote(&json!([{"text": nul}])), "note"),
        ] {
            assert_eq!(
                message(&value),
                Err(field(name, Problem::Invalid)),
                "{value}"
            );
        }
        let find = json!({"v": 1, "type": "find", "id": 1, "query": nul, "step": "first"});
        assert_eq!(command(&find), Err(field("query", Problem::Invalid)));
        // A new line and a tab are text.
        assert!(decodes(&selection("a\nb\tc\r\n")));
    }

    #[test]
    fn the_word_under_the_pointer_has_a_limit() {
        let menu = |word: &str| json!({"v": 1, "type": "context-menu", "x": 1, "y": 1, "on_selection": false, "word": word});
        at_the_limit(
            MAX_WORD_CHARS,
            |n| menu(&"ç".repeat(n)),
            field("word", Problem::TooLong),
        );
        assert_eq!(message(&menu("")), Err(field("word", Problem::Invalid)));
    }

    #[test]
    fn the_address_of_a_link_has_a_limit_and_no_control_character() {
        let external = |href: &str| json!({"v": 1, "type": "link", "target": {"kind": "external", "href": href}});
        let internal = |href: &str| json!({"v": 1, "type": "link", "target": {"kind": "internal", "href": href}});
        let menu = |href: &str| json!({"v": 1, "type": "context-menu", "x": 1, "y": 1, "on_selection": false, "link": href});
        let long = |n: usize| format!("https://example.org/{}", "a".repeat(n - 20));
        let makers: [(&Maker, &str); 3] =
            [(&external, "href"), (&internal, "href"), (&menu, "link")];
        for (make, name) in makers {
            at_the_limit(
                MAX_HREF_CHARS,
                |n| make(&long(n)),
                field(name, Problem::TooLong),
            );
            assert_eq!(message(&make("")), Err(field(name, Problem::Invalid)));
            for bad in [
                "https://a.b/\n",
                "https://a.b/\u{0}",
                "\u{7f}",
                "\u{85}x",
                "a\tb",
            ] {
                assert_eq!(
                    message(&make(bad)),
                    Err(field(name, Problem::Invalid)),
                    "{bad:?}"
                );
            }
        }
    }

    #[test]
    fn a_key_has_a_limit_and_is_not_empty() {
        let key = |text: &str| json!({"v": 1, "type": "key", "key": text});
        at_the_limit(
            MAX_KEY_CHARS,
            |n| key(&"k".repeat(n)),
            field("key", Problem::TooLong),
        );
        assert!(decodes(&key(" ")));
        assert!(decodes(&key("ArrowLeft")));
        assert_eq!(message(&key("")), Err(field("key", Problem::Invalid)));
        assert_eq!(message(&key("\n")), Err(field("key", Problem::Invalid)));
    }

    #[test]
    fn a_note_has_a_limit_of_spans_and_of_characters() {
        at_the_limit(
            MAX_NOTE_SPANS,
            |n| footnote(&json!(vec![json!({"text": "a"}); n])),
            field("note", Problem::TooMany),
        );
        at_the_limit(
            MAX_SPAN_CHARS,
            |n| footnote(&json!([{ "text": "ã".repeat(n) }])),
            field("note", Problem::TooLong),
        );
        // Each span is under its limit; together they pass the note's.
        let spans = |total: usize| {
            let mut left = total;
            let mut note = Vec::new();
            while left > 0 {
                let here = left.min(MAX_SPAN_CHARS);
                note.push(json!({"text": "ã".repeat(here)}));
                left -= here;
            }
            footnote(&json!(note))
        };
        assert!(decodes(&spans(MAX_NOTE_CHARS)));
        assert_eq!(
            message(&spans(MAX_NOTE_CHARS + 1)),
            Err(field("note", Problem::TooLong))
        );
        assert_eq!(
            message(&footnote(&json!([]))),
            Err(field("note", Problem::Invalid))
        );
        // The address of a span is an address.
        let linked = footnote(&json!([{"text": "a", "href": "https://a.b/\n"}]));
        assert_eq!(message(&linked), Err(field("note", Problem::Invalid)));
        let long = format!("https://a.b/{}", "a".repeat(MAX_HREF_CHARS));
        let linked = footnote(&json!([{"text": "a", "href": long}]));
        assert_eq!(message(&linked), Err(field("note", Problem::TooLong)));
        // A note's own address is checked too.
        let own = json!({"v": 1, "type": "link", "target": {"kind": "footnote", "href": "", "note": [{"text": "a"}]}});
        assert_eq!(message(&own), Err(field("href", Problem::Invalid)));
    }

    #[test]
    fn the_missing_fonts_have_a_limit_of_families_and_of_characters() {
        let missing =
            |families: &Value| json!({"v": 1, "type": "fonts-missing", "families": families});
        at_the_limit(
            MAX_FAMILIES,
            |n| missing(&json!(vec!["Charis"; n])),
            field("families", Problem::TooMany),
        );
        at_the_limit(
            MAX_FAMILY_CHARS,
            |n| missing(&json!(["f".repeat(n)])),
            field("families", Problem::TooLong),
        );
        assert_eq!(
            message(&missing(&json!([]))),
            Err(field("families", Problem::Invalid))
        );
        assert_eq!(
            message(&missing(&json!([""]))),
            Err(field("families", Problem::Invalid))
        );
    }

    #[test]
    fn an_error_has_a_limit_in_its_text_and_in_its_module() {
        at_the_limit(
            MAX_ERROR_CHARS,
            |n| json!({"v": 1, "type": "error", "text": "e".repeat(n)}),
            field("text", Problem::TooLong),
        );
        at_the_limit(
            MAX_MODULE_CHARS,
            |n| json!({"v": 1, "type": "error", "module": "m".repeat(n), "text": "a"}),
            field("module", Problem::TooLong),
        );
        assert_eq!(
            message(&json!({"v": 1, "type": "error", "text": ""})),
            Err(field("text", Problem::Invalid))
        );
        assert_eq!(
            message(&json!({"v": 1, "type": "error", "module": "", "text": "a"})),
            Err(field("module", Problem::Invalid))
        );
    }

    // --- The commands ----------------------------------------------------------------------------

    #[test]
    fn an_article_is_opened_by_the_address_of_its_route() {
        let address = |id: &str| format!("{ARTICLE_PREFIX}{id}");
        at_the_limit(
            MAX_ID_DIGITS,
            |n| open(&address(&"7".repeat(n))),
            field("address", Problem::TooLong),
        );
        for bad in [
            "",
            "lectern://reader/article/",
            "lectern://reader/article/12a",
            "lectern://reader/article/-1",
            "lectern://reader/article/1/2",
            "lectern://reader/article/1?x",
            "lectern://reader/article/ 1",
            "lectern://reader/article/\u{661}\u{662}",
            "lectern://reader/index.html",
            "lectern://image/aHR0cA",
            "lectern://article/1",
            "https://example.org/",
            "LECTERN://reader/article/1",
            "lectern://reader/article//1",
        ] {
            assert_eq!(
                command(&open(bad)),
                Err(field("address", Problem::Invalid)),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_language_of_an_article_is_a_tag() {
        let language = |tag: &str| with(open("lectern://reader/article/1"), "language", json!(tag));
        at_the_limit(
            MAX_LANGUAGE_CHARS,
            |n| language(&"a".repeat(n)),
            field("language", Problem::TooLong),
        );
        for good in ["pt", "pt-BR", "zh-Hant-TW", "ar"] {
            assert!(decodes(&language(good)), "{good}");
        }
        for bad in ["", "pt_BR", "pt BR", "pt\n", "pt;rm", "é", "<b>"] {
            assert_eq!(
                command(&language(bad)),
                Err(field("language", Problem::Invalid)),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_place_of_an_open_and_of_a_goto_is_a_fraction() {
        let open_at = |place: f64| with(open("lectern://reader/article/1"), "place", json!(place));
        assert!(decodes(&open_at(0.0)));
        assert!(decodes(&open_at(1.0)));
        assert_eq!(
            command(&open_at(-0.000_001)),
            Err(field("place", Problem::OutOfRange))
        );
        assert_eq!(
            command(&open_at(1.000_001)),
            Err(field("place", Problem::OutOfRange))
        );
        let goto = |place: f64| json!({"v": 1, "type": "goto", "to": {"place": place}});
        assert!(decodes(&goto(0.0)));
        assert!(decodes(&goto(1.0)));
        assert_eq!(command(&goto(-0.5)), Err(field("to", Problem::OutOfRange)));
        assert_eq!(command(&goto(1.5)), Err(field("to", Problem::OutOfRange)));
    }

    fn style(attrs: &Value) -> Value {
        json!({"v": 1, "type": "style", "css": "", "attrs": attrs})
    }

    fn attrs() -> Value {
        json!({"layout": "two", "background": "sepia", "theme": "light", "indent": false, "margin": 24, "column_width": 65})
    }

    #[test]
    fn the_style_sheet_has_a_limit() {
        at_the_limit(
            MAX_CSS_CHARS,
            |n| json!({"v": 1, "type": "style", "css": "\u{fc}".repeat(n), "attrs": attrs()}),
            field("css", Problem::TooLong),
        );
        assert_eq!(
            command(&json!({"v": 1, "type": "style", "css": "a\0", "attrs": attrs()})),
            Err(field("css", Problem::Invalid))
        );
        // The longest sheet, every character one that JSON escapes, still fits.
        let sheet = Command::Style {
            css: "\u{1}".repeat(MAX_CSS_CHARS),
            attrs: serde_json::from_value(attrs()).unwrap(),
        };
        assert!(sheet.encode().unwrap().len() <= MAX_MESSAGE_BYTES);
    }

    #[test]
    fn the_attributes_of_the_page_are_the_ones_of_the_style_module() {
        let with_attr = |key: &str, new: Value| style(&with(attrs(), key, new));
        for (layout, background, theme) in [
            ("scrolled", "system", "dark"),
            ("paged", "light", "light"),
            ("two", "sepia", "light"),
            ("scrolled", "dark", "dark"),
            ("paged", "black", "dark"),
        ] {
            let value = style(
                &json!({"layout": layout, "background": background, "theme": theme, "indent": true, "margin": 12, "column_width": 45}),
            );
            assert!(decodes(&value), "{value}");
        }
        for (key, bad) in [
            ("layout", json!("three")),
            ("layout", json!("TwoColumns")),
            ("background", json!("blue")),
            ("theme", json!("system")),
            ("indent", json!("yes")),
            ("margin", json!(-1)),
            ("margin", json!(70_000)),
            ("column_width", json!("65")),
        ] {
            assert_eq!(
                command(&with_attr(key, bad.clone())),
                Err(ProtocolError::Malformed),
                "{key} {bad}"
            );
        }
        assert_eq!(
            command(&style(&json!({"layout": "two"}))),
            Err(ProtocolError::Malformed)
        );
        assert_eq!(
            command(&json!({"v": 1, "type": "style", "attrs": attrs()})),
            Err(ProtocolError::Malformed)
        );
    }

    #[test]
    fn the_margin_and_the_column_are_inside_their_range() {
        let with_attr = |key: &str, new: u16| style(&with(attrs(), key, json!(new)));
        assert!(decodes(&with_attr("margin", 0)));
        assert!(decodes(&with_attr("margin", MAX_MARGIN)));
        assert_eq!(
            command(&with_attr("margin", MAX_MARGIN + 1)),
            Err(field("margin", Problem::OutOfRange))
        );
        assert!(decodes(&with_attr("column_width", 1)));
        assert!(decodes(&with_attr("column_width", MAX_COLUMN_WIDTH)));
        assert_eq!(
            command(&with_attr("column_width", 0)),
            Err(field("column_width", Problem::OutOfRange))
        );
        assert_eq!(
            command(&with_attr("column_width", MAX_COLUMN_WIDTH + 1)),
            Err(field("column_width", Problem::OutOfRange))
        );
    }

    #[test]
    fn the_styles_of_the_style_module_are_a_command() {
        let styles = Styles {
            css: ":root{}".into(),
            attrs: serde_json::from_value(attrs()).unwrap(),
        };
        let written = Command::from(styles.clone()).encode().unwrap();
        let value: Value = serde_json::from_str(&written).unwrap();
        assert_eq!(value["css"], ":root{}");
        assert_eq!(value["attrs"], attrs());
        assert_eq!(
            Command::decode(written.as_bytes()),
            Ok(Command::Style {
                css: styles.css,
                attrs: styles.attrs
            })
        );
    }

    #[test]
    fn what_is_searched_for_has_a_limit_and_is_not_empty() {
        let find =
            |query: &str| json!({"v": 1, "type": "find", "id": 1, "query": query, "step": "first"});
        at_the_limit(
            MAX_QUERY_CHARS,
            |n| find(&"q".repeat(n)),
            field("query", Problem::TooLong),
        );
        assert_eq!(command(&find("")), Err(field("query", Problem::Invalid)));
    }

    #[test]
    fn a_command_is_written_with_its_version_and_within_the_size() {
        let text = Command::Caret { on: true }.encode().unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value, json!({"v": 1, "type": "caret", "on": true}));
        // A selection at its limit, every character written as an escaped pair,
        // still fits in a message, and is one line.
        let selection = Message::Selection {
            visit: 1,
            text: "\u{1F600}".repeat(MAX_SELECTION_CHARS),
            rects: Vec::new(),
            collapsed: false,
            truncated: false,
        };
        let written = selection.encode().unwrap();
        assert!(written.len() <= MAX_MESSAGE_BYTES);
        assert!(!written.contains('\n') && !written.contains('\r'));
        // A text with line breaks is written as one line too.
        let two_lines = Message::Error {
            visit: None,
            module: None,
            text: "a\nb\r\nc".into(),
        };
        assert!(!two_lines.encode().unwrap().contains('\n'));
    }

    #[test]
    fn a_message_that_is_over_the_size_is_not_written() {
        // Under every limit of its fields, over the size of a message: the
        // rectangles and a note, which a page could send together.
        let span = Span {
            text: "\u{1}".repeat(MAX_SPAN_CHARS),
            bold: false,
            italic: false,
            code: false,
            href: None,
        };
        let note = Message::Link {
            visit: 1,
            target: LinkTarget::Footnote {
                href: "#n".into(),
                note: vec![span; MAX_NOTE_CHARS / MAX_SPAN_CHARS],
            },
            rect: None,
        };
        // 16,000 characters written as six bytes each are 96,000 bytes: it fits.
        assert!(note.encode().is_ok());
        let selection = Message::Selection {
            visit: 1,
            text: "\u{1}".repeat(MAX_SELECTION_CHARS * 4),
            rects: Vec::new(),
            collapsed: false,
            truncated: false,
        };
        assert_eq!(
            selection.encode(),
            Err(field("text", Problem::TooLong)),
            "the characters are counted before the bytes"
        );
    }

    #[test]
    fn the_encoder_refuses_what_the_decoder_refuses() {
        let long = Message::Error {
            visit: None,
            module: None,
            text: "e".repeat(MAX_ERROR_CHARS + 1),
        };
        assert_eq!(long.encode(), Err(field("text", Problem::TooLong)));
        let find = Command::Find {
            id: 1,
            query: String::new(),
            step: FindStep::First,
        };
        assert_eq!(find.encode(), Err(field("query", Problem::Invalid)));
        let page = Message::Relocate {
            visit: 1,
            moved: false,
            columns: 1,
            place: 0.1,
            seen: 0.2,
            page: Some(PageOf { page: 3, pages: 2 }),
            end_in_view: false,
        };
        assert_eq!(page.encode(), Err(field("page", Problem::OutOfRange)));
    }

    // --- Nothing panics ------------------------------------------------------------------------------

    #[test]
    fn nothing_the_page_sends_panics_the_decoder() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut taken = 0_u32;
        for (_, text) in goldens() {
            let whole = text.as_bytes();
            // Every prefix, and every suffix.
            for cut in 0..=whole.len() {
                let _ = Message::decode(&whole[..cut]);
                let _ = Command::decode(&whole[cut..]);
            }
            // Some bytes changed, some dropped, some repeated.
            for _ in 0..200 {
                let mut changed = whole.to_vec();
                let at = usize::try_from(next()).unwrap() % changed.len();
                match next() % 3 {
                    0 => changed[at] = u8::try_from(next() % 256).unwrap(),
                    1 => {
                        changed.remove(at);
                    }
                    _ => changed.insert(at, changed[at]),
                }
                taken += u32::from(Message::decode(&changed).is_ok());
                let _ = Command::decode(&changed);
            }
        }
        // The mutations are not all refused: the test did reach the fields.
        assert!(taken > 0);
        // Pure noise.
        for len in [0, 1, 2, 7, 64, 4096] {
            let noise: Vec<u8> = (0..len)
                .map(|_| u8::try_from(next() % 256).unwrap())
                .collect();
            assert!(Message::decode(&noise).is_err());
            assert!(Command::decode(&noise).is_err());
        }
    }

    // --- What the app does with what it is given -----------------------------------------------------------

    #[test]
    fn the_intake_counts_what_it_drops_and_passes_what_it_takes() {
        let mut intake = Intake::new();
        assert_eq!(
            (intake.accepted(), intake.dropped(), intake.last_drop()),
            (0, 0, None)
        );
        let ready = br#"{"v":1,"type":"ready"}"#;
        assert_eq!(intake.receive(ready), Some(Message::Ready));
        assert_eq!(intake.receive(b"not json"), None);
        assert_eq!(intake.last_drop(), Some(ProtocolError::Malformed));
        assert_eq!(intake.receive(br#"{"v":1,"type":"teleport"}"#), None);
        assert_eq!(intake.last_drop(), Some(ProtocolError::UnknownType));
        assert_eq!(intake.receive(&[0xff]), None);
        assert_eq!(intake.last_drop(), Some(ProtocolError::NotUtf8));
        assert_eq!(intake.receive(ready), Some(Message::Ready));
        // A good message after the bad ones does not clear what was learned.
        assert_eq!((intake.accepted(), intake.dropped()), (2, 3));
        assert_eq!(intake.last_drop(), Some(ProtocolError::NotUtf8));
    }

    #[test]
    fn an_error_says_the_rule_and_never_the_text_of_the_page() {
        let secret = "https://example.org/the-private-thing-the-reader-was-reading";
        let long = format!("{secret}{}", "a".repeat(MAX_HREF_CHARS));
        let value = json!({"v": 1, "type": "link", "target": {"kind": "external", "href": long}});
        let error = message(&value).unwrap_err();
        let said = format!("{error} {error:?}");
        assert!(!said.contains("private"), "{said}");
        assert!(said.contains("href"));
    }
}
