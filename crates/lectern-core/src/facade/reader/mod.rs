// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! [`ReaderDoor`]: what the reading screen asks of the core, apart from
//! [`Door`](super::Door), which is closed and in use by the other screens.
//! The contract of Stage 4, written by TAR-088; five tasks write the bodies at
//! once, each in its own file here and in its own files of
//! [`reader`](crate::reader), and none of them edits this file.
//!
//! # How it is built
//!
//! The pattern of TAR-060 (`plans/TAR-060.md`, "The type, and what it holds"):
//!
//! - **[`AppCore`] implements [`ReaderDoor`]**, as it derefs to [`Door`]: a
//!   screen imports the trait and calls `core.reader_settings()`. [`AppCore`]
//!   holds a second door, for the reader, and the same [`Core`] is both when it
//!   is opened (`open`, `for_testing`).
//! - **[`Core`] implements it too**, each method delegating to the method of the
//!   same name that is written in the file of its owner (below), as
//!   `door_impl.rs` does for [`Door`]: **an owner replaces the bodies of its
//!   file and leaves this one alone.**
//! - **A command is a [`Task`]** (it runs to its end if the answer is dropped)
//!   and **a query an [`Attempt`]** (dropping it stops it); the error is the flat
//!   [`FacadeError`], which has [`FacadeError::Reader`] for what only the reader
//!   has. Neither holds a sentence: the interface words every error.
//! - A body that is not written answers [`ReaderError::NotBuilt`], and nothing
//!   panics.
//!
//! # Who writes what
//!
//! | File | Owner | Methods |
//! | --- | --- | --- |
//! | `scheme.rs` | TAR-091 | `resolve` |
//! | `page.rs` | TAR-092 | `open_article` |
//! | `settings.rs`, `fonts.rs` | TAR-093 | `change_reader_settings` and the other settings, the Zen hint, the fonts |
//! | `progress.rs` | TAR-094 | `reading_place`, `save_reading_place`, `finish_reading` |
//! | `lookup.rs`, `engine.rs` | TAR-095 | `look_up`, `look_up_summary`, `copy_quote`, `web_search_address` |
//!
//! `plans/TAR-088.md` has the same list with the report of the proof that asks
//! for each signature.

mod engine;
mod fonts;
mod lookup;
mod page;
mod progress;
mod scheme;
mod settings;

use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::Connection;

use super::app::{locked, AppCore, Core};
use super::task::{Attempt, Task};
use super::FacadeError;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::types::ItemId;
use crate::reader::fonts::{FontEntry, RemovedFont};
use crate::reader::lookup::{Entry, LookupState, Summary};
use crate::reader::page::{Header, Page};
use crate::reader::progress::ReadingPlace;
use crate::reader::scheme::Response;
use crate::reader::settings::{FontFamily, ReaderSettings};
use crate::reader::ReaderError;
use crate::secrets::SecretStore;

/// What the reading screen asks of the core. Object safe, `Send + Sync`, as
/// [`Door`](super::Door) is: [`AppCore`] holds it in an `Arc`.
///
/// What every method of [`Door`](super::Door) promises holds here: none waits,
/// none has a sentence, a command is a [`Task`] and a query an [`Attempt`], and
/// commands reach the library in the order they were called.
pub trait ReaderDoor: Send + Sync {
    // --- The scheme (TAR-091) ------------------------------------------------

    /// The answer to a request of the page for `address`, an address of the
    /// `lectern://` scheme as WebKit gives it: the shell, a script, an article,
    /// an image, a font (`plans/TAR-083.md`, part 2). **It is always a
    /// [`Response`]**: an address that [`Route::parse`] refuses (another host, a
    /// port, a path that no route has) and a thing that is not there are both a
    /// `404`, so the interface has one thing to do with what comes back. The
    /// article is the one that [`open_article`](Self::open_article) made last:
    /// another article is a `404`. An error is a failure of the core itself
    /// (it is closed, the library failed).
    ///
    /// A query: the interface asks it from the handler of the scheme, on the
    /// thread of GTK, and puts the answer in the `URISchemeResponse`.
    ///
    /// [`Route::parse`]: crate::reader::scheme::Route::parse
    fn resolve(&self, address: String) -> Attempt<Response>;

    // --- The page (TAR-092) --------------------------------------------------

    /// Makes the page of the article `item`: its text, in the library, made
    /// into the HTML document that the reader shows (`plans/TAR-083.md`, part
    /// 3, "The generator"), with the words of `header`, which the interface
    /// wrote. The core **keeps the page**, and [`resolve`](Self::resolve) serves
    /// it at `lectern://reader/article/<id>`; opening another article replaces
    /// it. **The page kept is that of the article asked for last**, not of the
    /// one whose page ended last: each call is numbered when it is made, and a
    /// call that ends after a newer one has kept its page does not replace it
    /// (a slow article that is no longer the one on the screen must not take its
    /// place). It does not fetch the text: that is [`Door::text`], which the screen
    /// asks first, and this one answers [`ReaderError::Page`] for an article
    /// whose text is not stored or is damaged. The answer is the page, for its
    /// language and direction, which the shell needs.
    ///
    /// [`Door::text`]: super::Door::text
    fn open_article(&self, item: ItemId, header: Header) -> Attempt<Page>;

