// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a command is given, checked when it is built, so that a command
//! never has to refuse text that a screen could have refused at the keyboard.
//!
//! A screen builds each of these from what the user typed or chose; `None` or
//! an error says that the button stays insensitive. Nothing here has a
//! sentence: the screen words what is wrong.
//!
//! None of them shows its value in `Debug`: an address may carry a token, and
//! a name or a file is the user's.

use std::ffi::OsStr;
use std::fmt;
use std::path::Path;

use jiff::Timestamp;
use url::Url;

use super::FacadeError;
use crate::content::ContentError;
use crate::instapaper::bookmarks::UPLOAD_LIMIT;
use crate::instapaper::ApiError;
use crate::library::items::Place;
use crate::library::types::{FolderId, Item};

// --- An address -------------------------------------------------------------

/// A web address, written the one way that the library compares: saving a URL
/// and looking for an article by its URL both take an `Address`, so the two
/// never disagree (`items::find_by_url` compares as text).
///
/// What [`Address::parse`] does to what was typed:
///
/// - the blanks around it go, and a missing scheme is `https://` when the text
///   begins like a host (`example.org/page`);
/// - a blank inside is refused: two links pasted at once, or a link and its
///   title, are not one address. The standard would take the line break out
///   and join them, and the page saved would be one that nobody wrote;
/// - only `http` and `https` are web addresses;
/// - the scheme and the host are in lower case, a default port and an empty
///   path are written as the URL standard says;
/// - the fragment, the user and the password go: they name a place in the
///   page and the visitor, not the page;
/// - the path and the query stay as they were. Two spellings of one page that
///   the standard does not make equal, as a path with or without a final `/`,
///   are two addresses.
///
/// The pull stores the address as Instapaper has it, so an article saved
/// elsewhere may not be found by an address that is the same page by another
/// spelling.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Address(String);

impl Address {
    /// The address that `typed` says. [`ContentError::NotWebAddress`] when it
    /// says none.
    pub fn parse(typed: &str) -> Result<Self, ContentError> {
        let text = typed.trim();
        if text.contains(char::is_whitespace) {
            return Err(ContentError::NotWebAddress);
        }
        let mut url = match Url::parse(text).ok().filter(is_web) {
            Some(url) => url,
            // `localhost:8080/page` has a scheme, "localhost", for the parser.
            None if !text.contains("://") && begins_like_a_host(text) => {
                Url::parse(&format!("https://{text}"))
                    .ok()
                    .filter(is_web)
                    .ok_or(ContentError::NotWebAddress)?
            }
            None => return Err(ContentError::NotWebAddress),
        };
        url.set_fragment(None);
        // Neither fails for a URL with a host, as every web address has.
        let _ = url.set_username("");
        let _ = url.set_password(None);
        Ok(Self(url.to_string()))
    }

    /// The address, as the library keeps it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An `http` or `https` URL that has a host.
fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https") && url.has_host()
}

/// Whether `text` is what someone writes for an address with no scheme:
/// a host with a dot, or `localhost`, then perhaps a port, a path, a query.
fn begins_like_a_host(text: &str) -> bool {
    let host = text.split(['/', '?', '#']).next().unwrap_or_default();
    let name = host.split(':').next().unwrap_or_default();
    !host.contains('@')
        && !name.is_empty()
        && (name.contains('.') || name.eq_ignore_ascii_case("localhost"))
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Address").finish_non_exhaustive()
    }
}

// --- A name -----------------------------------------------------------------

/// The name of a folder or a tag: without the blanks around it, never empty,
/// with no control character (a line break, a NUL).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Name(String);

impl Name {
    /// `None` when `typed` has no name in it.
    pub fn new(typed: &str) -> Option<Self> {
        let name = typed.trim();
        (!name.is_empty() && !name.contains(char::is_control)).then(|| Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Name").finish_non_exhaustive()
    }
}

// --- How far the reader has got ---------------------------------------------

/// How far the reader has got in an article, from 0.0 to 1.0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fraction(f64);

impl Fraction {
    /// `None` for what is not a number, or is outside 0.0 to 1.0.
    pub fn new(fraction: f64) -> Option<Self> {
        (0.0..=1.0).contains(&fraction).then_some(Self(fraction))
    }

