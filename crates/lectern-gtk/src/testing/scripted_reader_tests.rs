// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Proofs of the scripted reader: that every method of the door writes down
//! what was asked and can be scripted as those of the scripted door can, that
//! the settings are kept and the change says its event, and that the events
//! of the script and of the core behind it are one stream.

use std::path::PathBuf;
use std::time::Duration;

use lectern_core::facade::{AppCore, Event, FacadeError, ReaderDoor};
use lectern_core::library::types::ItemId;
use lectern_core::reader::fonts::{FontEntry, FontSource, RemovedFont};
use lectern_core::reader::lookup::{Entry, LookupState};
use lectern_core::reader::page::Header;
use lectern_core::reader::progress::ReadingPlace;
use lectern_core::reader::settings::{Background, FontFamily, ReaderSettings, TextSize};
use relm4::tokio::time::timeout;

use super::fixture::Fixture;
use super::scripted_reader::ReaderScript;

fn door() -> (Fixture, AppCore, std::sync::Arc<ReaderScript>) {
    let fixture = Fixture::with_articles(1);
    let (core, _library, reader) = fixture.scripted_reader();
    (fixture, core, reader)
}

/// What the future answers, or the failure of the test when it does not answer
/// at once.
fn answered<T>(fixture: &Fixture, future: impl std::future::Future<Output = T>) -> T {
    fixture
        .run(async { timeout(Duration::from_secs(30), future).await })
        .expect("it answered")
}

fn family() -> FontFamily {
    FontFamily::new("Vollkorn").expect("a family")
}

fn entry() -> FontEntry {
    FontEntry {
        family: family(),
        source: FontSource::Installed,
    }
}

#[test]
fn every_method_of_the_door_writes_down_what_was_asked() {
    let (fixture, core, reader) = door();
    let on = &reader.on;
    let item = ItemId(1);
    let place = ReadingPlace::new(0.1, 0.2).expect("a place");
    let removed = RemovedFont {
        entry: entry(),
        position: 0,
        text_font: false,
        heading_font: false,
        code_font: false,
    };
    // What the core behind answers does not matter here: `NotBuilt`, mostly.
    let _ = answered(&fixture, core.resolve("lectern://reader/shell".to_owned()));
    let _ = answered(&fixture, core.open_article(item, Header::default()));
    let _ = answered(&fixture, core.reader_settings());
    let _ = answered(&fixture, core.change_reader_settings(Box::new(|_| {})));
    let _ = answered(&fixture, core.zen_hint_seen());
    let _ = answered(&fixture, core.mark_zen_hint_seen());
    let _ = answered(&fixture, core.reader_fonts());
    let _ = answered(&fixture, core.add_installed_font(family()));
    let _ = answered(&fixture, core.import_font(PathBuf::from("a.ttf")));
    let _ = answered(&fixture, core.remove_font(family()));
    let _ = answered(&fixture, core.restore_font(removed));
    let _ = answered(&fixture, core.reading_place(item));
    let _ = answered(&fixture, core.save_reading_place(item, place));
    let _ = answered(&fixture, core.finish_reading(item));
    let _ = answered(&fixture, core.look_up("word".to_owned(), None));
    let _ = answered(
        &fixture,
        core.look_up_summary("Word".to_owned(), Some("en".to_owned())),
    );
    let _ = answered(&fixture, core.copy_quote(item, "text".to_owned()));
    let _ = answered(&fixture, core.web_search_address("text".to_owned()));

    assert_eq!(on.resolve.asked(), ["lectern://reader/shell"]);
    assert_eq!(on.open_article.asked(), [(item, Header::default())]);
    assert_eq!(on.reader_settings.times(), 1);
    assert_eq!(on.change_reader_settings.times(), 1);
    assert_eq!(on.zen_hint_seen.times(), 1);
    assert_eq!(on.mark_zen_hint_seen.times(), 1);
    assert_eq!(on.reader_fonts.times(), 1);
    assert_eq!(on.add_installed_font.asked(), [family()]);
    assert_eq!(on.import_font.asked(), [PathBuf::from("a.ttf")]);
    assert_eq!(on.remove_font.asked(), [family()]);
    assert_eq!(on.restore_font.times(), 1);
    assert_eq!(on.reading_place.asked(), [item]);
    assert_eq!(on.save_reading_place.times(), 1);
    assert_eq!(on.finish_reading.asked(), [item]);
    assert_eq!(on.look_up.asked(), [("word".to_owned(), None)]);
    assert_eq!(
        on.look_up_summary.asked(),
        [("Word".to_owned(), Some("en".to_owned()))]
    );
    assert_eq!(on.copy_quote.asked(), [(item, "text".to_owned())]);
    assert_eq!(on.web_search_address.asked(), ["text"]);
}

