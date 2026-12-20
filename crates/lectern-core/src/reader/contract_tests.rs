// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The contract of the reader, used whole: every type and every signature of
//! TAR-088, so that a change of one breaks a test here and not a task in the
//! middle of its work; and the proof that a library of today opens with nothing
//! lost, and that no migration is needed.
//!
//! **One module for each owner**, each with its own `use` block and one test
//! that calls every function of its files and says that it is not built:
//! the task that writes a body replaces that test, in its own module, and touches
//! no line of another's. What is TAR-088's (the types, the errors, the route,
//! the old library) is in the first part.
//!
//! The settings have their own tests, in `settings.rs`.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::{Debug, Write as _};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::types::Value;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tokio::runtime::Handle;

use super::engine::{SearchAddress, SearchEngine};
use super::fonts::{
    FontEntry, FontFile, FontFormat, FontSource, FontStatus, Listed, RemovedFont, Stored,
};
use super::lookup::{
    Cached, Entry, Example, Group, Language, LookupState, Markup, Parsed, Pronunciation, Run,
    Sense, Source, Summary, SummaryKind, WikiUrl, WordClass,
};
use super::page::{Header, ImageSizes, Page, Tile, TileColor};
use super::progress::ReadingPlace;
use super::scheme::{Found, ImageId, Response, Route};
use super::settings::{Background, FontFamily, Layout};
use super::style::{PageAttrs, Styles, Theme};
use super::ReaderError;
use crate::facade::{AppCore, Event, FacadeError};
use crate::library::connection::Library;
use crate::library::schema;
use crate::library::types::{Item, ItemId, Origin, Residence, TextDirection};
use crate::library::{items, LibraryError};
use crate::sync::outbox::Action;

type TestResult = Result<(), Box<dyn Error>>;

// --- What the signatures take ------------------------------------------------

fn item() -> Item {
    Item {
        id: ItemId(1),
        origin: Origin::Url,
        residence: Residence::Local,
        remote_id: None,
        url: Some("https://example.org/an-article".to_owned()),
        domain: Some("example.org".to_owned()),
        title: Some("An article".to_owned()),
        author: Some("An Author".to_owned()),
        description: None,
        image_url: None,
        folder_id: None,
        archived: false,
        liked: false,
        progress: None,
        seen: None,
        saved_at: Timestamp::UNIX_EPOCH,
        published_at: None,
    }
}

fn place_of(place: f64, seen: f64) -> ReadingPlace {
    ReadingPlace::new(place, seen).expect("a place")
}

fn family(name: &str) -> FontFamily {
    FontFamily::new(name).expect("a family")
}

/// The answer of a function whose body is not written.
fn nothing<T>() -> Result<T, ReaderError> {
    Err(ReaderError::NotBuilt)
}

/// What the error of an answer that is not built is, and a failure if it is
/// anything else.
fn not_built<T: Debug>(answer: Result<T, FacadeError>) {
    assert_eq!(
        answer.expect_err("the body is not written"),
        FacadeError::Reader(ReaderError::NotBuilt)
    );
}

/// A core of the tests, on a library in memory, and a folder for what it caches.
async fn core() -> Result<(AppCore, tempfile::TempDir), Box<dyn Error>> {
    let folder = tempfile::tempdir()?;
    let library = Library::open_in_memory().await?;
    let testing =
        AppCore::for_testing(library, Handle::current(), folder.path().join("images")).await?;
    Ok((testing.core, folder))
}

// --- The owners: each proves its own functions, and only them -------------------

/// TAR-091: the scheme.
mod tar_091 {
    use std::path::Path;

    use super::{core, TestResult};
    use crate::facade::ReaderDoor;
    use crate::library::types::ItemId;
    use crate::reader::assets;
    use crate::reader::csp;
    use crate::reader::scheme::{self, Route};

    #[tokio::test]
    async fn the_scheme_answers_with_every_signature_in_use() -> TestResult {
        let route = Route::Article(ItemId(1));
        assert_eq!(scheme::answer(&route, None)?.status, 404);
        assert_eq!(
            assets::find(Path::new("/nonexistent/reader"), "index.html"),
            Ok(None)
        );
        assert_eq!(csp::headers(&route, "text/html; charset=utf-8")?.len(), 2);
        let (core, _folder) = core().await?;
        let answer = core.resolve("lectern://reader/index.html".to_owned()).await;
        assert_eq!(answer?.status, 404);
        Ok(())
    }
}

/// TAR-092: the page, the code and the formulas. The page is built: its tests
/// are with its code (`facade/reader/page.rs`), and what is left here is that
/// the door is the one that asks for an article of the library.
mod tar_092 {
    use super::{core, TestResult};
    use crate::facade::{FacadeError, ReaderDoor};
    use crate::library::types::ItemId;
    use crate::library::LibraryError;
    use crate::reader::page::Header;