    // --- The reading settings (TAR-093) --------------------------------------

    /// Every reading setting, as stored; each one that is not stored, or that
    /// cannot be read, has its default (`design/spec/reader.md`, "Reading
    /// settings").
    fn reader_settings(&self) -> Attempt<ReaderSettings>;

    /// Changes the reading settings: **reads them, runs `change` and writes
    /// them in one transaction**, only the keys that changed, and says
    /// [`Event::ReaderSettingsChanged`] only if one did. It answers what is
    /// stored now, so that a screen shows the truth. Because the change is a
    /// function of what is stored, and not a whole value the screen had read
    /// earlier, two quick presses of Ctrl+= make two steps, and the popover and
    /// the page of Preferences never overwrite each other. A command: the
    /// changes reach the library in the order they were asked.
    ///
    /// [`Event::ReaderSettingsChanged`]: super::Event::ReaderSettingsChanged
    fn change_reader_settings(
        &self,
        change: Box<dyn FnOnce(&mut ReaderSettings) + Send>,
    ) -> Task<ReaderSettings>;

    /// Whether the toast of the first time in Zen mode was shown. It is not a
    /// reading setting, and it never changes the other ones.
    fn zen_hint_seen(&self) -> Attempt<bool>;

    /// Remembers, for good, that the toast of Zen mode was shown.
    fn mark_zen_hint_seen(&self) -> Task<()>;

    // --- The fonts (TAR-093) -------------------------------------------------

    /// The fonts the owner added, in the order they were: the families of the
    /// computer, and the files that were imported, each with its status
    /// ([`Missing`](crate::reader::fonts::FontStatus::Missing) when its file
    /// is gone). The seven that ship are not here: they are
    /// [`TextFont::EMBEDDED`](crate::reader::settings::TextFont::EMBEDDED). Only
    /// GTK can say which families of the computer are still installed
    /// (`plans/TAR-085.md`, question 5).
    fn reader_fonts(&self) -> Attempt<Vec<FontEntry>>;

    /// Adds a family of the computer that the owner chose with the font dialog.
    /// A family that is already in the list is [`ReaderError::FontDuplicate`].
    /// Says [`Event::ReaderSettingsChanged`], as every change of the list of
    /// fonts does.
    ///
    /// [`Event::ReaderSettingsChanged`]: super::Event::ReaderSettingsChanged
    fn add_installed_font(&self, family: FontFamily) -> Task<FontEntry>;

    /// Imports the font in `file` (TTF, OTF or WOFF2): the core copies it into
    /// its folder of fonts and answers the entry. A file that is not a font is
    /// [`ReaderError::Font`], one that is too big [`ReaderError::FontTooLarge`],
    /// one that is already there [`ReaderError::FontDuplicate`].
    fn import_font(&self, file: PathBuf) -> Task<FontEntry>;

    /// Takes the font of `family` out of the list. Nothing is deleted: a file is
    /// set aside, so that [`restore_font`](Self::restore_font) is the Undo of the
    /// toast. **A setting that uses the font goes back to its default in the same
    /// transaction**, and [`RemovedFont`] remembers which, so that Undo brings
    /// back both (`design/spec/preferences.md`).
    fn remove_font(&self, family: FontFamily) -> Task<RemovedFont>;

    /// Brings back a font that [`remove_font`](Self::remove_font) took out, with
    /// the settings that used it. (The Undo of `Door` is closed on its own kinds
    /// of entry: a font has its own pair of commands.)
    fn restore_font(&self, removed: RemovedFont) -> Task<()>;

    // --- The place (TAR-094) -------------------------------------------------

    /// Where the reader is in the article `item`: the place to resume from, what
    /// was seen and whether it is finished; `None` when it was never opened.
    /// The two numbers are the library's own (`items.progress`, `items.seen`):
    /// what [`Door::record_progress`](super::Door::record_progress) writes.
    fn reading_place(&self, item: ItemId) -> Attempt<Option<ReadingPlace>>;

    /// Records the place of the reader, with the rule of `design/spec/reader.md`
    /// ("Progress"): it does what `record_progress` does (the outbox,
    /// `Articles::Changed`) and then says [`Event::ReadingPlaceSaved`], which
    /// tells the reader that a save is done. **It never finishes an article by
    /// itself**: what was seen stops at 0.99, unless the article is finished
    /// already and the place is still at its end; going back into the text lowers
    /// what was seen. [`finish_reading`](Self::finish_reading) is what finishes.
    ///
    /// [`Event::ReadingPlaceSaved`]: super::Event::ReadingPlaceSaved
    fn save_reading_place(&self, item: ItemId, place: ReadingPlace) -> Task<()>;

