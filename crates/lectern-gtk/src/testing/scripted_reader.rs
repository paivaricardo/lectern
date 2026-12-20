// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A `ReaderDoor` for the tests of the screens of the reader, in the manner of
//! [`super::scripted`]: each method answers what the test says, can be held
//! back, counts its calls, and the test can say the events of the core.
//!
//! The place of every method of the door is a field of [`ReaderOn`], named
//! after it, and it works as the places of [`super::scripted::On`] do:
//!
//! ```ignore
//! let (core, script) = fixture.scripted_reader();
//! script.on.reader_settings.answer(settings);          // the next ask gets this
//! script.on.change_reader_settings.fail(error);        // the one after fails
//! script.on.change_reader_settings.asked();            // what each press made of the settings
//! let gate = script.on.change_reader_settings.hold();  // asks wait until released
//! gate.answer(settings);                               // the oldest gets this
//! script.say(Event::ReaderSettingsChanged);            // an event of the core
//! ```
//!
//! What it does when the test says nothing:
//!
//! - **The settings are kept.** `reader_settings` answers what the script
//!   holds ([`ReaderScript::settings`]), and `change_reader_settings` runs the
//!   change on it, answers the result, and says
//!   [`Event::ReaderSettingsChanged`] if something changed: what the real core
//!   does, with no library. What was asked of `change_reader_settings` is what
//!   the change made of the settings the script held at that moment.
//! - Every other method goes to the core behind it, which answers `NotBuilt`
//!   until its body is written. A screen whose test needs more scripts it.
//!
//! The events are the script's: the core that a screen holds takes the events
//! of the core behind it **and** the ones that the test says, in one stream,
//! with `Reload` first as the real one does.
//!
//! Every method is written out in the `impl ReaderDoor`, and the compiler says
//! which one this file lacks when `ReaderDoor` grows; a test
//! (`scripted_reader_tests`) asks each one and checks that its place wrote it
//! down, and the place is a field of [`ReaderOn`] that the test must name.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use lectern_core::facade::events::Hub;
use lectern_core::facade::{AppCore, Attempt, Event, ReaderDoor, Task};
use lectern_core::library::types::ItemId;
use lectern_core::reader::fonts::{FontEntry, RemovedFont};
use lectern_core::reader::lookup::{Entry, LookupState, Summary};
use lectern_core::reader::page::{Header, Page};
use lectern_core::reader::progress::ReadingPlace;
use lectern_core::reader::scheme::Response;
use lectern_core::reader::settings::{FontFamily, ReaderSettings};
use relm4::tokio::runtime::Handle;

use super::scripted::{Script, ScriptedDoor, Slot};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the test scripts and what the door writes down.
pub struct ReaderScript {
    /// Every method of the door: what was asked of it, what it answers, and the
    /// answers held back.
    pub on: ReaderOn,
    /// What `reader_settings` answers and `change_reader_settings` changes,
    /// when the test scripts neither. A test sets it to say what is stored.
    pub settings: Mutex<ReaderSettings>,
    hub: Arc<Hub>,
}

impl ReaderScript {
    /// Says an event of the core to every screen that listens.
    pub fn say(&self, event: Event) {
        self.hub.publish(event);
    }

    /// What is stored now, as the script holds it.
    pub fn stored(&self) -> ReaderSettings {
        lock(&self.settings).clone()
    }

    /// Says what is stored, with the event of a change.
    pub fn store(&self, settings: ReaderSettings) {
        *lock(&self.settings) = settings;
        self.say(Event::ReaderSettingsChanged);
    }
}

/// Every method of the reader's door, named after it. See the [module](self).
pub struct ReaderOn {
    pub resolve: Slot<String, Response>,
    pub open_article: Slot<(ItemId, Header), Page>,
    pub reader_settings: Slot<(), ReaderSettings>,
    /// What each change made of the settings that the script held: the change
    /// is a closure and has no copy.
    pub change_reader_settings: Slot<ReaderSettings, ReaderSettings>,
    pub zen_hint_seen: Slot<(), bool>,
    pub mark_zen_hint_seen: Slot<(), ()>,
    pub reader_fonts: Slot<(), Vec<FontEntry>>,
    pub add_installed_font: Slot<FontFamily, FontEntry>,
    pub import_font: Slot<PathBuf, FontEntry>,
    pub remove_font: Slot<FontFamily, RemovedFont>,
    pub restore_font: Slot<RemovedFont, ()>,
    pub reading_place: Slot<ItemId, Option<ReadingPlace>>,
    pub save_reading_place: Slot<(ItemId, ReadingPlace), ()>,
    pub finish_reading: Slot<ItemId, ()>,
    pub look_up: Slot<(String, Option<String>), LookupState<Entry>>,
    pub look_up_summary: Slot<(String, Option<String>), LookupState<Summary>>,
    pub copy_quote: Slot<(ItemId, String), String>,
    pub web_search_address: Slot<String, String>,
}