    #[tokio::test]
    async fn the_page_of_an_article_that_is_not_in_the_library_is_not_found() -> TestResult {
        let (core, _folder) = core().await?;
        assert_eq!(
            core.open_article(ItemId(1), Header::default()).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        Ok(())
    }
}

// TAR-093: the sheet, the keys and the fonts are written; their tests are in
// `style.rs`, `store.rs` and `fonts.rs`.

/// TAR-095: the dictionary, the quote, the engine.
mod tar_095 {
    use super::{core, item, not_built, nothing, TestResult};
    use crate::facade::ReaderDoor;
    use crate::library::types::ItemId;
    use crate::reader::engine::SearchEngine;
    use crate::reader::lookup::{self, Client, Language, Source};
    use crate::reader::quote;

    #[tokio::test]
    async fn the_lookups_answer_not_built_until_their_owner_writes_them() -> TestResult {
        assert_eq!(
            lookup::parse_entry(Source::PtWiktionaryHtml, "casa", b""),
            nothing()
        );
        assert_eq!(lookup::parse_summary(Language::English, b"{}"), nothing());
        assert_eq!(quote::quote("A selection.", &item()), nothing());
        assert_eq!(SearchEngine::Google.address("a word"), nothing());
        // `Core::open` makes the client with `new`, which cannot fail, and a
        // test points it at a fake server once.
        let client = Client::new();
        assert_eq!(client.wait_left(), None);
        let server = url::Url::parse("http://127.0.0.1:1/")?;
        assert!(client.set_servers(&server));
        assert!(!client.set_servers(&server));
        assert_eq!(client.wait_left(), None);
        let (core, _folder) = core().await?;
        not_built(core.look_up("casa".to_owned(), Some("pt".to_owned())).await);
        not_built(core.look_up_summary("Casa".to_owned(), None).await);
        not_built(core.copy_quote(ItemId(1), "A selection.".to_owned()).await);
        not_built(core.web_search_address("a word".to_owned()).await);
        Ok(())
    }
}

// --- TAR-088: the files, the types, the errors ----------------------------------------

#[test]
fn the_files_of_the_reader_name_who_writes_them() -> TestResult {
    // The `//!` of each file says who writes it: the file that has no owner
    // would be a file that two tasks write.
    let owners = [
        ("protocol.rs", "TAR-089"),
        ("scheme.rs", "TAR-091"),
        ("assets.rs", "TAR-091"),
        ("csp.rs", "TAR-091"),
        ("page.rs", "TAR-092"),
        ("highlight.rs", "TAR-092"),
        ("math.rs", "TAR-092"),
        ("style.rs", "TAR-093"),
        ("store.rs", "TAR-093"),
        ("fonts.rs", "TAR-093"),
        ("progress.rs", "TAR-094"),
        ("lookup.rs", "TAR-095"),
        ("quote.rs", "TAR-095"),
        ("engine.rs", "TAR-095"),
    ];
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/reader");
    for (file, owner) in owners {
        let text = std::fs::read_to_string(folder.join(file))?;
        // One line, so that a name at the end of a line is not cut from its owner.
        let documentation = text
            .lines()
            .filter_map(|line| line.strip_prefix("//!"))
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            documentation.contains(&format!("ritten by {owner}")),
            "{file} does not say that {owner} writes it"
        );
    }
    Ok(())
}

#[test]
fn a_response_has_a_status_a_type_headers_and_a_body_and_its_debug_has_no_body() {
    let response = Response {
        status: 200,
        mime: "text/html; charset=utf-8".to_owned(),
        headers: vec![("X-Content-Type-Options".to_owned(), "nosniff".to_owned())],
        body: b"a secret article".to_vec(),
    };
    assert_eq!(response.clone(), response);
    let shown = format!("{response:?}");
    assert!(shown.contains("200"), "{shown}");
    assert!(!shown.contains("secret"), "{shown}");
    let found = Found {
        mime: "image/png".to_owned(),
        body: b"a secret image".to_vec(),
    };
    assert_eq!(found.clone(), found);
    assert!(!format!("{found:?}").contains("secret"));
}

#[test]
fn a_route_is_an_article_a_file_of_the_reader_an_image_or_a_font() {
    let image = ImageId::of("https://example.org/a.png").expect("an image");
    let routes = [
        Route::Article(ItemId(7)),
        Route::Asset("shell.html".to_owned()),
        Route::Image(image),
        Route::Font(FontFile::new("Literata-VF.ttf").expect("a font")),
    ];
    for (at, route) in routes.iter().enumerate() {
        assert_eq!(route.clone(), *route);
        for (other_at, other) in routes.iter().enumerate() {
            assert_eq!(route == other, at == other_at, "{route:?} and {other:?}");
        }
    }
}