    /// Finishes the article `item`: the person reached its end and said so (the
    /// end of the text, the "Finished" row), as `design/spec/reader.md` has it.
    /// What was seen and the place are 1, and the place goes to Instapaper as 1.
    /// Says [`Event::ReadingPlaceSaved`](super::Event::ReadingPlaceSaved).
    fn finish_reading(&self, item: ItemId) -> Task<()>;

    // --- Look Up, quote and search (TAR-095) --------------------------------

    /// What Wiktionary says of `word`, for an article in `language` (its tag
    /// as [`Page::language`] has it, or `None` when it has none): the state of
    /// the first tab of the popover. The cache of lookups (`Paths::lookups`)
    /// answers a word seen before, offline too. A language with no route is
    /// [`LookupState::NotFound`], no network is [`LookupState::Offline`]; a
    /// server that asks to wait is [`ReaderError::Busy`]. The spinner of the
    /// wait is the screen's.
    fn look_up(&self, word: String, language: Option<String>) -> Attempt<LookupState<Entry>>;

    /// What Wikipedia says of `title`: the second tab. The same states.
    fn look_up_summary(
        &self,
        title: String,
        language: Option<String>,
    ) -> Attempt<LookupState<Summary>>;

    /// The Markdown quote of `selection` taken from the article `item`, with
    /// its author, title and link: what "Copy Quote" puts in the clipboard. A
    /// selection that is empty or too long is [`ReaderError::Selection`].
    fn copy_quote(&self, item: ItemId, selection: String) -> Attempt<String>;

    /// The address that "Search the Web" opens for `selection`, with the
    /// engine of the settings.
    fn web_search_address(&self, selection: String) -> Attempt<String>;
}

/// What a body that is not written answers.
fn not_built<T>() -> Result<T, FacadeError> {
    Err(ReaderError::NotBuilt.into())
}

// --- The page that is kept ---------------------------------------------------

/// The pages that the core keeps for the reader: the one of the article that
/// `open_article` was asked for last, which `resolve` serves. Each call is
/// numbered when it is made ([`ask`](Self::ask)); a page is kept
/// ([`keep`](Self::keep)) only if no later call has kept its own, so the
/// order of the calls decides, and not the order in which they end.
#[derive(Debug, Default)]
pub struct Pages {
    asked: u64,
    kept: Option<(u64, ItemId, Arc<Page>)>,
}

impl Pages {
    /// Numbers a call of `open_article`: later calls have higher numbers.
    pub fn ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    /// Keeps `page`, made for the call `number`, unless the page kept is of a
    /// later call. Whether it was kept.
    pub fn keep(&mut self, number: u64, item: ItemId, page: Arc<Page>) -> bool {
        let newer = self
            .kept
            .as_ref()
            .is_none_or(|(kept_number, ..)| number > *kept_number);
        if newer {
            self.kept = Some((number, item, page));
        }
        newer
    }

    /// The page kept, when it is the page of `item`: any other article has none.
    pub fn find(&self, item: ItemId) -> Option<Arc<Page>> {
        self.kept
            .as_ref()
            .filter(|(_, kept, _)| *kept == item)
            .map(|(_, _, page)| Arc::clone(page))
    }
}

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    /// Numbers a call of `open_article`, in the method and on the thread of the
    /// caller, so that the number follows the order of the calls.
    pub(super) fn ask_page(&self) -> u64 {
        locked(&self.inner.last_page).ask()
    }

    /// Keeps the page that the call `number` made, unless a later call has kept
    /// its own. Whether it was kept.
    pub(super) fn keep_page(&self, number: u64, item: ItemId, page: Page) -> bool {
        locked(&self.inner.last_page).keep(number, item, Arc::new(page))
    }

    /// The page kept, when it is the one of `item`; what `resolve` serves.
    #[allow(dead_code, reason = "resolve uses it (TAR-091)")]
    pub(super) fn kept_page(&self, item: ItemId) -> Option<Arc<Page>> {
        locked(&self.inner.last_page).find(item)
    }
}

// --- What the owners' files use: the reader's errors through the core ---------

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    /// A query on the library whose function answers [`ReaderError`], which
    /// [`Core::read`] cannot carry: the same, and the error comes to the caller
    /// as itself ([`FacadeError::Reader`], or the library's own).
    /// For the changes, [`Core::command_reader`] and
    /// [`Core::command_reader_prepared`] do the same, and roll back on any error.
    pub(super) fn read_reader<T>(
        &self,
        read: impl FnOnce(&Connection) -> Result<T, ReaderError> + Send + 'static,
    ) -> Attempt<T>
    where
        T: Send + 'static,
    {
        let answer = self.read(move |connection| Ok(read(connection)));
        Attempt::spawn(&self.inner.runtime, async move {
            answer.await?.map_err(FacadeError::from)
        })
    }
}