    pub fn get(self) -> f64 {
        self.0
    }
}

// --- Where an article is ----------------------------------------------------

/// The one place an article is in (DEC-060): Inbox, the Archive or a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Destination {
    Inbox,
    Archive,
    Folder(FolderId),
}

impl Destination {
    /// The place of an article. Instapaper could still send one that is
    /// archived and in a folder: it is then in the folder, as the outbox says.
    pub fn of(place: Place) -> Self {
        match place {
            Place {
                folder_id: Some(folder),
                ..
            } => Self::Folder(folder),
            Place { archived: true, .. } => Self::Archive,
            Place { .. } => Self::Inbox,
        }
    }

    /// The same, for an item.
    pub fn of_item(item: &Item) -> Self {
        Self::of(Place::from(item))
    }

    /// The place, as the library writes it.
    pub fn place(self) -> Place {
        match self {
            Self::Inbox => Place {
                archived: false,
                folder_id: None,
            },
            Self::Archive => Place {
                archived: true,
                folder_id: None,
            },
            Self::Folder(folder) => Place {
                archived: false,
                folder_id: Some(folder),
            },
        }
    }
}

// --- Where a save goes ------------------------------------------------------

/// What the user chose when they saved an article.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SaveTo {
    /// Wherever To Read goes: to Instapaper too, when an account is connected
    /// and the switch is on; only in Lectern otherwise ("Save").
    Synced,
    /// Only in Lectern, whatever the switch says ("Save Only in Lectern").
    LecternOnly,
}

// --- A file to send ---------------------------------------------------------

/// A plain text or Markdown file, ready to be sent to Instapaper and read
/// here.
///
/// Its text is what the file says, as UTF-8; a file that is not valid UTF-8 is
/// read as Windows-1252, the encoding that most such files are in (Latin-1
/// with its extra letters and quotes), so that its accents are kept. The NUL
/// character is turned into U+FFFD before the text becomes Markdown: SQLite
/// and the parser of Markdown both take a NUL for the end of the text. What is
/// sent to Instapaper is that same text, so the two ends hold the same
/// article.
#[derive(Clone, PartialEq, Eq)]
pub struct Document {
    name: String,
    text: String,
}

impl Document {
    /// The document in `bytes`, called `name`.
    ///
    /// Fails with [`ApiError::UnsupportedUpload`] when `name` does not end in
    /// `.txt`, `.md` or `.markdown`, and with [`ApiError::UploadTooLarge`]
    /// when the file has more than 5 MB: the same answers that the client
    /// gives, but before anything is read.
    pub fn new(name: &str, bytes: &[u8]) -> Result<Self, FacadeError> {
        let name = name.trim();
        // As the client reads it: the extension of what follows the last
        // separator, so `my-folder/.md` and `notes.md/` have none.
        let file = name.rsplit(['/', '\\']).next().unwrap_or_default();
        let extension = Path::new(file)
            .extension()
            .and_then(OsStr::to_str)
            .map(str::to_ascii_lowercase);
        if !matches!(extension.as_deref(), Some("txt" | "md" | "markdown")) {
            return Err(ApiError::UnsupportedUpload.into());
        }
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if size > UPLOAD_LIMIT {
            return Err(ApiError::UploadTooLarge {
                limit: UPLOAD_LIMIT,
            }
            .into());
        }
        Ok(Self {
            name: name.to_owned(),
            text: decoded(bytes).replace('\0', "\u{FFFD}"),
        })
    }

    /// The name of the file.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The text of the file, as it is read and as it is sent.
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The text of a file: UTF-8 if it is, Windows-1252 if it is not (no byte is
/// refused by that one).
fn decoded(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1252
            .decode_without_bom_handling(bytes)
            .0
            .into_owned(),
    }
}

impl fmt::Debug for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document")
            .field("bytes", &self.text.len())
            .finish_non_exhaustive()
    }
}

// --- The time of the progress -----------------------------------------------

