// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Proofs of the scripted door: that every method of it writes down what was
//! asked and can be scripted the same way, that an answer can be held back
//! and an ask that was dropped is seen, and that the short forms that the
//! tests of the screens use still work.

use std::time::Duration;

use lectern_core::facade::account::Connection;
use lectern_core::facade::answer::{Saved, Search};
use lectern_core::facade::input::{Address, Destination, Document, Fraction, Name, SaveTo};
use lectern_core::facade::state::{Network, Settings, Status};
use lectern_core::facade::testing::{other_account, unsynced};
use lectern_core::facade::undo::{UndoId, UndoKind};
use lectern_core::facade::{AppCore, FacadeError};
use lectern_core::library::connection::Library;
use lectern_core::library::search::{self, Query, Scope};
use lectern_core::library::settings::SyncInterval;
use lectern_core::library::types::{FolderId, ItemId, TagId, View};
use lectern_core::secrets::Secret;
use relm4::tokio::time::{sleep, timeout};

use super::fixture::Fixture;
use super::scripted::{On, QuestionAsked, Script};

fn door() -> (Fixture, AppCore, std::sync::Arc<Script>) {
    let fixture = Fixture::with_articles(3);
    let (core, script) = fixture.scripted();
    (fixture, core, script)
}

fn address() -> Address {
    Address::parse("https://example.org/a").expect("an address")
}

fn name(text: &str) -> Name {
    Name::new(text).expect("a name")
}

/// What the future answers, or the failure of the test when it does not answer
/// at once: a held answer that was not meant to be held must not hang the run.
fn answered<T>(fixture: &Fixture, future: impl std::future::Future<Output = T>) -> T {
    fixture
        .run(async { timeout(Duration::from_secs(5), future).await })
        .expect("it answered")
}

/// A search of a library of its own, since the core has not written `search`:
/// what a screen hands back to `search_page`.
fn a_search(fixture: &Fixture) -> Search {
    fixture.run(async {
        let library = Library::open_in_memory().await.expect("a library");
        let results = library
            .call(|connection| {
                search::search(
                    connection,
                    Scope::Library,
                    &Query::new("article").expect("a query"),
                )
            })
            .await
            .expect("a search");
        Search::new(results)
    })
}