// --- Core --------------------------------------------------------------------

impl<C, S> ReaderDoor for Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    fn resolve(&self, address: String) -> Attempt<Response> {
        Core::resolve(self, address)
    }

    fn open_article(&self, item: ItemId, header: Header) -> Attempt<Page> {
        Core::open_article(self, item, header)
    }

    fn reader_settings(&self) -> Attempt<ReaderSettings> {
        Core::reader_settings(self)
    }

    fn change_reader_settings(
        &self,
        change: Box<dyn FnOnce(&mut ReaderSettings) + Send>,
    ) -> Task<ReaderSettings> {
        Core::change_reader_settings(self, change)
    }

    fn zen_hint_seen(&self) -> Attempt<bool> {
        Core::zen_hint_seen(self)
    }

    fn mark_zen_hint_seen(&self) -> Task<()> {
        Core::mark_zen_hint_seen(self)
    }

    fn reader_fonts(&self) -> Attempt<Vec<FontEntry>> {
        Core::reader_fonts(self)
    }

    fn add_installed_font(&self, family: FontFamily) -> Task<FontEntry> {
        Core::add_installed_font(self, family)
    }

    fn import_font(&self, file: PathBuf) -> Task<FontEntry> {
        Core::import_font(self, file)
    }

    fn remove_font(&self, family: FontFamily) -> Task<RemovedFont> {
        Core::remove_font(self, family)
    }

    fn restore_font(&self, removed: RemovedFont) -> Task<()> {
        Core::restore_font(self, removed)
    }

    fn reading_place(&self, item: ItemId) -> Attempt<Option<ReadingPlace>> {
        Core::reading_place(self, item)
    }

    fn save_reading_place(&self, item: ItemId, place: ReadingPlace) -> Task<()> {
        Core::save_reading_place(self, item, place)
    }

    fn finish_reading(&self, item: ItemId) -> Task<()> {
        Core::finish_reading(self, item)
    }

    fn look_up(&self, word: String, language: Option<String>) -> Attempt<LookupState<Entry>> {
        Core::look_up(self, word, language)
    }

    fn look_up_summary(
        &self,
        title: String,
        language: Option<String>,
    ) -> Attempt<LookupState<Summary>> {
        Core::look_up_summary(self, title, language)
    }

    fn copy_quote(&self, item: ItemId, selection: String) -> Attempt<String> {
        Core::copy_quote(self, item, selection)
    }

    fn web_search_address(&self, selection: String) -> Attempt<String> {
        Core::web_search_address(self, selection)
    }
}

// --- AppCore -----------------------------------------------------------------

impl ReaderDoor for AppCore {
    fn resolve(&self, address: String) -> Attempt<Response> {
        self.reader_door().resolve(address)
    }

    fn open_article(&self, item: ItemId, header: Header) -> Attempt<Page> {
        self.reader_door().open_article(item, header)
    }

    fn reader_settings(&self) -> Attempt<ReaderSettings> {
        self.reader_door().reader_settings()
    }

    fn change_reader_settings(
        &self,
        change: Box<dyn FnOnce(&mut ReaderSettings) + Send>,
    ) -> Task<ReaderSettings> {
        self.reader_door().change_reader_settings(change)
    }

    fn zen_hint_seen(&self) -> Attempt<bool> {
        self.reader_door().zen_hint_seen()
    }

    fn mark_zen_hint_seen(&self) -> Task<()> {
        self.reader_door().mark_zen_hint_seen()
    }

    fn reader_fonts(&self) -> Attempt<Vec<FontEntry>> {
        self.reader_door().reader_fonts()
    }

    fn add_installed_font(&self, family: FontFamily) -> Task<FontEntry> {
        self.reader_door().add_installed_font(family)
    }

    fn import_font(&self, file: PathBuf) -> Task<FontEntry> {
        self.reader_door().import_font(file)
    }

    fn remove_font(&self, family: FontFamily) -> Task<RemovedFont> {
        self.reader_door().remove_font(family)
    }

    fn restore_font(&self, removed: RemovedFont) -> Task<()> {
        self.reader_door().restore_font(removed)
    }

    fn reading_place(&self, item: ItemId) -> Attempt<Option<ReadingPlace>> {
        self.reader_door().reading_place(item)
    }

    fn save_reading_place(&self, item: ItemId, place: ReadingPlace) -> Task<()> {
        self.reader_door().save_reading_place(item, place)
    }

    fn finish_reading(&self, item: ItemId) -> Task<()> {
        self.reader_door().finish_reading(item)
    }