#[test]
fn a_page_has_its_document_its_language_its_direction_and_a_header_of_words() {
    let page = Page {
        html: "<!doctype html>".to_owned(),
        language: Some("ar".to_owned()),
        direction: TextDirection::RightToLeft,
    };
    assert_eq!(page.clone(), page);
    let header = Header {
        source: Some("example.org".to_owned()),
        tile: Some(Tile {
            letter: "E".to_owned(),
            color: TileColor::new(3).expect("a colour"),
        }),
        author: Some("An Author".to_owned()),
        date: Some("5 Jan 2026".to_owned()),
        reading_time: Some("5 min".to_owned()),
        tags: vec!["Rust".to_owned()],
    };
    assert_eq!(header.clone(), header);
    assert_ne!(header, Header::default());
    // An id in the map is in the cache, with a size or without it; one out of
    // the map is not in the cache.
    let with_size = ImageId::of("https://example.org/a.png").expect("an image");
    let without = ImageId::of("https://example.org/b.avif").expect("an image");
    let sizes: ImageSizes = [
        (with_size.clone(), Some((640, 480))),
        (without.clone(), None),
    ]
    .into();
    assert_eq!(sizes.get(&with_size), Some(&Some((640, 480))));
    assert_eq!(sizes.get(&without), Some(&None));
    let absent = ImageId::of("https://example.org/c.png").expect("an image");
    assert_eq!(sizes.get(&absent), None);
}

#[test]
fn the_sheet_comes_with_what_the_page_puts_on_its_root() {
    let attrs = PageAttrs {
        layout: Layout::TwoColumns,
        background: Background::Sepia,
        theme: Theme::Light,
        indent: true,
        margin: 24,
        column_width: 65,
    };
    let styles = Styles {
        css: ":root {}".to_owned(),
        attrs,
    };
    assert_eq!(styles.clone(), styles);
    assert_ne!(Theme::Light, Theme::Dark);
    // The type goes to the page as JSON, and comes back equal.
    let json = serde_json::to_string(&attrs).expect("json");
    assert_eq!(
        serde_json::from_str::<PageAttrs>(&json).expect("attrs"),
        attrs
    );
}

#[test]
fn a_font_is_a_family_of_the_computer_or_a_file_with_a_status() {
    let file = FontFile::new("noto-serif.ttf").expect("a file");
    let imported = FontEntry {
        family: family("Noto Serif"),
        source: FontSource::File {
            file: file.clone(),
            path: PathBuf::from("/data/lectern/fonts/noto-serif.ttf"),
            status: FontStatus::Present,
            variable: true,
        },
    };
    assert_eq!(imported.clone(), imported);
    let installed = FontEntry {
        family: family("Fira Sans"),
        source: FontSource::Installed,
    };
    assert_ne!(installed, imported);
    assert_ne!(FontStatus::Present, FontStatus::Missing);
    assert_eq!(file.format(), FontFormat::Ttf);
    // The debug of a font that was imported has no path of the user's.
    assert!(!format!("{imported:?}").contains("/data/lectern"));
    let removed = RemovedFont {
        entry: imported,
        position: 2,
        text_font: true,
        heading_font: true,
        code_font: false,
    };
    assert_eq!(removed.clone(), removed);
}