/// The time to record with a reading position: the clock, or one second after
/// the stored time if the clock is not later. A position that Instapaper
/// holds with a later time than the one recorded here would otherwise win
/// the next pull and bring the old page back.
///
/// The library keeps a position's time in whole seconds, so the times are
/// compared as whole seconds, and the answer is one: at 10.2, 10.7 and 10.9
/// seconds the stored times are 10, 11 and 12, not 10, 10 and 10.
pub fn later_than(stored: Option<Timestamp>, now: Timestamp) -> Timestamp {
    let mut second = now.as_second();
    if let Some(stored) = stored {
        second = second.max(stored.as_second().saturating_add(1));
    }
    // Only the end of time has no second after it: the stored time stays.
    Timestamp::from_second(second).unwrap_or_else(|_| stored.unwrap_or(now))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(typed: &str) -> Option<String> {
        Address::parse(typed).ok().map(|address| address.0)
    }

    #[test]
    fn the_same_page_written_two_ways_is_one_address() {
        let same = [
            "https://example.org/a",
            "  https://example.org/a\n",
            "HTTPS://Example.ORG/a",
            "https://example.org:443/a",
            "https://example.org/a#comments",
            "https://reader:secret@example.org/a",
            "example.org/a",
        ];
        for typed in same {
            assert_eq!(
                address(typed).as_deref(),
                Some("https://example.org/a"),
                "{typed:?}"
            );
        }
    }

    #[test]
    fn what_the_standard_keeps_apart_stays_apart() {
        let pages = [
            "https://example.org/a",
            "https://example.org/a/",
            "https://example.org/a?page=2",
            "http://example.org/a",
            "https://example.org:8443/a",
            "https://example.org/A",
        ];
        for (n, first) in pages.iter().enumerate() {
            for other in &pages[n + 1..] {
                assert_ne!(address(first), address(other), "{first} and {other}");
            }
        }
        assert_eq!(
            address("https://example.org/a?page=2&x=1#top").as_deref(),
            Some("https://example.org/a?page=2&x=1")
        );
    }

    #[test]
    fn an_empty_path_is_a_slash_and_an_address_written_again_is_the_same() {
        assert_eq!(
            address("https://Example.org").as_deref(),
            Some("https://example.org/")
        );
        for typed in [
            "example.org",
            "http://localhost:8080/a?b=c#d",
            "localhost:3000",
        ] {
            let once = address(typed).expect("an address");
            assert_eq!(address(&once), Some(once.clone()), "{typed:?}");
        }
        assert_eq!(
            address("localhost:3000").as_deref(),
            Some("https://localhost:3000/")
        );
    }

    #[test]
    fn what_is_not_a_web_address_is_refused() {
        let refused = [
            "",
            "   ",
            "hello",
            "two words.org",
            "https://example.org/a https://example.org/b",
            "https://example.org/a\nhttps://example.org/b",
            "https://example.org/a The title of the page",
            "ftp://example.org/file",
            "mailto:ana@example.org",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://",
            "@example.org",
            "ana@example.org/a",
            "data:text/html,hi",
        ];
        for typed in refused {
            assert_eq!(
                Address::parse(typed),
                Err(ContentError::NotWebAddress),
                "{typed:?}"
            );
        }
    }

    #[test]
    fn an_address_shows_nothing_in_debug() {
        let address = Address::parse("https://example.org/a?token=abc123").expect("an address");
        assert!(!format!("{address:?}").contains("abc123"));
        assert!(!format!("{address:?}").contains("example"));
    }

    #[test]
    fn a_name_is_trimmed_and_never_empty() {
        assert_eq!(
            Name::new("  Long Reads \n").as_ref().map(Name::as_str),
            Some("Long Reads")
        );
        assert_eq!(Name::new("Água").as_ref().map(Name::as_str), Some("Água"));
        for typed in ["", "   ", "\n\t", "a\nb", "a\0b", "\u{7}"] {
            assert_eq!(Name::new(typed), None, "{typed:?}");
        }
        let name = Name::new("private").expect("a name");
        assert!(!format!("{name:?}").contains("private"));
    }

    #[test]
    fn a_fraction_is_a_number_from_zero_to_one() {
        for good in [0.0, 0.5, 1.0] {
            assert_eq!(Fraction::new(good).map(Fraction::get), Some(good));
        }
        for bad in [-0.01, 1.01, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(Fraction::new(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_place_is_one_destination_and_back() {
        let folder = FolderId(4);
        for destination in [
            Destination::Inbox,
            Destination::Archive,
            Destination::Folder(folder),
        ] {
            assert_eq!(Destination::of(destination.place()), destination);
        }
        // What Instapaper may send: in the Archive and in a folder.
        let both = Place {
            archived: true,
            folder_id: Some(folder),
        };
        assert_eq!(Destination::of(both), Destination::Folder(folder));
    }

    #[test]
    fn a_document_has_the_extension_and_the_size_that_instapaper_takes() {
        for name in [
            "notes.md",
            "Notes.MD",
            "a.b.txt",
            " read.markdown ",
            "dir/notes.md",
        ] {
            assert!(Document::new(name, b"text").is_ok(), "{name:?}");
        }
        for name in [
            "notes",
            "notes.pdf",
            "notes.md.exe",
            ".md.",
            "md",
            ".md",
            "my-folder/.md",
            "notes.md/",
            "..",
        ] {
            assert_eq!(
                Document::new(name, b"text"),
                Err(FacadeError::Api(ApiError::UnsupportedUpload)),
                "{name:?}"
            );
        }
        let large = vec![b'a'; usize::try_from(UPLOAD_LIMIT).expect("a size") + 1];
        assert_eq!(
            Document::new("big.txt", &large),
            Err(FacadeError::Api(ApiError::UploadTooLarge {
                limit: UPLOAD_LIMIT
            }))
        );
        let limit = &large[..large.len() - 1];
        assert!(Document::new("big.txt", limit).is_ok());
    }

    #[test]
    fn a_nul_becomes_the_replacement_character() {
        let document = Document::new("notes.md", b"a\0b c").expect("a document");
        assert_eq!(document.text(), "a\u{FFFD}b c");
        assert_eq!(document.name(), "notes.md");
        assert!(!format!("{document:?}").contains("notes"));
    }

    #[test]
    fn a_text_that_is_not_utf8_is_read_as_windows_1252_and_one_that_is_stays() {
        let latin = Document::new("a.txt", b"cora\xe7\xe3o e a\xe7\xfacar \x80 \x93q\x94")
            .expect("a document");
        assert_eq!(
            latin.text(),
            "cora\u{e7}\u{e3}o e a\u{e7}\u{fa}car \u{20ac} \u{201c}q\u{201d}"
        );
        let utf8 =
            Document::new("a.txt", "cora\u{e7}\u{e3}o \u{20ac}".as_bytes()).expect("a document");
        assert_eq!(utf8.text(), "cora\u{e7}\u{e3}o \u{20ac}");
        // A byte that Windows-1252 has no letter for is still a character.
        let hole = Document::new("a.txt", b"a\x81b").expect("a document");
        assert_eq!(hole.text(), "a\u{81}b");
    }

    #[test]
    fn the_time_of_a_position_is_always_later_than_the_stored_one() {
        let at = |second| Timestamp::from_second(second).expect("a time");
        // The clock is ahead: it is the time.
        assert_eq!(later_than(Some(at(100)), at(200)), at(200));
        assert_eq!(later_than(None, at(200)), at(200));
        // The clock is behind or the same: one second after the stored one.
        assert_eq!(later_than(Some(at(300)), at(200)), at(301));
        assert_eq!(later_than(Some(at(200)), at(200)), at(201));
        // At the end of time there is no later one.
        assert_eq!(later_than(Some(Timestamp::MAX), at(0)), Timestamp::MAX);
    }

    #[test]
    fn three_positions_within_one_second_are_three_different_seconds() {
        let at = |millisecond| Timestamp::from_millisecond(millisecond).expect("a time");
        let mut stored = None;
        let mut seconds = Vec::new();
        for now in [10_200, 10_700, 10_900] {
            let time = later_than(stored, at(now));
            // What the library keeps: whole seconds.
            assert_eq!(time.subsec_nanosecond(), 0);
            seconds.push(time.as_second());
            stored = Some(time);
        }
        assert_eq!(seconds, [10, 11, 12]);
        // The stored time had a fraction: it is compared as the second it is in.
        assert_eq!(later_than(Some(at(10_900)), at(10_950)), at(11_000));
    }
}