    fn look_up(&self, word: String, language: Option<String>) -> Attempt<LookupState<Entry>> {
        self.reader_door().look_up(word, language)
    }

    fn look_up_summary(
        &self,
        title: String,
        language: Option<String>,
    ) -> Attempt<LookupState<Summary>> {
        self.reader_door().look_up_summary(title, language)
    }

    fn copy_quote(&self, item: ItemId, selection: String) -> Attempt<String> {
        self.reader_door().copy_quote(item, selection)
    }

    fn web_search_address(&self, selection: String) -> Attempt<String> {
        self.reader_door().web_search_address(selection)
    }
}

/// The reader that [`AppCore::from_door`] gives: a screen whose test supplies
/// only a [`Door`](super::Door) has no reader, and every method says so.
/// `from_doors` gives a reader of the test's own.
pub(super) struct NoReader;

impl ReaderDoor for NoReader {
    fn resolve(&self, _address: String) -> Attempt<Response> {
        Attempt::ready(not_built())
    }

    fn open_article(&self, _item: ItemId, _header: Header) -> Attempt<Page> {
        Attempt::ready(not_built())
    }

    fn reader_settings(&self) -> Attempt<ReaderSettings> {
        Attempt::ready(not_built())
    }

    fn change_reader_settings(
        &self,
        _change: Box<dyn FnOnce(&mut ReaderSettings) + Send>,
    ) -> Task<ReaderSettings> {
        Task::ready(not_built())
    }

    fn zen_hint_seen(&self) -> Attempt<bool> {
        Attempt::ready(not_built())
    }

    fn mark_zen_hint_seen(&self) -> Task<()> {
        Task::ready(not_built())
    }

    fn reader_fonts(&self) -> Attempt<Vec<FontEntry>> {
        Attempt::ready(not_built())
    }

    fn add_installed_font(&self, _family: FontFamily) -> Task<FontEntry> {
        Task::ready(not_built())
    }

    fn import_font(&self, _file: PathBuf) -> Task<FontEntry> {
        Task::ready(not_built())
    }

    fn remove_font(&self, _family: FontFamily) -> Task<RemovedFont> {
        Task::ready(not_built())
    }

    fn restore_font(&self, _removed: RemovedFont) -> Task<()> {
        Task::ready(not_built())
    }

    fn reading_place(&self, _item: ItemId) -> Attempt<Option<ReadingPlace>> {
        Attempt::ready(not_built())
    }

    fn save_reading_place(&self, _item: ItemId, _place: ReadingPlace) -> Task<()> {
        Task::ready(not_built())
    }

    fn finish_reading(&self, _item: ItemId) -> Task<()> {
        Task::ready(not_built())
    }

    fn look_up(&self, _word: String, _language: Option<String>) -> Attempt<LookupState<Entry>> {
        Attempt::ready(not_built())
    }

    fn look_up_summary(
        &self,
        _title: String,
        _language: Option<String>,
    ) -> Attempt<LookupState<Summary>> {
        Attempt::ready(not_built())
    }

    fn copy_quote(&self, _item: ItemId, _selection: String) -> Attempt<String> {
        Attempt::ready(not_built())
    }

    fn web_search_address(&self, _selection: String) -> Attempt<String> {
        Attempt::ready(not_built())
    }
}

impl AppCore {
    /// The door of the reader that `from_door` has by default: every method
    /// answers [`ReaderError::NotBuilt`].
    pub(super) fn no_reader() -> Arc<dyn ReaderDoor> {
        Arc::new(NoReader)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::facade::testing::test_core;
    use crate::library::settings::Setting;
    use crate::library::types::TextDirection;
    use crate::reader::settings::Layout;

    /// A setting of the tests only, to see what a command wrote and what it did not.
    const KEY: Setting<bool> = Setting::new("test.reader_command", || false);

    /// A reader that answers what it is asked at once and writes down each call
    /// with the arguments that matter: the door of the reader, proved with no
    /// `Core`, so that a body that an owner writes cannot break these tests.
    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<String>>,
    }

    impl Fake {
        fn note(&self, call: impl Into<String>) {
            self.calls.lock().expect("a lock").push(call.into());
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().expect("a lock").clone()
        }
    }

    fn family(name: &str) -> FontFamily {
        FontFamily::new(name).expect("a family")
    }

    fn place() -> ReadingPlace {
        ReadingPlace::new(0.1, 0.2).expect("a place")
    }

    fn page() -> Page {
        Page {
            html: "<p>".to_owned(),
            language: Some("en".to_owned()),
            direction: TextDirection::LeftToRight,
        }
    }

    fn entry_of(name: &str) -> FontEntry {
        FontEntry {
            family: family(name),
            source: crate::reader::fonts::FontSource::Installed,
        }
    }