#[test]
fn a_font_of_the_list_is_a_family_and_for_a_file_the_name_of_its_copy() {
    let digits = "0123456789abcdef".repeat(4);
    let file = FontFile::new(&format!("{digits}.woff2")).expect("the longest name");
    let imported = Listed {
        family: family("iA Writer Duospace"),
        file: Some(file),
        variable: true,
    };
    let installed = Listed {
        family: family("Fira Sans"),
        file: None,
        variable: false,
    };
    let json = serde_json::to_string(&[&installed, &imported]).expect("json");
    assert_eq!(
        json,
        format!(
            r#"[{{"family":"Fira Sans"}},{{"family":"iA Writer Duospace","file":"{digits}.woff2","variable":true}}]"#
        )
    );
    let read: Vec<Listed> = serde_json::from_str(&json).expect("a list");
    assert_eq!(read, [installed, imported]);
    // A file of a version before the field reads as a static one.
    let old: Listed =
        serde_json::from_str(&format!(r#"{{"family":"A","file":"{digits}.ttf"}}"#)).expect("old");
    assert!(!old.variable);
    // A name that is not of the alphabet does not read.
    for bad in ["../a.ttf", "a/b.ttf", "a.exe", ".ttf", "a b.ttf"] {
        let text = format!(r#"{{"family":"A","file":"{bad}"}}"#);
        assert!(serde_json::from_str::<Listed>(&text).is_err(), "{bad}");
    }
}

#[test]
fn the_list_is_read_item_by_item_and_what_this_version_cannot_read_is_kept_whole() {
    let text = r#"[
        {"family":"Fira Sans"},
        {"family":"From a newer version","file":"a.newformat"},
        {"family":"Has more","pinned":true},
        7,
        {"family":"Noto Serif"}
    ]"#;
    let stored: Vec<Stored> = serde_json::from_str(text).expect("a list");
    let known: Vec<&str> = stored
        .iter()
        .filter_map(Stored::known)
        .map(|listed| listed.family.as_str())
        .collect();
    assert_eq!(known, ["Fira Sans", "Noto Serif"]);
    assert_eq!(stored.len(), 5);
    // Written again, it is the same list, the unknown items in their place.
    let again = serde_json::to_string(&stored).expect("json");
    let before: serde_json::Value = serde_json::from_str(text).expect("json");
    let after: serde_json::Value = serde_json::from_str(&again).expect("json");
    assert_eq!(before, after);
}

#[test]
fn a_dictionary_entry_has_what_the_popover_shows_and_a_summary_has_its_extract() {
    let bold = |text: &str| Run {
        text: text.to_owned(),
        bold: true,
        italic: false,
    };
    let page_url = WikiUrl::new("https://pt.wiktionary.org/wiki/casa").expect("an address");
    let inflected = Entry {
        word: "casas".to_owned(),
        title: "casas".to_owned(),
        language: Language::Portuguese,
        source: Source::PtWiktionaryHtml,
        page_url: page_url.clone(),
        pronunciation: None,
        origin: None,
        classes: vec![],
        lemma: None,
    };
    let entry = Entry {
        word: "casa".to_owned(),
        title: "casa".to_owned(),
        language: Language::Portuguese,
        source: Source::PtWiktionaryHtml,
        page_url,
        pronunciation: Some(Pronunciation {
            ipa: "/ˈka.zɐ/".to_owned(),
            region: Some("Brasil".to_owned()),
        }),
        origin: Some(Markup::plain("Do latim casa.")),
        classes: vec![WordClass {
            label: "Substantivo".to_owned(),
            groups: vec![Group {
                head: Some(Markup::plain("ca.sa")),
                senses: vec![Sense {
                    text: Markup::from_runs(vec![bold("construção")]),
                    examples: vec![Example {
                        text: Markup::from_runs(vec![bold("casa")]),
                        translation: None,
                    }],
                }],
            }],
        }],
        // One hop: the entry of the word it is a form of.
        lemma: Some(Box::new(inflected.clone())),
    };
    assert_eq!(entry.clone(), entry);
    // What the parser says of an inflected form: the word to ask for.
    let parsed = Parsed {
        entry: inflected,
        lemma: Some("casa".to_owned()),
    };
    assert_eq!(parsed.clone(), parsed);
    let cached = Cached {
        value: entry,
        fetched_at: Timestamp::UNIX_EPOCH,
        etag: Some("\"abc\"".to_owned()),
    };
    assert_eq!(cached.clone(), cached);
    let summary = Summary {
        title: "House".to_owned(),
        language: Language::English,
        kind: SummaryKind::Standard,
        description: Some("Building".to_owned()),
        extract: "A house is a building.".to_owned(),
        page_url: WikiUrl::new("https://en.wikipedia.org/wiki/House").expect("an address"),
    };
    assert_eq!(summary.clone(), summary);
    for kind in [
        SummaryKind::Standard,
        SummaryKind::Disambiguation,
        SummaryKind::Other("no-extract".to_owned()),
    ] {
        assert_eq!(kind.clone(), kind);
    }
    for source in [
        Source::EnWiktionaryDefinition,
        Source::PtWiktionaryHtml,
        Source::EnWiktionaryDefinitionPt,
    ] {
        assert_eq!(source, source);
    }
}

#[test]
fn a_lookup_is_found_not_found_or_offline_and_loading_is_the_screens() {
    let states: [LookupState<String>; 3] = [
        LookupState::Found("a word".to_owned()),
        LookupState::NotFound,
        LookupState::Offline,
    ];
    for (at, state) in states.iter().enumerate() {
        for (other_at, other) in states.iter().enumerate() {
            assert_eq!(state == other, at == other_at, "{state:?} and {other:?}");
        }
    }
}

#[test]
fn every_error_of_the_reader_has_a_reason_that_quotes_nothing_of_the_owner() {
    let errors = [
        ReaderError::NotBuilt,
        ReaderError::Address,
        ReaderError::Page,
        ReaderError::Formula,
        ReaderError::Font,
        ReaderError::FontDuplicate,
        ReaderError::FontTooLarge,
        ReaderError::Selection,
        ReaderError::Io(ErrorKind::NotFound),
        ReaderError::Lookup,
        ReaderError::Busy { retry_after: None },
        ReaderError::Busy {
            retry_after: Some(Duration::from_secs(30)),
        },
        ReaderError::Library(LibraryError::NotFound),
    ];
    let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
    for reason in &reasons {
        assert!(!reason.is_empty());
        assert!(!reason.contains("example.org"));
    }
    // Two causes do not share a reason, except the two forms of one.
    let mut distinct = reasons.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), reasons.len() - 1, "{reasons:?}");
}