/// Waits, with no main loop, until `condition` holds.
fn wait_for(what: &str, condition: impl Fn() -> bool) {
    for _ in 0..500 {
        if condition() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("gave up waiting for {what}");
}

/// Asks every method of the door once, the way a screen does. The commands
/// that the core has not written answer `Unwritten`, and whatever each says is
/// not the point.
fn ask_every_method(fixture: &Fixture, core: &AppCore, an_id: UndoId) {
    let search = a_search(fixture);
    let place = Fraction::new(0.5).expect("a fraction");
    let item = ItemId(1);
    let folder = FolderId(1);
    let tag = TagId(1);

    fixture.run(async {
        drop(core.close());
    });
    core.set_network(Network::Offline);
    let _ = core.subscribe();
    let _ = core.status();
    let _ = core.last_undo();
    let _ = core.can_undo(an_id);
    fixture.run(async {
        let _ = core.sidebar(5, None).await;
        let _ = core.folders().await;
        let _ = core.folder_entries().await;
        let _ = core.tags("a".to_owned(), 5).await;
        let _ = core.move_choices(item).await;
        let _ = core.item_for_address(&address()).await;
        let _ = core.settings().await;
        let _ = core.list(View::Inbox, None, 10).await;
        let _ = core.rows(vec![item]).await;
        let _ = core.item(item).await;
        let _ = core.search(Scope::Library, "article".to_owned()).await;
        let _ = core.search_page(search, 0, 10).await;
        let _ = core.text(item).await;
        let _ = core.image("https://example.org/i.png".to_owned()).await;
        let _ = core.download_again(item).await;
        let _ = core.save_url(address(), SaveTo::Synced).await;
        let _ = core
            .upload(Document::new("note.md", b"hello").expect("a document"))
            .await;
        let _ = core.move_to(item, Destination::Archive).await;
        let _ = core.set_liked(item, true).await;
        let _ = core.add_tag(item, name("tag")).await;
        let _ = core.remove_tag(item, tag).await;
        let _ = core.delete(item).await;
        let _ = core.record_progress(item, place, place).await;
        let _ = core.create_folder(name("Folder")).await;
        let _ = core.rename_folder(folder, name("Other")).await;
        let _ = core.delete_folder(folder).await;
        let _ = core.reorder_folders(vec![folder]).await;
        let _ = core.create_tag(name("tag")).await;
        let _ = core.rename_tag(tag, name("other")).await;
        let _ = core.undo(an_id).await;
        let _ = core.undo_last().await;
        let _ = core.connect(Secret::new("a-fake-token")).await;
        let _ = core
            .replace_account(other_account("a-fake-token", "ana", 2, 1))
            .await;
        let _ = core.disconnect().await;
        let _ = core.finish_disconnect(an_id).await;
        let _ = core.set_sync(true).await;
        let _ = core
            .answer_unsynced(unsynced(vec![item]).expect("a question"), true)
            .await;
        let _ = core.set_sync_interval(SyncInterval::Hour).await;
        let _ = core.sync_now().await;
    });
}

#[test]
fn every_method_of_the_door_writes_down_what_it_was_asked() {
    let (fixture, core, script) = door();
    let an_id = script.entry(UndoKind::Like(true));
    script.forget(an_id);
    ask_every_method(&fixture, &core, an_id);

    // The destructuring names every field of `On` and has no `..`: a method
    // that is added to the door, and so to `On`, stops this from compiling
    // until it is asked above and counted here.
    macro_rules! times {
        ($($field:ident),* $(,)?) => {{
            let On { $($field),* } = &script.on;
            vec![$((stringify!($field), $field.times())),*]
        }};
    }
    let mut asked = times!(
        close,
        set_network,
        subscribe,
        status,
        last_undo,
        can_undo,
        sidebar,
        folders,
        folder_entries,
        tags,
        move_choices,
        item_for_address,
        settings,
        list,
        rows,
        item,
        search,
        search_page,
        text,
        image,
        download_again,
        save_url,
        upload,
        move_to,
        set_liked,
        add_tag,
        remove_tag,
        delete,
        record_progress,
        create_folder,
        rename_folder,
        delete_folder,
        reorder_folders,
        create_tag,
        rename_tag,
        undo,
        undo_last,
        connect,
        replace_account,
        disconnect,
        finish_disconnect,
        set_sync,
        answer_unsynced,
        set_sync_interval,
        sync_now,
    );
    asked.retain(|(_, times)| *times != 1);
    assert_eq!(asked, [], "asked once each, but these were not");
    assert_eq!(script.on.set_network.last_asked(), Some(Network::Offline));
    assert_eq!(
        script.on.replace_account.last_asked(),
        Some(QuestionAsked {
            username: Some("ana".to_owned()),
            articles: 2,
            changes: 1,
        })
    );
    assert_eq!(
        script.on.connect.last_asked(),
        Some(Secret::new("a-fake-token"))
    );
    assert_eq!(
        script.on.save_url.last_asked(),
        Some((address(), SaveTo::Synced))
    );
}

#[test]
fn an_answer_that_is_scripted_goes_to_the_next_ask_and_then_the_core_answers() {
    let (fixture, core, script) = door();
    let scripted = Settings {
        sync_interval: SyncInterval::Day,
    };
    script.on.settings.answer(scripted);
    assert_eq!(answered(&fixture, core.settings()), Ok(scripted));
    let real = answered(&fixture, core.settings()).expect("the core's settings");
    assert_ne!(real, scripted);
    assert_eq!(script.on.settings.times(), 2);
}

#[test]
fn a_failure_that_is_scripted_is_what_the_screen_gets() {
    let (fixture, core, script) = door();
    script.on.save_url.fail(FacadeError::Offline);
    assert_eq!(
        answered(&fixture, core.save_url(address(), SaveTo::Synced)),
        Err(FacadeError::Offline)
    );
}

#[test]
fn a_rule_answers_every_ask_until_it_is_taken_away_and_queued_answers_come_first() {
    let (fixture, core, script) = door();
    script.on.tags.answer_with(|_| Err(FacadeError::Offline));
    script.on.tags.answer(Vec::new());
    assert_eq!(
        answered(&fixture, core.tags("a".to_owned(), 5)),
        Ok(Vec::new())
    );
    assert!(answered(&fixture, core.tags("b".to_owned(), 6)).is_err());
    assert!(answered(&fixture, core.tags("c".to_owned(), 7)).is_err());
    script.on.tags.unscript();
    assert!(answered(&fixture, core.tags("d".to_owned(), 8)).is_ok());
    assert_eq!(script.on.tags.times(), 4);
    assert_eq!(script.on.tags.last_asked(), Some(("d".to_owned(), 8)));
}

#[test]
fn unscripting_takes_back_the_answers_the_rule_and_the_gate_but_not_what_was_asked() {
    let (fixture, core, script) = door();
    let real = answered(&fixture, core.settings()).expect("the core's settings");
    let scripted = Settings {
        sync_interval: SyncInterval::Day,
    };
    assert_ne!(real, scripted);

    script.on.settings.answer(scripted);
    script.on.settings.answer_with(move |()| Ok(scripted));
    let gate = script.on.settings.hold();
    script.on.settings.unscript();
    assert_eq!(answered(&fixture, core.settings()), Ok(real));
    assert_eq!((gate.arrived(), gate.waiting()), (0, 0));
    assert_eq!(script.on.settings.times(), 2);
}

#[test]
fn a_method_that_answers_at_once_takes_answers_and_a_rule_too() {
    let (_fixture, core, script) = door();
    let an_id = script.entry(UndoKind::Like(true));
    script.forget(an_id);
    script.on.can_undo.answer(true);
    script.on.can_undo.answer_with(move |id| *id == an_id);
    assert!(core.can_undo(an_id));
    assert!(core.can_undo(an_id));
    script.on.can_undo.unscript();
    assert!(!core.can_undo(an_id));
    assert_eq!(script.on.can_undo.times(), 3);

    script.on.status.answer(Status::nothing());
    assert_eq!(core.status(), Status::nothing());
}

#[test]
fn an_ask_that_is_held_waits_until_the_test_answers_it() {
    let (fixture, core, script) = door();
    let gate = script.on.connect.hold();
    let mut attempt = core.connect(Secret::new("a-fake-token"));
    // It waits: nothing came, however long we wait.
    let waited = fixture.run(async { timeout(Duration::from_millis(100), &mut attempt).await });
    assert!(waited.is_err(), "it answered before it was released");
    assert_eq!((gate.arrived(), gate.waiting(), gate.dropped()), (1, 1, 0));

    assert!(gate.answer(Connection::Connected { unsynced: None }));
    assert!(matches!(
        answered(&fixture, attempt),
        Ok(Connection::Connected { unsynced: None })
    ));
    assert_eq!((gate.arrived(), gate.waiting(), gate.dropped()), (1, 0, 0));
}

#[test]
fn the_asks_that_are_held_are_answered_in_the_order_they_came() {
    let (fixture, core, script) = door();
    let gate = script.on.set_sync.hold();
    let first = core.set_sync(true);
    let second = core.set_sync(false);
    assert_eq!(gate.waiting(), 2);
    assert!(gate.answer(unsynced(vec![ItemId(1)])));
    assert!(gate.fail(FacadeError::Offline));
    assert_eq!(answered(&fixture, first), Ok(unsynced(vec![ItemId(1)])));
    assert_eq!(answered(&fixture, second), Err(FacadeError::Offline));
    assert!(!gate.answer(None), "nobody is left to answer");
}

#[test]
fn an_attempt_that_is_dropped_before_its_answer_is_seen_dropped() {
    let (_fixture, core, script) = door();
    let gate = script.on.sidebar.hold();
    let attempt = core.sidebar(5, None);
    assert_eq!((gate.waiting(), gate.dropped()), (1, 0));
    drop(attempt);
    wait_for("the attempt to be seen dropped", || gate.dropped() == 1);
    assert_eq!(gate.waiting(), 0);
    // The answer that comes after the screen left finds nobody.
    let late = lectern_core::facade::row::Sidebar {
        inbox: 0,
        favorites: 0,
        archive: 0,
        folders: Vec::new(),
        tags: Vec::new(),
        tags_total: 0,
        open_tag: None,
    };
    assert!(!gate.answer(late));
    assert_eq!(gate.dropped(), 1);
}

#[test]
fn a_task_that_is_dropped_still_gets_its_answer() {
    // A command runs on whatever happens to its handle.
    let (fixture, core, script) = door();
    let gate = script.on.sync_now.hold();
    drop(core.sync_now());
    fixture.run(async { sleep(Duration::from_millis(50)).await });
    assert_eq!((gate.waiting(), gate.dropped()), (1, 0));
    assert!(gate.answer(()));
}

#[test]
fn an_opened_gate_lets_the_next_ask_through_and_keeps_the_ones_that_wait() {
    let (fixture, core, script) = door();
    let gate = script.on.set_sync_interval.hold();
    let waiting = core.set_sync_interval(SyncInterval::Hour);
    gate.open();
    let through = core.set_sync_interval(SyncInterval::Day);
    // The core answers it (or says it has not written it): it did not wait.
    let _ = answered(&fixture, through);
    assert_eq!(gate.waiting(), 1);
    assert!(gate.answer(()));
    assert_eq!(answered(&fixture, waiting), Ok(()));
    assert_eq!(script.on.set_sync_interval.times(), 2);
}

#[test]
fn the_short_forms_of_the_first_scripted_door_still_work() {
    let (fixture, core, script) = door();
    // The world serves the list, and what was asked is written in both forms.
    let page = fixture
        .run(core.list(View::Inbox, None, 2))
        .expect("a page");
    assert_eq!(page.rows.len(), 2);
    assert!(page.next.is_some());
    assert_eq!(script.on.list.last_asked(), Some((View::Inbox, None, 2)));

    let id = fixture
        .run(core.move_to(ItemId(3), Destination::Archive))
        .expect("moved")
        .expect("an undo");
    assert_eq!(
        *script.moved.lock().expect("a lock"),
        [(ItemId(3), Destination::Archive)]
    );
    assert_eq!(
        script.on.move_to.asked(),
        [(ItemId(3), Destination::Archive)]
    );
    assert!(core.can_undo(id));
    assert_eq!(core.last_undo(), Some(UndoKind::Move(Destination::Archive)));

    core.sync_now().detach();
    assert_eq!(*script.syncs.lock().expect("a lock"), 1);
    assert_eq!(script.on.sync_now.times(), 1);
}

#[test]
fn a_scripted_answer_wins_over_the_world_and_over_the_hooks() {
    let (fixture, core, script) = door();
    *script.list.lock().expect("a lock") = Some(Box::new(|_, _, _| Err(FacadeError::Offline)));
    assert_eq!(
        answered(&fixture, core.list(View::Inbox, None, 2)),
        Err(FacadeError::Offline)
    );
    script.on.list.answer(lectern_core::facade::row::Page {
        rows: Vec::new(),
        next: None,
    });
    assert_eq!(
        fixture
            .run(core.list(View::Inbox, None, 2))
            .map(|page| page.rows.len()),
        Ok(0)
    );
    let saved = Saved::Already {
        item: ItemId(1),
        place: fixture.rows()[0].placed(),
    };
    script.on.save_url.answer(saved.clone());
    assert_eq!(
        answered(&fixture, core.save_url(address(), SaveTo::Synced)),
        Ok(saved)
    );
}