    impl ReaderDoor for Fake {
        fn resolve(&self, address: String) -> Attempt<Response> {
            self.note(format!("resolve {address}"));
            Attempt::ready(Ok(Response {
                status: 204,
                mime: "text/plain".to_owned(),
                headers: Vec::new(),
                body: Vec::new(),
            }))
        }

        fn open_article(&self, item: ItemId, header: Header) -> Attempt<Page> {
            self.note(format!("open_article {} {:?}", item.0, header.source));
            Attempt::ready(Ok(page()))
        }

        fn reader_settings(&self) -> Attempt<ReaderSettings> {
            self.note("reader_settings");
            Attempt::ready(Ok(ReaderSettings::default()))
        }

        fn change_reader_settings(
            &self,
            change: Box<dyn FnOnce(&mut ReaderSettings) + Send>,
        ) -> Task<ReaderSettings> {
            self.note("change_reader_settings");
            let mut settings = ReaderSettings::default();
            change(&mut settings);
            Task::ready(Ok(settings))
        }

        fn zen_hint_seen(&self) -> Attempt<bool> {
            self.note("zen_hint_seen");
            Attempt::ready(Ok(true))
        }

        fn mark_zen_hint_seen(&self) -> Task<()> {
            self.note("mark_zen_hint_seen");
            Task::ready(Ok(()))
        }

        fn reader_fonts(&self) -> Attempt<Vec<FontEntry>> {
            self.note("reader_fonts");
            Attempt::ready(Ok(vec![entry_of("Noto Serif")]))
        }

        fn add_installed_font(&self, family: FontFamily) -> Task<FontEntry> {
            self.note(format!("add_installed_font {}", family.as_str()));
            Task::ready(Ok(entry_of(family.as_str())))
        }

        fn import_font(&self, file: PathBuf) -> Task<FontEntry> {
            self.note(format!("import_font {}", file.display()));
            Task::ready(Ok(entry_of("Imported")))
        }

        fn remove_font(&self, family: FontFamily) -> Task<RemovedFont> {
            self.note(format!("remove_font {}", family.as_str()));
            Task::ready(Ok(RemovedFont {
                entry: entry_of(family.as_str()),
                position: 0,
                text_font: true,
                heading_font: false,
                code_font: false,
            }))
        }

        fn restore_font(&self, removed: RemovedFont) -> Task<()> {
            self.note(format!("restore_font {}", removed.entry.family.as_str()));
            Task::ready(Ok(()))
        }

        fn reading_place(&self, item: ItemId) -> Attempt<Option<ReadingPlace>> {
            self.note(format!("reading_place {}", item.0));
            Attempt::ready(Ok(Some(place())))
        }

        fn save_reading_place(&self, item: ItemId, place: ReadingPlace) -> Task<()> {
            self.note(format!("save_reading_place {} {}", item.0, place.place()));
            Task::ready(Ok(()))
        }

        fn finish_reading(&self, item: ItemId) -> Task<()> {
            self.note(format!("finish_reading {}", item.0));
            Task::ready(Ok(()))
        }

        fn look_up(&self, word: String, language: Option<String>) -> Attempt<LookupState<Entry>> {
            self.note(format!("look_up {word} {language:?}"));
            Attempt::ready(Ok(LookupState::NotFound))
        }

        fn look_up_summary(
            &self,
            title: String,
            language: Option<String>,
        ) -> Attempt<LookupState<Summary>> {
            self.note(format!("look_up_summary {title} {language:?}"));
            Attempt::ready(Ok(LookupState::Offline))
        }

        fn copy_quote(&self, item: ItemId, selection: String) -> Attempt<String> {
            self.note(format!("copy_quote {} {selection}", item.0));
            Attempt::ready(Ok("> a quote".to_owned()))
        }

        fn web_search_address(&self, selection: String) -> Attempt<String> {
            self.note(format!("web_search_address {selection}"));
            Attempt::ready(Ok("https://example.org/?q=a".to_owned()))
        }
    }

    /// Whether the answer is the one of a body that is not written.
    fn unbuilt<T>(answer: &Result<T, FacadeError>) -> bool {
        matches!(answer, Err(FacadeError::Reader(ReaderError::NotBuilt)))
    }

    /// An app core whose library is a real core of the tests and whose reader is
    /// `reader`: only the reader's door is what is proved.
    async fn app_with(reader: Arc<dyn ReaderDoor>) -> AppCore {
        let (core, _fake) = test_core().await;
        AppCore::from_doors(Arc::new(core), reader)
    }