/// A function of the facade that calls one of the reader's with `?`.
fn through() -> Result<(), FacadeError> {
    let page: Result<(), ReaderError> = Err(ReaderError::Page);
    Ok(page?)
}

#[test]
fn a_reader_error_arrives_in_the_facade_as_the_same_cause_and_not_as_two() {
    assert_eq!(
        FacadeError::from(ReaderError::Library(LibraryError::NotFound)),
        FacadeError::Library(LibraryError::NotFound)
    );
    assert_eq!(
        FacadeError::from(ReaderError::Io(ErrorKind::PermissionDenied)),
        FacadeError::Io(ErrorKind::PermissionDenied)
    );
    for error in [
        ReaderError::NotBuilt,
        ReaderError::Address,
        ReaderError::Page,
        ReaderError::Formula,
        ReaderError::Font,
        ReaderError::FontDuplicate,
        ReaderError::FontTooLarge,
        ReaderError::Selection,
        ReaderError::Lookup,
        ReaderError::Busy { retry_after: None },
    ] {
        assert_eq!(FacadeError::from(error.clone()), FacadeError::Reader(error));
    }
    // The `?` of a function of the core that answers a `ReaderError`.
    assert_eq!(through(), Err(FacadeError::Reader(ReaderError::Page)));
}

#[test]
fn a_custom_engine_goes_with_its_address_and_the_presets_need_none() {
    let address = SearchAddress::new("https://search.example/?q=%s").expect("an address");
    let custom = SearchEngine::Custom(address);
    assert_eq!(custom.clone(), custom);
    assert!(!SearchEngine::PRESETS.contains(&custom));
    assert!(SearchEngine::PRESETS.contains(&SearchEngine::default()));
}

// --- The place --------------------------------------------------------------------

#[test]
fn a_place_is_a_place_and_what_was_seen_never_behind_it() {
    for (place, seen) in [
        (0.0, 0.0),
        (0.0, 0.4),
        (0.3, 0.35),
        (0.35, 0.35),
        (1.0, 1.0),
    ] {
        let reading = ReadingPlace::new(place, seen).expect("a place");
        assert_eq!(reading.place(), place);
        assert_eq!(reading.seen(), seen);
    }
    for (place, seen) in [
        (0.4, 0.3),
        (-0.1, 0.5),
        (0.0, 1.1),
        (1.1, 1.1),
        (f64::NAN, 0.5),
        (0.5, f64::NAN),
        (f64::INFINITY, f64::INFINITY),
    ] {
        assert!(ReadingPlace::new(place, seen).is_none(), "{place} {seen}");
    }
}

#[test]
fn an_article_is_finished_when_what_was_seen_is_all_of_it_and_not_before() {
    assert!(place_of(1.0, 1.0).finished());
    // It is what was seen that says it, and not the place.
    assert!(place_of(0.3, 1.0).finished());
    // The place is the end only when the reader is finished: the cap of the
    // page is 0.99 until the five seconds are over.
    assert!(!place_of(0.5, 0.99).finished());
    assert!(!place_of(0.0, 0.0).finished());
    assert!(!place_of(0.99, 0.99).finished());
}

#[test]
fn the_events_of_the_reader_are_events_of_the_core() {
    let events = [
        Event::ReaderSettingsChanged,
        Event::ReadingPlaceSaved { item: ItemId(3) },
    ];
    for event in &events {
        assert_eq!(event.clone(), *event);
    }
    assert_ne!(events[0], events[1]);
    assert_ne!(events[1], Event::ReadingPlaceSaved { item: ItemId(4) });
    assert_ne!(events[0], Event::Settings);
}

// --- The library of the owner: no migration, and nothing lost ----------------------------

/// The text of the one migration that has shipped, as the library has it.
const INITIAL: &str = include_str!("../library/schema/0001_initial.sql");