impl ReaderOn {
    fn new(runtime: &Handle) -> Self {
        Self {
            resolve: Slot::new(runtime),
            open_article: Slot::new(runtime),
            reader_settings: Slot::new(runtime),
            change_reader_settings: Slot::new(runtime),
            zen_hint_seen: Slot::new(runtime),
            mark_zen_hint_seen: Slot::new(runtime),
            reader_fonts: Slot::new(runtime),
            add_installed_font: Slot::new(runtime),
            import_font: Slot::new(runtime),
            remove_font: Slot::new(runtime),
            restore_font: Slot::new(runtime),
            reading_place: Slot::new(runtime),
            save_reading_place: Slot::new(runtime),
            finish_reading: Slot::new(runtime),
            look_up: Slot::new(runtime),
            look_up_summary: Slot::new(runtime),
            copy_quote: Slot::new(runtime),
            web_search_address: Slot::new(runtime),
        }
    }
}

/// The door of the reader.
pub struct ScriptedReader {
    inner: AppCore,
    pub script: Arc<ReaderScript>,
}

impl ScriptedReader {
    /// The core that a screen holds, made of a [`ScriptedDoor`] in front of
    /// `inner` (the library, with the script that drives it), this reader, and
    /// the events of both. `runtime` is where an answer that is held back
    /// waits: the fixture's.
    ///
    /// [`ScriptedDoor`]: super::scripted::ScriptedDoor
    pub fn in_front_of(
        inner: AppCore,
        runtime: &Handle,
    ) -> (AppCore, Arc<Script>, Arc<ReaderScript>) {
        let hub = Arc::new(Hub::new());
        let (door, library) = ScriptedDoor::shared_in_front_of(inner.clone(), runtime);
        // The events of the door are the hub's, and the core behind says its
        // own through it too.
        library.say_events_through(Arc::clone(&hub));
        // The subscription is made here, and not by the task when the runtime
        // gives it a turn: what the core behind says before that is not lost.
        let mut events = inner.subscribe();
        let through = Arc::clone(&hub);
        runtime.spawn(async move {
            // The first event of a subscription is its own `Reload`, which the
            // hub gives to each subscriber by itself: forwarded, it would come
            // a second time, at any moment, between the events of a test.
            let _ = events.next().await;
            while let Some(event) = events.next().await {
                through.publish(event);
            }
        });
        let script = Arc::new(ReaderScript {
            on: ReaderOn::new(runtime),
            settings: Mutex::new(ReaderSettings::default()),
            hub,
        });
        let reader = Self {
            inner,
            script: Arc::clone(&script),
        };
        (AppCore::from_doors(door, Arc::new(reader)), library, script)
    }
}

impl ReaderDoor for ScriptedReader {
    fn resolve(&self, address: String) -> Attempt<Response> {
        self.script.on.resolve.reply(address.clone(), || {
            ReaderDoor::resolve(&self.inner, address)
        })
    }

    fn open_article(&self, item: ItemId, header: Header) -> Attempt<Page> {
        self.script
            .on
            .open_article
            .reply((item, header.clone()), || {
                ReaderDoor::open_article(&self.inner, item, header)
            })
    }

    fn reader_settings(&self) -> Attempt<ReaderSettings> {
        self.script
            .on
            .reader_settings
            .reply((), || Attempt::ready(Ok(self.script.stored())))
    }

