// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The place of reading, in the core. Written by TAR-094
//! (`library/place.rs` has the SQL, over the columns that `0001_initial.sql`
//! already has; this file runs it and says what changed). The promises are in
//! [`ReaderDoor`](super::ReaderDoor).
//!
//! `Core::record_progress` of `items.rs` is what a place is saved with today
//! (the outbox, `Articles::Changed`); these commands follow it, with the rule
//! of the end of an article, and then publish
//! [`Event::ReadingPlaceSaved`](crate::facade::Event::ReadingPlaceSaved).
//! The time of a place is the clock's, or one second after the stored one
//! when the clock is not later: a place that Instapaper holds with a later
//! time would win the next pull and bring the old page back.

use jiff::Timestamp;
use rusqlite::Transaction;

use crate::facade::app::Core;
use crate::facade::events::Event;
use crate::facade::input::later_than;
use crate::facade::task::{Attempt, Task};
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::types::ItemId;
use crate::library::{items, place, LibraryError};
use crate::reader::progress::ReadingPlace;
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn reading_place(&self, item: ItemId) -> Attempt<Option<ReadingPlace>> {
        self.read(move |connection| place::get(connection, item))
    }

    pub(super) fn save_reading_place(&self, item: ItemId, reading: ReadingPlace) -> Task<()> {
        self.write_place(item, move |transaction, at| {
            place::save(transaction, item, reading, at)
        })
    }

    pub(super) fn finish_reading(&self, item: ItemId) -> Task<()> {
        self.write_place(item, move |transaction, at| {
            place::finish(transaction, item, at)
        })
    }

    /// A command on the place of `item`: `write` runs in the transaction, with
    /// the time of the place. The screens are told what changed, and the engine
    /// only when something goes to the outbox.
    fn write_place(
        &self,
        item: ItemId,
        write: impl FnOnce(&Transaction<'_>, Timestamp) -> Result<(), LibraryError> + Send + 'static,
    ) -> Task<()> {
        self.command(
            move |transaction, now| {
                let before = items::get(transaction, item)?;
                let at = later_than(before.progress.map(|progress| progress.timestamp), now);
                write(transaction, at)?;
                let after = items::get(transaction, item)?;
                Ok((
                    (before.progress, before.seen) != (after.progress, after.seen),
                    before.progress != after.progress,
                ))
            },
            move |core, (changed, queued)| {
                if changed {
                    core.publish_changed(vec![item]);
                }
                if queued {
                    core.queued();
                }
                core.publish(Event::ReadingPlaceSaved { item });
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jiff::Timestamp;

    use super::*;
    use crate::facade::events::{Articles, Events, SyncEvent};
    use crate::facade::items::support::{drained, World, START};
    use crate::facade::FacadeError;
    use crate::instapaper::fake::{Endpoint, NewBookmark};
    use crate::instapaper::types::{self as remote, BookmarkId};
    use crate::instapaper::{ApiError, BookmarksApi};
    use crate::library::types::Residence;
    use crate::reader::progress::{KeyAtEnd, ReadingSession, Save, View, FINISH_AFTER, SEEN_CAP};

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).expect("a time")
    }

    fn reading(place: f64, seen: f64) -> ReadingPlace {
        ReadingPlace::new(place, seen).expect("a place")
    }

    fn changed(item: ItemId) -> Event {
        Event::Articles(Articles::Changed { items: vec![item] })
    }

    /// Waits for the end of the next cycle.
    async fn ended(events: &mut Events) {
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), events.next())
                .await
                .expect("a cycle ends")
                .expect("the core is open");
            if matches!(event, Event::Sync(SyncEvent::Ended(_))) {
                return;
            }
        }
    }

    /// One cycle of the sync: what waits is sent, then what is new is pulled.
    async fn sync(world: &World) {
        let mut events = world.events().await;
        world.core.sync_now().await.expect("asked");
        ended(&mut events).await;
    }

    /// An account with one article on Instapaper that the phone had read to
    /// `phone`, a place and its time, and that the library has pulled.
    async fn begin(phone: Option<(f64, i64)>) -> (World, ItemId, BookmarkId) {
        let world = World::connected_online().await;
        let mut seed = NewBookmark::url("https://example.org/a");
        if let Some((place, second)) = phone {
            seed = seed.progress(place, at(second));
        }
        let bookmark = world.fake.add_bookmark(seed);
        sync(&world).await;
        let item = world
            .sql(move |c| {
                Ok(c.query_row(
                    "SELECT id FROM items WHERE remote_id = ?1",
                    [bookmark],
                    |row| row.get::<_, ItemId>(0),
                )?)
            })
            .await;
        (world, item, bookmark)
    }

    /// The phone reads: its app tells Instapaper, with its own time.
    async fn phone_reads(world: &World, bookmark: BookmarkId, place: f64, second: i64) {
        let request = remote::UpdateRequest {
            progress: Some(remote::Progress {
                percentage: place,
                timestamp: at(second),
            }),
            ..remote::UpdateRequest::default()
        };
        world
            .fake
            .other_app()
            .update_bookmark(bookmark, &request)
            .await
            .expect("the phone is heard");
    }

    /// What Instapaper holds: the place and its time.
    fn server(world: &World, bookmark: BookmarkId) -> (f64, i64) {
        let progress = world.fake.bookmark(bookmark).expect("a bookmark").progress;
        (progress.percentage, progress.timestamp.as_second())
    }

    async fn held(world: &World, item: ItemId) -> Option<ReadingPlace> {
        world.core.reading_place(item).await.expect("read")
    }

    /// The columns of the place, as the library stores them.
    async fn columns(world: &World, item: ItemId) -> (Option<f64>, Option<i64>, Option<f64>) {
        world
            .sql(move |c| {
                let item = items::get(c, item)?;
                Ok((
                    item.progress.map(|progress| progress.percentage),
                    item.progress.map(|progress| progress.timestamp.as_second()),
                    item.seen,
                ))
            })
            .await
    }

    async fn waiting(world: &World) -> Vec<String> {
        world
            .sql(|c| {
                Ok(c.prepare("SELECT action FROM outbox ORDER BY id")?
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await
    }

    async fn save(world: &World, item: ItemId, place: f64, seen: f64) {
        world
            .core
            .save_reading_place(item, reading(place, seen))
            .await
            .expect("saved");
    }

    const SERVER_FAILS: ApiError = ApiError::Server {
        status: 500,
        retry_after: None,
    };

    // --- The orders (see plans/TAR-094.md) ---------------------------------------

    // 1. Saved here, then an older answer comes.

    #[tokio::test]
    async fn a_place_saved_here_is_not_taken_back_by_an_older_answer() {
        let (world, item, bookmark) = begin(Some((0.2, START - 100))).await;
        assert_eq!(held(&world, item).await, Some(reading(0.2, 0.2)));
        save(&world, item, 0.5, 0.6).await;
        // The push fails, and the pull of the cycle answers with the old place.
        world
            .fake
            .fail_next_on(Endpoint::UpdateBookmark, SERVER_FAILS);
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (0.2, START - 100));
        assert_eq!(held(&world, item).await, Some(reading(0.5, 0.6)));
        assert_eq!(columns(&world, item).await.1, Some(START));
        assert_eq!(waiting(&world).await, ["progress"], "it waits to be sent");
        // The next cycle sends it, and the phone gets it.
        world.tick(3_600);
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (0.5, START));
        assert_eq!(held(&world, item).await, Some(reading(0.5, 0.6)));
        assert_eq!(waiting(&world).await, Vec::<String>::new());
    }

    // 2. Saved here, then a newer place comes from the phone.

    #[tokio::test]
    async fn a_newer_place_from_the_phone_wins_over_the_one_saved_here() {
        let (world, item, bookmark) = begin(None).await;
        save(&world, item, 0.5, 0.6).await;
        phone_reads(&world, bookmark, 0.9, START + 500).await;
        sync(&world).await;
        // The phone read after: it is where the reader is, and it was seen.
        assert_eq!(held(&world, item).await, Some(reading(0.9, 0.9)));
        assert_eq!(server(&world, bookmark), (0.9, START + 500));
        assert_eq!(waiting(&world).await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_newer_place_of_the_phone_that_is_behind_leaves_what_was_seen_here() {
        let (world, item, bookmark) = begin(None).await;
        save(&world, item, 0.5, 0.6).await;
        phone_reads(&world, bookmark, 0.2, START + 500).await;
        sync(&world).await;
        assert_eq!(held(&world, item).await, Some(reading(0.2, 0.6)));
        assert_eq!(server(&world, bookmark), (0.2, START + 500));
    }

    #[tokio::test]
    async fn an_older_place_of_the_phone_changes_nothing_here_and_there() {
        let (world, item, bookmark) = begin(None).await;
        world.tick(1_000);
        save(&world, item, 0.5, 0.6).await;
        phone_reads(&world, bookmark, 0.9, START + 10).await;
        sync(&world).await;
        assert_eq!(held(&world, item).await, Some(reading(0.5, 0.6)));
        assert_eq!(server(&world, bookmark), (0.5, START + 1_000));
    }

    // 3. A newer place comes from the phone while the article is open here.

    #[tokio::test]
    async fn a_place_from_the_phone_while_the_article_is_open_is_not_sent_back_by_the_page() {
        let (world, item, bookmark) = begin(None).await;
        let time = std::rc::Rc::new(std::cell::Cell::new(Duration::ZERO));
        let clock = std::rc::Rc::clone(&time);
        save(&world, item, 0.3, 0.4).await;
        sync(&world).await;
        let mut session = ReadingSession::open(move || clock.get(), held(&world, item).await);
        // The phone reads on, with the article open here.
        phone_reads(&world, bookmark, 0.8, START + 500).await;
        sync(&world).await;
        assert_eq!(held(&world, item).await, Some(reading(0.8, 0.8)));
        // The page is told, as it is by the change of the article. It does not
        // move, and a view that it settles on again is no gesture and no news.
        assert_eq!(
            session.adopt(held(&world, item).await),
            Some(reading(0.8, 0.8))
        );
        assert_eq!(session.resume_at(), 0.8);
        let view = View::new(0.3, 0.4, false).expect("a view");
        assert_eq!(session.shown(view), None);
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (0.8, START + 500));
        assert_eq!(held(&world, item).await, Some(reading(0.8, 0.8)));
    }

    #[tokio::test]
    async fn the_first_move_here_after_the_phone_is_the_readers_latest_and_wins() {
        let (world, item, bookmark) = begin(None).await;
        phone_reads(&world, bookmark, 0.8, START + 500).await;
        sync(&world).await;
        let mut session = ReadingSession::open(|| Duration::ZERO, held(&world, item).await);
        let view = View::new(0.31, 0.41, false).expect("a view");
        let Some(Save::Place(moved)) = session.moved(view) else {
            panic!("a move saves");
        };
        world
            .core
            .save_reading_place(item, moved)
            .await
            .expect("saved");
        // Later than the phone's, whatever the clock here says.
        assert_eq!(columns(&world, item).await.1, Some(START + 501));
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (0.31, START + 501));
        assert_eq!(held(&world, item).await, Some(reading(0.31, 0.41)));
    }

    // 4. Finished here, begun again there; finished there, begun here.

    #[tokio::test]
    async fn an_article_finished_here_and_begun_again_on_the_phone_is_begun_again_here() {
        let (world, item, bookmark) = begin(None).await;
        world.core.finish_reading(item).await.expect("finished");
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (1.0, START));
        assert_eq!(held(&world, item).await, Some(ReadingPlace::FINISHED));
        phone_reads(&world, bookmark, 0.1, START + 500).await;
        sync(&world).await;
        let now = held(&world, item).await.expect("a place");
        assert_eq!(now, reading(0.1, 0.1));
        assert!(!now.finished());
    }

    #[tokio::test]
    async fn an_article_finished_here_stays_finished_against_an_older_begin_on_the_phone() {
        let (world, item, bookmark) = begin(None).await;
        phone_reads(&world, bookmark, 0.1, START - 50).await;
        world.core.finish_reading(item).await.expect("finished");
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (1.0, START));
        assert_eq!(held(&world, item).await, Some(ReadingPlace::FINISHED));
    }

    #[tokio::test]
    async fn an_article_finished_on_the_phone_after_a_place_here_is_finished_here() {
        let (world, item, bookmark) = begin(None).await;
        save(&world, item, 0.3, 0.4).await;
        phone_reads(&world, bookmark, 1.0, START + 500).await;
        sync(&world).await;
        let now = held(&world, item).await.expect("a place");
        assert_eq!(now, ReadingPlace::FINISHED);
        assert!(now.finished());
    }

    // 5. Finished here, then a place that is late; finished, then back.

    #[tokio::test]
    async fn finished_here_a_place_saved_late_by_the_same_screen_does_not_undo_it() {
        let (world, item, bookmark) = begin(None).await;
        save(&world, item, 0.9, SEEN_CAP).await;
        world.core.finish_reading(item).await.expect("finished");
        let mut events = world.events().await;
        let before = columns(&world, item).await;
        let rows = waiting(&world).await;
        // The save of the last gesture, which the page had not sent yet.
        save(&world, item, 0.92, SEEN_CAP).await;
        save(&world, item, 0.93, 1.0).await;
        assert_eq!(columns(&world, item).await, before);
        assert_eq!(held(&world, item).await, Some(ReadingPlace::FINISHED));
        assert_eq!(waiting(&world).await, rows);
        // It is told that the saves are done, and that nothing changed.
        assert_eq!(
            drained(&mut events).await,
            [
                Event::ReadingPlaceSaved { item },
                Event::ReadingPlaceSaved { item }
            ]
        );
        sync(&world).await;
        // The save before it and the end came in the same second.
        assert_eq!(server(&world, bookmark), (1.0, START + 1));
    }

    #[tokio::test]
    async fn finished_and_then_back_into_the_text_the_lower_place_is_what_goes() {
        let (world, item, bookmark) = begin(None).await;
        world.core.finish_reading(item).await.expect("finished");
        sync(&world).await;
        world.tick(30);
        save(&world, item, 0.5, 0.6).await;
        let now = held(&world, item).await.expect("a place");
        assert_eq!(now, reading(0.5, 0.6));
        assert!(!now.finished());
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (0.5, START + 30));
        // Reading on to the end again does not finish it by itself.
        save(&world, item, 0.9, 1.0).await;
        assert_eq!(held(&world, item).await, Some(reading(0.9, SEEN_CAP)));
        world.tick(30);
        sync(&world).await;
        // After the place of START + 30: a second later.
        assert_eq!(server(&world, bookmark), (0.9, START + 31));
    }

    #[tokio::test]
    async fn a_save_never_finishes_by_itself_and_instapaper_never_hears_of_a_1() {
        let (world, item, bookmark) = begin(None).await;
        save(&world, item, 0.97, 1.0).await;
        sync(&world).await;
        let now = held(&world, item).await.expect("a place");
        assert_eq!(now, reading(0.97, SEEN_CAP));
        assert!(!now.finished());
        assert_eq!(server(&world, bookmark), (0.97, START));
        // The end, said by the one who knows it, does.
        world.tick(10);
        world.core.finish_reading(item).await.expect("finished");
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (1.0, START + 10));
    }

    // 6. Offline for a while, and then both.

    /// With the switch off, what the reader does waits; what the phone does
    /// goes to Instapaper; and the switch goes on.
    async fn offline_then_both(phone: Option<(f64, i64)>) -> (World, ItemId, BookmarkId) {
        let (world, item, bookmark) = begin(None).await;
        world.core.set_sync(false).await.expect("switched off");
        for (place, seen) in [(0.1, 0.2), (0.4, 0.5), (0.7, 0.75)] {
            world.tick(10);
            save(&world, item, place, seen).await;
        }
        assert_eq!(waiting(&world).await, ["progress"], "the last one only");
        if let Some((place, second)) = phone {
            phone_reads(&world, bookmark, place, second).await;
        }
        let mut events = world.events().await;
        world.core.set_sync(true).await.expect("switched on");
        ended(&mut events).await;
        (world, item, bookmark)
    }

    #[tokio::test]
    async fn offline_for_a_while_the_last_place_goes_when_the_phone_was_older() {
        // The phone read after the first save, and before the last.
        let (world, item, bookmark) = offline_then_both(Some((0.95, START + 15))).await;
        assert_eq!(server(&world, bookmark), (0.7, START + 30));
        assert_eq!(held(&world, item).await, Some(reading(0.7, 0.75)));
        assert_eq!(waiting(&world).await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn offline_for_a_while_the_phone_wins_when_it_read_last() {
        let (world, item, bookmark) = offline_then_both(Some((0.95, START + 500))).await;
        assert_eq!(server(&world, bookmark), (0.95, START + 500));
        assert_eq!(held(&world, item).await, Some(reading(0.95, 0.95)));
        assert_eq!(waiting(&world).await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn offline_for_a_while_alone_the_last_place_goes_once() {
        let (world, item, bookmark) = offline_then_both(None).await;
        assert_eq!(server(&world, bookmark), (0.7, START + 30));
        assert_eq!(held(&world, item).await, Some(reading(0.7, 0.75)));
        assert_eq!(world.fake.calls_to(Endpoint::UpdateBookmark).len(), 1);
    }

    #[tokio::test]
    async fn offline_for_a_while_a_finish_is_sent_as_a_1_and_a_phone_that_began_again_later_wins() {
        let (world, item, bookmark) = begin(None).await;
        world.core.set_sync(false).await.expect("switched off");
        world.tick(10);
        save(&world, item, 0.9, SEEN_CAP).await;
        world.tick(10);
        world.core.finish_reading(item).await.expect("finished");
        phone_reads(&world, bookmark, 0.05, START + 500).await;
        let mut events = world.events().await;
        world.core.set_sync(true).await.expect("switched on");
        ended(&mut events).await;
        assert_eq!(server(&world, bookmark), (0.05, START + 500));
        let now = held(&world, item).await.expect("a place");
        assert_eq!(now, reading(0.05, 0.05));
        assert!(!now.finished());
    }

    // 7. What is not sent.

    #[tokio::test]
    async fn what_was_seen_alone_is_saved_here_and_sends_nothing() {
        let (world, item, bookmark) = begin(None).await;
        save(&world, item, 0.3, 0.4).await;
        sync(&world).await;
        let sent = world.fake.calls_to(Endpoint::UpdateBookmark).len();
        assert_eq!(server(&world, bookmark), (0.3, START));
        world.tick(30);
        save(&world, item, 0.3, 0.5).await;
        assert_eq!(waiting(&world).await, Vec::<String>::new());
        assert_eq!(held(&world, item).await, Some(reading(0.3, 0.5)));
        assert_eq!(columns(&world, item).await.1, Some(START), "the same time");
        sync(&world).await;
        assert_eq!(world.fake.calls_to(Endpoint::UpdateBookmark).len(), sent);
        assert_eq!(server(&world, bookmark), (0.3, START));
    }

    #[tokio::test]
    async fn the_engine_is_told_what_waits_when_a_place_goes_to_the_queue_and_not_when_it_does_not()
    {
        let (world, item, _) = begin(None).await;
        assert_eq!(world.waiting_told().await, (0, 0));
        save(&world, item, 0.3, 0.4).await;
        assert_eq!(world.waiting_told().await, (1, 1));
        // What was seen alone adds nothing to the queue, and the end is the
        // same row as the place.
        save(&world, item, 0.3, 0.5).await;
        assert_eq!(world.waiting_told().await, (1, 1));
        world.core.finish_reading(item).await.expect("finished");
        assert_eq!(world.waiting_told().await, (1, 1));
    }

    #[tokio::test]
    async fn the_phones_place_is_not_taken_by_a_save_of_what_the_library_holds() {
        let (world, item, bookmark) = begin(None).await;
        save(&world, item, 0.3, 0.4).await;
        phone_reads(&world, bookmark, 0.8, START + 500).await;
        sync(&world).await;
        world.tick(30);
        // The page settles on what it had, which is not what the library
        // holds now: that is the reader's, and it is theirs to send. But a
        // save of what is held is nothing.
        save(&world, item, 0.8, 0.8).await;
        assert_eq!(
            columns(&world, item).await,
            (Some(0.8), Some(START + 500), Some(0.8))
        );
        assert_eq!(waiting(&world).await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_place_of_an_article_only_here_is_kept_and_never_queued() {
        let world = World::connected().await;
        let item = world.article(Residence::Local, 100).await;
        save(&world, item, 0.3, 0.4).await;
        world.core.finish_reading(item).await.expect("finished");
        assert_eq!(held(&world, item).await, Some(ReadingPlace::FINISHED));
        assert_eq!(waiting(&world).await, Vec::<String>::new());
        assert_eq!(world.fake.calls(), []);
    }

    #[tokio::test]
    async fn a_place_from_the_phone_with_a_clock_ahead_of_this_one_is_still_beaten_by_a_later_move()
    {
        let (world, item, bookmark) = begin(Some((0.8, START + 10_000))).await;
        save(&world, item, 0.3, 0.4).await;
        assert_eq!(columns(&world, item).await.1, Some(START + 10_001));
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (0.3, START + 10_001));
    }

    #[tokio::test]
    async fn marking_as_unread_sends_a_progress_of_0() {
        let (world, item, bookmark) = begin(None).await;
        world.core.finish_reading(item).await.expect("finished");
        sync(&world).await;
        world.tick(30);
        let mut session = ReadingSession::open(|| Duration::ZERO, held(&world, item).await);
        let Some(Save::Place(unread)) = session.mark_unread() else {
            panic!("it is a place to save");
        };
        world
            .core
            .save_reading_place(item, unread)
            .await
            .expect("saved");
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (0.0, START + 30));
        assert_eq!(held(&world, item).await, Some(ReadingPlace::UNREAD));
    }

    // --- What the screens are told ------------------------------------------------------

    #[tokio::test]
    async fn the_screens_are_told_that_the_article_changed_and_then_that_the_place_was_saved() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let mut events = world.events().await;
        save(&world, item, 0.3, 0.4).await;
        assert_eq!(
            drained(&mut events).await,
            [changed(item), Event::ReadingPlaceSaved { item }]
        );
        // What was held is no change, and the save is done all the same.
        save(&world, item, 0.3, 0.4).await;
        assert_eq!(
            drained(&mut events).await,
            [Event::ReadingPlaceSaved { item }]
        );
        world.core.finish_reading(item).await.expect("finished");
        assert_eq!(
            drained(&mut events).await,
            [changed(item), Event::ReadingPlaceSaved { item }]
        );
    }

    #[tokio::test]
    async fn an_article_that_is_not_there_is_not_found_and_nothing_is_said() {
        let world = World::new().await;
        let mut events = world.events().await;
        let not_found = Err(FacadeError::Library(LibraryError::NotFound));
        assert_eq!(world.core.reading_place(ItemId(404)).await, not_found);
        assert_eq!(
            world
                .core
                .save_reading_place(ItemId(404), reading(0.3, 0.4))
                .await,
            not_found.clone().map(|_: Option<ReadingPlace>| ())
        );
        assert_eq!(
            world.core.finish_reading(ItemId(404)).await,
            not_found.map(|_: Option<ReadingPlace>| ())
        );
        assert_eq!(drained(&mut events).await, []);
    }

    #[tokio::test]
    async fn an_article_that_was_never_opened_has_no_place() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        assert_eq!(held(&world, item).await, None);
    }

    // --- The page and the core, together -------------------------------------------------

    #[tokio::test]
    async fn a_reader_who_reads_to_the_end_and_stays_five_seconds_finishes_the_article() {
        let (world, item, bookmark) = begin(None).await;
        let time = std::rc::Rc::new(std::cell::Cell::new(Duration::ZERO));
        let clock = std::rc::Rc::clone(&time);
        let mut session = ReadingSession::open(move || clock.get(), held(&world, item).await);
        // The page lands on the end after a gesture, and the clock runs.
        let end = View::new(0.92, 1.0, true).expect("a view");
        let Some(Save::Place(first)) = session.moved(end) else {
            panic!("a move saves");
        };
        world
            .core
            .save_reading_place(item, first)
            .await
            .expect("saved");
        assert_eq!(held(&world, item).await, Some(reading(0.92, SEEN_CAP)));
        time.set(FINISH_AFTER);
        assert_eq!(session.tick(), Some(Save::Finished));
        world.core.finish_reading(item).await.expect("finished");
        // A late save of the same screen, and the key at the end.
        world
            .core
            .save_reading_place(item, first)
            .await
            .expect("saved");
        assert_eq!(session.key_at_end(false), KeyAtEnd::Swallowed(None));
        sync(&world).await;
        assert_eq!(server(&world, bookmark), (1.0, START + 1));
        assert_eq!(held(&world, item).await, Some(ReadingPlace::FINISHED));
    }
}