    #[tokio::test]
    async fn the_app_core_hands_each_call_to_the_door_of_the_reader_with_its_arguments() {
        let fake = Arc::new(Fake::default());
        let app = app_with(fake.clone()).await;

        assert_eq!(
            app.resolve("lectern://reader/a".to_owned())
                .await
                .map(|response| response.status),
            Ok(204)
        );
        let header = Header {
            source: Some("example.org".to_owned()),
            ..Header::default()
        };
        assert_eq!(app.open_article(ItemId(7), header).await, Ok(page()));
        assert_eq!(app.reader_settings().await, Ok(ReaderSettings::default()));
        let changed = app
            .change_reader_settings(Box::new(|settings| settings.layout = Layout::Paged))
            .await;
        assert_eq!(changed.map(|settings| settings.layout), Ok(Layout::Paged));
        assert_eq!(app.zen_hint_seen().await, Ok(true));
        assert_eq!(app.mark_zen_hint_seen().await, Ok(()));
        assert_eq!(app.reader_fonts().await, Ok(vec![entry_of("Noto Serif")]));
        assert_eq!(
            app.add_installed_font(family("Fira")).await,
            Ok(entry_of("Fira"))
        );
        assert_eq!(
            app.import_font(PathBuf::from("/tmp/a.ttf")).await,
            Ok(entry_of("Imported"))
        );
        let removed = app.remove_font(family("Fira")).await;
        let removed = removed.expect("a removed font");
        assert!(removed.text_font && !removed.heading_font && !removed.code_font);
        assert_eq!(app.restore_font(removed).await, Ok(()));
        assert_eq!(app.reading_place(ItemId(7)).await, Ok(Some(place())));
        assert_eq!(app.save_reading_place(ItemId(7), place()).await, Ok(()));
        assert_eq!(app.finish_reading(ItemId(7)).await, Ok(()));
        assert_eq!(
            app.look_up("casa".to_owned(), Some("pt".to_owned())).await,
            Ok(LookupState::NotFound)
        );
        assert_eq!(
            app.look_up_summary("Casa".to_owned(), None).await,
            Ok(LookupState::Offline)
        );
        assert_eq!(
            app.copy_quote(ItemId(7), "some words".to_owned()).await,
            Ok("> a quote".to_owned())
        );
        assert_eq!(
            app.web_search_address("some words".to_owned()).await,
            Ok("https://example.org/?q=a".to_owned())
        );

        assert_eq!(
            fake.calls(),
            [
                "resolve lectern://reader/a",
                "open_article 7 Some(\"example.org\")",
                "reader_settings",
                "change_reader_settings",
                "zen_hint_seen",
                "mark_zen_hint_seen",
                "reader_fonts",
                "add_installed_font Fira",
                "import_font /tmp/a.ttf",
                "remove_font Fira",
                "restore_font Fira",
                "reading_place 7",
                "save_reading_place 7 0.1",
                "finish_reading 7",
                "look_up casa Some(\"pt\")",
                "look_up_summary Casa None",
                "copy_quote 7 some words",
                "web_search_address some words",
            ]
        );
    }

    #[tokio::test]
    async fn a_screen_may_hold_the_door_of_the_reader_as_an_object() {
        // A type-level proof: the core is a door, and the trait is object safe.
        let (core, _fake) = test_core().await;
        let _door: Arc<dyn ReaderDoor> = Arc::new(core.clone());
        // The core that is both doors is one core.
        let both = AppCore::from_core(core.clone());
        assert_eq!(both.status(), core.status());
    }

    #[tokio::test]
    async fn an_app_core_made_of_a_door_of_the_library_alone_has_a_reader_that_says_it_is_not_built(
    ) {
        let (core, _fake) = test_core().await;
        let alone = AppCore::from_door(Arc::new(core));
        assert!(unbuilt(
            &alone.resolve("lectern://reader/a".to_owned()).await
        ));
        assert!(unbuilt(
            &alone.open_article(ItemId(1), Header::default()).await
        ));
        assert!(unbuilt(&alone.reader_settings().await));
        assert!(unbuilt(
            &alone.change_reader_settings(Box::new(|_| ())).await
        ));
        assert!(unbuilt(&alone.zen_hint_seen().await));
        assert!(unbuilt(&alone.mark_zen_hint_seen().await));
        assert!(unbuilt(&alone.reader_fonts().await));
        assert!(unbuilt(&alone.add_installed_font(family("A")).await));
        assert!(unbuilt(&alone.import_font(PathBuf::from("a.ttf")).await));
        assert!(unbuilt(&alone.remove_font(family("A")).await));
        let removed = RemovedFont {
            entry: entry_of("A"),
            position: 0,
            text_font: false,
            heading_font: false,
            code_font: false,
        };
        assert!(unbuilt(&alone.restore_font(removed).await));
        assert!(unbuilt(&alone.reading_place(ItemId(1)).await));
        assert!(unbuilt(&alone.save_reading_place(ItemId(1), place()).await));
        assert!(unbuilt(&alone.finish_reading(ItemId(1)).await));
        assert!(unbuilt(&alone.look_up("a".to_owned(), None).await));
        assert!(unbuilt(&alone.look_up_summary("a".to_owned(), None).await));
        assert!(unbuilt(&alone.copy_quote(ItemId(1), "a".to_owned()).await));
        assert!(unbuilt(&alone.web_search_address("a".to_owned()).await));
        // The door of the library is still the one it was given.
        assert!(alone.folders().await.is_ok());
    }