/// What the library of the owner has been, filled the way the app fills it: an
/// article never opened, one begun, one finished, one in a folder and liked;
/// a tag; the text of two; what waits in the outbox; the settings and the state
/// of the sync. **Written with SQL, and not with the code of today**, so that it
/// stays what a library at the first schema is.
const OLD_ROWS: &str = r#"
    INSERT INTO folders (id, residence, remote_id, title, position)
    VALUES (1, 'local', NULL, 'Work', 0);
    INSERT INTO tags (id, remote_id, name) VALUES (1, 50, 'Rust');

    INSERT INTO items (id, origin, residence, remote_id, url, domain, title, author,
                       folder_id, archived, liked, progress, progress_at, seen, saved_at)
    VALUES
      (1, 'instapaper', 'instapaper', 101, 'https://example.org/never-opened', 'example.org',
       'Never opened', NULL, NULL, 0, 0, NULL, NULL, NULL, 1700000001),
      (2, 'instapaper', 'instapaper', 102, 'https://example.org/begun', 'example.org',
       'Begun, about rust', 'An Author', NULL, 0, 0, 0.4, 1700000100, 0.55, 1700000002),
      (3, 'url', 'local', NULL, 'https://example.org/finished', 'example.org',
       'Finished', NULL, NULL, 1, 0, 1.0, 1700000200, 1.0, 1700000003),
      (4, 'instapaper', 'instapaper', 104, 'https://example.org/in-a-folder', 'example.org',
       'In a folder', NULL, 1, 0, 1, 0.1, 1700000300, NULL, 1700000004);

    INSERT INTO item_tags (item_id, tag_id) VALUES (2, 1);

    INSERT INTO content (item_id, state, images, markdown, plain_text, words, paywalled,
                         direction, language, source, fetched_at)
    VALUES
      (2, 'ready', '["https://example.org/a.png"]', 'The **rust** text.', 'The rust text.',
       3, 0, 'ltr', 'en', 'instapaper', 1700000050),
      (3, 'ready', '[]', 'Done.', 'Done.', 1, 0, 'ltr', 'en', 'local', 1700000060);

    INSERT INTO outbox (id, item_id, remote_id, action, data, created_at, attempts, not_before, sent_at)
    VALUES
      (1, 2, 102, 'progress',
       '{"item":2,"progress":{"percentage":0.4,"timestamp":1700000100}}',
       1700000101, 0, NULL, NULL),
      (2, 4, 104, 'like', '{"item":4,"liked":true}', 1700000301, 2, 1700009999, NULL),
      (3, 2, 102, 'like', '{"item":2,"liked":false}', 1700000102, 1, NULL, 1700000103);

    INSERT INTO settings (key, value) VALUES
      ('instapaper.sync', 'true'),
      ('instapaper.username', '"a-fake-account"'),
      ('sync.interval', '"1h"'),
      ('something.from.the.future', '{"kept":[1,2,3]}');

    INSERT INTO sync_state (service, account_id, paused_until, since, pulled_at, known_at)
    VALUES ('instapaper', 7, NULL, 1700000000, 1700000400, 1700000400);
"#;

/// A library at the first schema, as a database file at that version has been
/// since the owner began to use it, and where it is.
fn old_library() -> Result<(tempfile::TempDir, PathBuf), Box<dyn Error>> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("library.sqlite");
    let connection = Connection::open(&path)?;
    connection.execute_batch(INITIAL)?;
    connection.pragma_update(None, "user_version", 1)?;
    connection.execute_batch(OLD_ROWS)?;
    connection.close().map_err(|(_, error)| error)?;
    Ok((folder, path))
}

/// The tables with data, by name, with the rows of the columns they had at the
/// first schema, in the order of their first columns: a column that a later
/// migration adds is not asked for, and what it takes away is missed.
type Tables = BTreeMap<String, Vec<Vec<Value>>>;

const OLD_TABLES: [(&str, &[&str]); 9] = [
    (
        "folders",
        &["id", "residence", "remote_id", "title", "position"],
    ),
    ("tags", &["id", "remote_id", "name"]),
    (
        "items",
        &[
            "id",
            "origin",
            "residence",
            "stays_local",
            "remote_id",
            "url",
            "domain",
            "title",
            "author",
            "description",
            "image_url",
            "folder_id",
            "archived",
            "liked",
            "progress",
            "progress_at",
            "seen",
            "saved_at",
            "published_at",
        ],
    ),
    ("item_tags", &["item_id", "tag_id"]),
    (
        "content",
        &[
            "item_id",
            "state",
            "images",
            "markdown",
            "plain_text",
            "words",
            "paywalled",
            "direction",
            "language",
            "source",
            "fetched_at",
        ],
    ),
    ("fetches", &["item_id", "kind", "attempts", "not_before"]),
    ("settings", &["key", "value"]),
    (
        "sync_state",
        &[
            "service",
            "account_id",
            "paused_until",
            "since",
            "pulled_at",
            "known_at",
            "missing",
            "missing_at",
        ],
    ),
    (
        "outbox",
        &[
            "id",
            "item_id",
            "remote_id",
            "action",
            "data",
            "attachment",
            "created_at",
            "attempts",
            "not_before",
            "sent_at",
        ],
    ),
];

fn tables(connection: &Connection) -> rusqlite::Result<Tables> {
    let mut all = Tables::new();
    for (table, columns) in OLD_TABLES {
        let query = format!("SELECT {} FROM {table} ORDER BY 1, 2", columns.join(", "));
        all.insert(
            table.to_owned(),
            crate::library::testing::rows(connection, &query)?,
        );
    }
    Ok(all)
}