#[test]
fn a_method_answers_what_the_test_says_and_then_fails_when_it_says_so() {
    let (fixture, core, reader) = door();
    reader.on.zen_hint_seen.answer(true);
    reader.on.zen_hint_seen.fail(FacadeError::Closed);
    assert_eq!(answered(&fixture, core.zen_hint_seen()), Ok(true));
    assert_eq!(
        answered(&fixture, core.zen_hint_seen()),
        Err(FacadeError::Closed)
    );

    reader.on.look_up.answer(LookupState::<Entry>::Offline);
    assert!(matches!(
        answered(&fixture, core.look_up("a".to_owned(), None)),
        Ok(LookupState::Offline)
    ));
}

#[test]
fn a_held_method_waits_for_the_test_and_is_answered_in_order() {
    let (fixture, core, reader) = door();
    let gate = reader.on.reader_fonts.hold();
    let first = core.reader_fonts();
    let second = core.reader_fonts();
    // Both asks reach the gate: it is waited for, not guessed at.
    answered(&fixture, async {
        while gate.arrived() < 2 {
            relm4::tokio::task::yield_now().await;
        }
    });
    assert_eq!(gate.waiting(), 2);
    assert!(gate.answer(vec![entry()]));
    assert!(gate.answer(Vec::new()));
    assert_eq!(answered(&fixture, first), Ok(vec![entry()]));
    assert_eq!(answered(&fixture, second), Ok(Vec::new()));
    assert_eq!(reader.on.reader_fonts.times(), 2);
}

#[test]
fn the_settings_are_kept_the_change_is_applied_to_them_and_it_says_its_event() {
    let (fixture, core, reader) = door();
    let mut events = core.subscribe();
    assert!(matches!(
        answered(&fixture, async { events.next().await }),
        Some(Event::Reload)
    ));

    let dark = Box::new(|settings: &mut ReaderSettings| settings.background = Background::Dark);
    let now = answered(&fixture, core.change_reader_settings(dark)).expect("an answer");
    assert_eq!(now.background, Background::Dark);
    assert_eq!(reader.stored(), now, "the script holds what the core would");
    assert_eq!(
        answered(&fixture, core.reader_settings()),
        Ok(reader.stored())
    );
    assert!(matches!(
        answered(&fixture, async { events.next().await }),
        Some(Event::ReaderSettingsChanged)
    ));

    // What was asked is what the change made of what was stored, one for each.
    let larger =
        |settings: &mut ReaderSettings| settings.size = settings.size.up().unwrap_or_default();
    answered(&fixture, core.change_reader_settings(Box::new(larger))).expect("an answer");
    answered(&fixture, core.change_reader_settings(Box::new(larger))).expect("an answer");
    let sizes: Vec<u16> = reader
        .on
        .change_reader_settings
        .asked()
        .iter()
        .map(|settings| settings.size.percent())
        .collect();
    assert_eq!(sizes, [100, 110, 120]);

    // A change that changes nothing says no event: the next one is the test's.
    answered(&fixture, core.change_reader_settings(Box::new(|_| {}))).expect("an answer");
    reader.say(Event::Settings);
    assert!(matches!(
        answered(&fixture, async { events.next().await }),
        Some(Event::ReaderSettingsChanged)
    ));
    assert!(matches!(
        answered(&fixture, async { events.next().await }),
        Some(Event::ReaderSettingsChanged)
    ));
    assert!(matches!(
        answered(&fixture, async { events.next().await }),
        Some(Event::Settings)
    ));
    assert_eq!(TextSize::default().percent(), 100);
}

#[test]
fn a_change_that_is_scripted_to_fail_stores_nothing() {
    let (fixture, core, reader) = door();
    reader.on.change_reader_settings.fail(FacadeError::Closed);
    let dark = Box::new(|settings: &mut ReaderSettings| settings.background = Background::Dark);
    assert_eq!(
        answered(&fixture, core.change_reader_settings(dark)),
        Err(FacadeError::Closed)
    );
    assert_eq!(reader.stored(), ReaderSettings::default());
    assert_eq!(reader.on.change_reader_settings.times(), 1);
}

#[test]
fn what_the_core_behind_says_before_the_forwarding_task_runs_is_not_lost() {
    use lectern_core::facade::input::Name;
    use relm4::tokio::runtime::Builder;

    // A runtime that the test holds: its tasks do not run until the test lets
    // them, so the core says its event with the forwarding still waiting.
    let held = Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime");
    let fixture = Fixture::with_articles(1);
    let (core, _library, _reader) =
        super::scripted_reader::ScriptedReader::in_front_of(fixture.core(), held.handle());
    let mut events = core.subscribe();
    let folder = Name::new("Read later").expect("a name");
    fixture
        .run(fixture.core().create_folder(folder))
        .expect("a folder");

    let seen = held.block_on(async {
        let mut seen = Vec::new();
        while seen.len() < 2 {
            match timeout(Duration::from_secs(5), events.next()).await {
                Ok(Some(event)) => seen.push(event),
                _ => break,
            }
        }
        seen
    });
    assert!(
        matches!(seen.as_slice(), [Event::Reload, Event::Folders]),
        "one Reload, then what the core said: {seen:?}"
    );
}