    #[tokio::test]
    async fn an_error_of_the_reader_in_a_command_rolls_it_back_and_arrives_as_itself() {
        use crate::library::LibraryError;

        let (core, _fake) = test_core().await;
        let stored = |core: &Core<_, _>| core.read(|connection| KEY.read(connection));

        // An error after a write: the write is gone, and the cause is the
        // reader's own, not a generic one.
        let failed = core
            .command_reader(
                |transaction, _now| {
                    KEY.write(transaction, &true)?;
                    Err::<(), _>(ReaderError::FontDuplicate)
                },
                |_core, ()| (),
            )
            .await;
        assert_eq!(failed, Err(FacadeError::Reader(ReaderError::FontDuplicate)));
        assert_eq!(stored(&core).await, Ok(false));

        // An error of the library is the library's, as it is everywhere.
        let broken = core
            .command_reader(
                |_transaction, _now| Err::<(), _>(ReaderError::Library(LibraryError::NotFound)),
                |_core, ()| (),
            )
            .await;
        assert_eq!(broken, Err(FacadeError::Library(LibraryError::NotFound)));

        // What goes well is committed, and `after` makes the answer.
        let written = core
            .command_reader(
                |transaction, _now| {
                    KEY.write(transaction, &true)?;
                    Ok(7)
                },
                |_core, seven| seven + 1,
            )
            .await;
        assert_eq!(written, Ok(8));
        assert_eq!(stored(&core).await, Ok(true));

        // The same with work before the transaction.
        let prepared = core
            .command_reader_prepared(
                |_now| 3,
                |transaction, _now, three| {
                    KEY.write(transaction, &false)?;
                    Ok(three)
                },
                |_core, three| three * 2,
            )
            .await;
        assert_eq!(prepared, Ok(6));
        assert_eq!(stored(&core).await, Ok(false));
    }

    #[tokio::test]
    async fn a_query_whose_function_answers_the_reader_error_gives_it_as_it_is() {
        let (core, _fake) = test_core().await;
        assert_eq!(core.read_reader(|_| Ok(5)).await, Ok(5));
        assert_eq!(
            core.read_reader(|_| Err::<(), _>(ReaderError::Selection))
                .await,
            Err(FacadeError::Reader(ReaderError::Selection))
        );
    }

    fn page_of(html: &str) -> Page {
        Page {
            html: html.to_owned(),
            ..page()
        }
    }

    #[test]
    fn the_page_kept_is_that_of_the_article_asked_for_last_and_not_of_the_one_that_ended_last() {
        let mut pages = Pages::default();
        let first = pages.ask();
        let second = pages.ask();
        assert!(second > first);
        // The second article is quick; the first, slow, ends after it.
        assert!(pages.keep(second, ItemId(2), Arc::new(page_of("two"))));
        assert!(!pages.keep(first, ItemId(1), Arc::new(page_of("one"))));
        assert_eq!(pages.find(ItemId(1)), None);
        assert_eq!(
            pages
                .find(ItemId(2))
                .map(|page| page.html.clone())
                .as_deref(),
            Some("two")
        );
        // Any other article is not served, and a later call replaces the page.
        assert_eq!(pages.find(ItemId(3)), None);
        let third = pages.ask();
        assert!(pages.keep(third, ItemId(3), Arc::new(page_of("three"))));
        assert_eq!(pages.find(ItemId(2)), None);
        assert!(pages.find(ItemId(3)).is_some());
        // The same call does not keep twice, and the same article asked again
        // takes the place of its older page.
        assert!(!pages.keep(third, ItemId(3), Arc::new(page_of("again"))));
        let fourth = pages.ask();
        assert!(pages.keep(fourth, ItemId(3), Arc::new(page_of("four"))));
        assert_eq!(
            pages
                .find(ItemId(3))
                .map(|page| page.html.clone())
                .as_deref(),
            Some("four")
        );
    }

    #[tokio::test]
    async fn the_core_numbers_a_call_when_it_is_made_and_serves_the_page_of_the_latest() {
        let (core, _fake) = test_core().await;
        let first = core.ask_page();
        let second = core.ask_page();
        assert!(core.keep_page(second, ItemId(2), page_of("two")));
        assert!(!core.keep_page(first, ItemId(1), page_of("one")));
        assert!(core.kept_page(ItemId(1)).is_none());
        assert_eq!(
            core.kept_page(ItemId(2))
                .map(|page| page.html.clone())
                .as_deref(),
            Some("two")
        );
        // Nothing was asked for the others.
        assert!(core.kept_page(ItemId(404)).is_none());
    }
}