/// The type, name and SQL of everything in the schema of a database.
fn schema_of(connection: &Connection) -> rusqlite::Result<Vec<(String, String, Option<String>)>> {
    let mut statement =
        connection.prepare("SELECT type, name, sql FROM sqlite_schema ORDER BY type, name")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    rows.collect()
}

fn pragma(connection: &Connection, name: &str) -> rusqlite::Result<i64> {
    connection.pragma_query_value(None, name, |row| row.get(0))
}

#[test]
fn the_first_migration_is_closed_and_is_the_one_that_shipped() -> TestResult {
    // The owner's library has this schema. Changing a byte of the file would
    // change what a new library is, and not what his is: a change goes in a
    // migration of its own, with a test on a library of this one.
    let mut digest = String::new();
    for byte in Sha256::digest(INITIAL.as_bytes()) {
        write!(digest, "{byte:02x}")?;
    }
    assert_eq!(
        digest,
        "2d5b60c1f67bd8663a65ea9cb328ea3b787cdd707817cf86f030ccbc05cd190f"
    );
    Ok(())
}

#[tokio::test]
async fn a_library_of_the_first_schema_opens_with_nothing_lost() -> TestResult {
    let (_folder, path) = old_library()?;
    let before = Connection::open(&path)?;
    let old_tables = tables(&before)?;
    let old_schema = schema_of(&before)?;
    let old_schema_version = pragma(&before, "schema_version")?;
    // What it has: the proof proves nothing on an empty library.
    for (table, rows) in &old_tables {
        assert!(!rows.is_empty(), "the old library has no row in {table}");
    }
    before.close().map_err(|(_, error)| error)?;

    let library = Library::open(&path).await?;

    // Every row of every table is as it was.
    let (after, schema, user_version, schema_version) = library
        .call(|connection| {
            Ok((
                tables(connection)?,
                schema_of(connection)?,
                pragma(connection, "user_version")?,
                pragma(connection, "schema_version")?,
            ))
        })
        .await?;
    assert_eq!(after, old_tables);
    // No migration was made, so the schema is the same, to the byte, and opening
    // it changed nothing of it: if this fails, a migration was added, and it
    // brings its own test on this library.
    assert_eq!(schema, old_schema);
    assert_eq!(user_version, 1);
    assert_eq!(schema_version, old_schema_version);
    drop(library);

    // And what the reader needs of it is there, through the code of today.
    let library = Library::open(&path).await?;
    let (never, begun, finished, in_folder) = library
        .call(|connection| {
            Ok((
                items::get(connection, ItemId(1))?,
                items::get(connection, ItemId(2))?,
                items::get(connection, ItemId(3))?,
                items::get(connection, ItemId(4))?,
            ))
        })
        .await?;
    assert_eq!((never.progress, never.seen), (None, None));
    assert_eq!(
        begun.progress.map(|progress| progress.percentage),
        Some(0.4)
    );
    assert_eq!(
        begun
            .progress
            .map(|progress| progress.timestamp.as_second()),
        Some(1_700_000_100)
    );
    assert_eq!(begun.seen, Some(0.55));
    assert_eq!(finished.seen, Some(1.0));
    // What was seen is never behind the place: the trigger of the schema took
    // it to 0.1 when the row was inserted with none.
    assert_eq!(in_folder.seen, Some(0.1));
    for (place, seen, finished) in [(&begun, 0.55, false), (&finished, 1.0, true)] {
        let progress = place.progress.map_or(0.0, |progress| progress.percentage);
        let reading = ReadingPlace::new(progress, seen).expect("a place the library holds");
        assert_eq!(reading.finished(), finished);
    }

    // The search finds what it found, the settings read as the owner left them,
    // and what waits in the outbox is still an action that the sync understands.
    let (found, sync, interval, stored, actions) = library
        .call(|connection| {
            use crate::library::settings::{INSTAPAPER_SYNC, SYNC_INTERVAL};
            let found = crate::library::testing::search(connection, "rust")?;
            let mut statement =
                connection.prepare("SELECT action, data FROM outbox ORDER BY id")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let actions = rows
                .map(|row| {
                    let (action, data) = row?;
                    Action::decode(&action, &data)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let stored: String = connection.query_row(
                "SELECT value FROM settings WHERE key = 'something.from.the.future'",
                [],
                |row| row.get(0),
            )?;
            Ok((
                found,
                INSTAPAPER_SYNC.read(connection)?,
                SYNC_INTERVAL.read(connection)?,
                stored,
                actions,
            ))
        })
        .await?;
    assert_eq!(found, vec![ItemId(2)]);
    assert!(sync);
    assert_eq!(interval, crate::library::settings::SyncInterval::Hour);
    assert_eq!(stored, r#"{"kept":[1,2,3]}"#);
    assert_eq!(actions.len(), 3);
    assert!(matches!(
        actions[0],
        Action::Progress {
            item: ItemId(2),
            ..
        }
    ));
    Ok(())
}

#[tokio::test]
async fn the_screens_read_the_place_of_the_old_library_as_they_did() -> TestResult {
    let (folder, path) = old_library()?;
    let library = Library::open(&path).await?;
    let testing =
        AppCore::for_testing(library, Handle::current(), folder.path().join("images")).await?;
    let core = testing.core;
    let finished = core.item(ItemId(3)).await?;
    assert_eq!(finished.reading(), crate::facade::row::Reading::Finished);
    let begun = core.item(ItemId(2)).await?;
    assert!(matches!(
        begun.reading(),
        crate::facade::row::Reading::Started { progress, .. } if (progress - 0.55).abs() < 1e-9
    ));
    Ok(())
}

#[tokio::test]
async fn the_app_of_today_tells_its_schema_from_one_before_and_one_after() -> TestResult {
    // The number of today is the number of migrations: one.
    let latest =
        i64::from(schema::migrations().pending_migrations(&Connection::open_in_memory()?)?);
    assert_eq!(
        latest, 1,
        "a migration was added: write its test on an old library"
    );

    // A library at that number has nothing to migrate: it is the app's own.
    let (_folder, path) = old_library()?;
    let connection = Connection::open(&path)?;
    assert_eq!(schema::migrations().pending_migrations(&connection)?, 0);
    let before = tables(&connection)?;
    connection.close().map_err(|(_, error)| error)?;

    // One at the next number is a library of a newer Lectern: refused, and left
    // as it was, with the owner's rows in it.
    let connection = Connection::open(&path)?;
    connection.pragma_update(None, "user_version", latest + 1)?;
    connection.close().map_err(|(_, error)| error)?;
    assert_eq!(
        Library::open(&path).await.err(),
        Some(LibraryError::Migration)
    );
    let connection = Connection::open(&path)?;
    assert_eq!(pragma(&connection, "user_version")?, latest + 1);
    assert_eq!(tables(&connection)?, before);
    connection.pragma_update(None, "user_version", latest)?;
    connection.close().map_err(|(_, error)| error)?;

    // Put back at its own number, it opens again.
    assert!(Library::open(&path).await.is_ok());

    // And one from before the first migration, an empty file, is brought to it.
    let folder = tempfile::tempdir()?;
    let empty = folder.path().join("empty.sqlite");
    let library = Library::open(&empty).await?;
    let version = library
        .call(|connection| Ok(pragma(connection, "user_version")?))
        .await?;
    assert_eq!(version, latest);
    Ok(())
}

#[test]
fn the_place_the_seen_and_the_finished_fit_the_columns_that_are_there() -> TestResult {
    // What TAR-094 will write, with what is written and tested today: the place
    // in `progress`, what was seen in `seen`, finished as a seen of 1 with a
    // place of 1, and no column of its own (`plans/TAR-084.md`, question 7).
    use crate::library::types::Progress;

    let connection = crate::library::testing::empty_library()?;
    connection.execute(
        "INSERT INTO items (id, origin, residence, saved_at) VALUES (1, 'url', 'local', 1)",
        [],
    )?;
    let at = |second: i64| Timestamp::from_second(second).expect("a time");
    let read = |connection: &Connection| -> Result<Option<ReadingPlace>, Box<dyn Error>> {
        let item = items::get(connection, ItemId(1))?;
        Ok(match (item.progress, item.seen) {
            (None, None) => None,
            (progress, seen) => {
                let place = progress.map_or(0.0, |progress| progress.percentage);
                Some(ReadingPlace::new(place, seen.unwrap_or(place)).ok_or("not a place")?)
            }
        })
    };
    let write = |connection: &Connection, reading: ReadingPlace, second: i64| {
        items::set_progress(
            connection,
            ItemId(1),
            Progress {
                percentage: reading.place(),
                timestamp: at(second),
            },
        )?;
        items::set_seen(connection, ItemId(1), reading.seen())
    };

    // Never opened.
    assert_eq!(read(&connection)?, None);
    // Begun: the place is the first line, and more has been seen.
    let begun = place_of(0.3, 0.35);
    write(&connection, begun, 10)?;
    assert_eq!(read(&connection)?, Some(begun));
    // Back in the text: the place and what was seen go back.
    let back = place_of(0.1, 0.12);
    write(&connection, back, 20)?;
    assert_eq!(read(&connection)?, Some(back));
    // Finished: a seen of 1 and a place of 1.
    let done = place_of(1.0, 1.0);
    write(&connection, done, 30)?;
    assert_eq!(read(&connection)?, Some(done));
    assert!(done.finished());
    // And begun again after it: no longer finished, with no column to clear.
    let again = place_of(0.4, 0.4);
    write(&connection, again, 40)?;
    assert_eq!(read(&connection)?, Some(again));
    assert!(!again.finished());
    Ok(())
}