    fn change_reader_settings(
        &self,
        change: Box<dyn FnOnce(&mut ReaderSettings) + Send>,
    ) -> Task<ReaderSettings> {
        // What the change makes of what is stored, which is what the test sees.
        let mut made = self.script.stored();
        change(&mut made);
        self.script
            .on
            .change_reader_settings
            .reply(made.clone(), || {
                let changed = {
                    let mut stored = lock(&self.script.settings);
                    let changed = *stored != made;
                    stored.clone_from(&made);
                    changed
                };
                if changed {
                    self.script.say(Event::ReaderSettingsChanged);
                }
                Task::ready(Ok(made))
            })
    }

    fn zen_hint_seen(&self) -> Attempt<bool> {
        self.script
            .on
            .zen_hint_seen
            .reply((), || ReaderDoor::zen_hint_seen(&self.inner))
    }

    fn mark_zen_hint_seen(&self) -> Task<()> {
        self.script
            .on
            .mark_zen_hint_seen
            .reply((), || ReaderDoor::mark_zen_hint_seen(&self.inner))
    }

    fn reader_fonts(&self) -> Attempt<Vec<FontEntry>> {
        self.script
            .on
            .reader_fonts
            .reply((), || ReaderDoor::reader_fonts(&self.inner))
    }

    fn add_installed_font(&self, family: FontFamily) -> Task<FontEntry> {
        self.script.on.add_installed_font.reply(family.clone(), || {
            ReaderDoor::add_installed_font(&self.inner, family)
        })
    }

    fn import_font(&self, file: PathBuf) -> Task<FontEntry> {
        self.script
            .on
            .import_font
            .reply(file.clone(), || ReaderDoor::import_font(&self.inner, file))
    }

    fn remove_font(&self, family: FontFamily) -> Task<RemovedFont> {
        self.script.on.remove_font.reply(family.clone(), || {
            ReaderDoor::remove_font(&self.inner, family)
        })
    }

    fn restore_font(&self, removed: RemovedFont) -> Task<()> {
        self.script.on.restore_font.reply(removed.clone(), || {
            ReaderDoor::restore_font(&self.inner, removed)
        })
    }

    fn reading_place(&self, item: ItemId) -> Attempt<Option<ReadingPlace>> {
        self.script
            .on
            .reading_place
            .reply(item, || ReaderDoor::reading_place(&self.inner, item))
    }

    fn save_reading_place(&self, item: ItemId, place: ReadingPlace) -> Task<()> {
        self.script.on.save_reading_place.reply((item, place), || {
            ReaderDoor::save_reading_place(&self.inner, item, place)
        })
    }

    fn finish_reading(&self, item: ItemId) -> Task<()> {
        self.script
            .on
            .finish_reading
            .reply(item, || ReaderDoor::finish_reading(&self.inner, item))
    }

    fn look_up(&self, word: String, language: Option<String>) -> Attempt<LookupState<Entry>> {
        self.script
            .on
            .look_up
            .reply((word.clone(), language.clone()), || {
                ReaderDoor::look_up(&self.inner, word, language)
            })
    }

    fn look_up_summary(
        &self,
        title: String,
        language: Option<String>,
    ) -> Attempt<LookupState<Summary>> {
        self.script
            .on
            .look_up_summary
            .reply((title.clone(), language.clone()), || {
                ReaderDoor::look_up_summary(&self.inner, title, language)
            })
    }

    fn copy_quote(&self, item: ItemId, selection: String) -> Attempt<String> {
        self.script
            .on
            .copy_quote
            .reply((item, selection.clone()), || {
                ReaderDoor::copy_quote(&self.inner, item, selection)
            })
    }

    fn web_search_address(&self, selection: String) -> Attempt<String> {
        self.script
            .on
            .web_search_address
            .reply(selection.clone(), || {
                ReaderDoor::web_search_address(&self.inner, selection)
            })
    }
}

impl super::fixture::Fixture {
    /// The core behind a [`ScriptedDoor`](super::scripted::ScriptedDoor) and a
    /// [`ScriptedReader`], and the two scripts that drive them: what a screen of
    /// the reader holds.
    pub fn scripted_reader(&self) -> (AppCore, Arc<Script>, Arc<ReaderScript>) {
        let runtime = self.run(async { Handle::current() });
        let (core, library, reader) = ScriptedReader::in_front_of(self.core(), &runtime);
        *lock(&library.world) = self.rows();
        (core, library, reader)
    }
}
