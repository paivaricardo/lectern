// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The undo of a move, a like or a tag, against a fake Instapaper that another
//! device (the phone) changes: what the push sends after the undo, and what the
//! two sides hold at the end.
//!
//! The library is the core's own, the commands and the undo are the core's, and
//! the push and the pull are the real ones, called by hand: the engine is silent
//! while the core is offline.

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::input::Destination;
use super::items::support::World;
use super::undo::UndoOutcome;
use crate::instapaper::fake::{Endpoint, FakeInstapaper, NewBookmark, Step};
use crate::instapaper::types::{
    Bookmark, BookmarkId, FolderId as RemoteFolderId, MoveTarget, TagIdRef, TagRef, TagsRequest,
    UserId,
};
use crate::instapaper::{ApiError, BookmarksApi};
use crate::library::types::{FolderId, Item, ItemId};
use crate::library::{folders, items, tags};
use crate::net::RequestFailure;
use crate::sync::{outbox, pull};

const PAGE: &str = "https://example.org/a-page";

/// A core with an account, a bookmark and a folder of the fake, and one pull
/// done: the library has the article.
struct Rig {
    world: World,
    account: UserId,
    bookmark: BookmarkId,
    folder: RemoteFolderId,
    item: ItemId,
}

impl Rig {
    async fn new(seed: NewBookmark) -> Self {
        let world = World::connected().await;
        // One clock for both sides.
        world
            .clock
            .store(world.fake.now().as_second(), Ordering::SeqCst);
        let account = world.fake.user().id;
        world
            .sql(move |c| {
                c.execute("UPDATE sync_state SET account_id = ?1", [account])?;
                Ok(())
            })
            .await;
        let folder = world.fake.add_folder("Work");
        let bookmark = world.fake.add_bookmark(seed);
        let mut rig = Self {
            world,
            account,
            bookmark,
            folder,
            item: ItemId(0),
        };
        rig.advance(60);
        rig.pull().await;
        rig.item = rig
            .world
            .sql(move |c| {
                Ok(items::find_by_remote_id(c, bookmark)?
                    .expect("the pull brought the article")
                    .id)
            })
            .await;
        rig.advance(60);
        rig.world.fake.clear_calls();
        rig
    }

    fn advance(&self, seconds: u64) {
        self.world
            .tick(i64::try_from(seconds).expect("a few seconds"));
        self.world.fake.advance(Duration::from_secs(seconds));
    }

    /// Another device.
    fn phone(&self) -> FakeInstapaper {
        self.world.fake.other_app()
    }

    async fn pull(&self) {
        let library = self.world.core.library().expect("a library");
        let fake = self.world.fake.clone();
        pull::pull(&library, &fake, self.account, || fake.now(), |_| {})
            .await
            .expect("a pull");
    }

    async fn push(&self) {
        let library = self.world.core.library().expect("a library");
        let fake = self.world.fake.clone();
        let pushed = outbox::push(&library, &fake, self.account, || fake.now(), |_| {})
            .await
            .expect("a push");
        assert_eq!(pushed.stopped, None);
    }

    /// The requests that change something on Instapaper, since the last time.
    fn writes(&self) -> Vec<Endpoint> {
        let calls = self.world.fake.calls();
        self.world.fake.clear_calls();
        calls
            .iter()
            .map(crate::instapaper::fake::Call::endpoint)
            .filter(|endpoint| {
                !matches!(
                    endpoint,
                    Endpoint::Me
                        | Endpoint::ListBookmarks
                        | Endpoint::SyncBookmarks
                        | Endpoint::ListFolders
                        | Endpoint::ListTags
                        | Endpoint::ListHighlights
                        | Endpoint::ParseBookmark
                )
            })
            .collect()
    }

    async fn here(&self) -> Item {
        let item = self.item;
        self.world.sql(move |c| items::get(c, item)).await
    }

    async fn tags_here(&self) -> Vec<String> {
        let item = self.item;
        let mut names = self
            .world
            .sql(move |c| {
                Ok(tags::of_item(c, item)?
                    .into_iter()
                    .map(|tag| tag.name)
                    .collect::<Vec<_>>())
            })
            .await;
        names.sort();
        names
    }

    fn there(&self) -> Bookmark {
        self.world
            .fake
            .bookmark(self.bookmark)
            .expect("the bookmark is there")
    }

    fn tags_there(&self) -> Vec<String> {
        let mut names: Vec<String> = self.there().tags.into_iter().map(|tag| tag.name).collect();
        names.sort();
        names
    }

    /// The library's folder that is the fake's.
    async fn work(&self) -> FolderId {
        let remote = self.folder;
        self.world
            .sql(move |c| {
                Ok(folders::list(c)?
                    .into_iter()
                    .find(|folder| folder.remote_id == Some(remote))
                    .expect("the pull brought the folder")
                    .id)
            })
            .await
    }

    /// Pushes and pulls until the queue is empty, and the two sides say the same.
    async fn settle(&self) {
        for _ in 0..10 {
            self.advance(7 * 3600);
            self.push().await;
            self.advance(5);
            self.pull().await;
            let waiting = self.world.sql(crate::sync::account::waiting).await;
            if waiting == 0 {
                break;
            }
        }
        let here = self.here().await;
        let there = self.there();
        assert_eq!(here.liked, there.liked, "the like");
        assert_eq!(here.archived, there.archived, "the archive");
        let work = self.work().await;
        let folder = here.folder_id.map(|id| id == work);
        assert_eq!(
            folder.unwrap_or(false),
            there.folder_id == Some(self.folder)
        );
        assert_eq!(self.tags_here().await, self.tags_there(), "the tags");
    }
}

#[tokio::test]
async fn a_move_taken_back_before_it_left_does_not_undo_the_move_that_another_device_made() {
    let rig = Rig::new(NewBookmark::url(PAGE)).await;
    let moved = rig
        .world
        .core
        .move_to(rig.item, Destination::Archive)
        .await
        .expect("moved")
        .expect("an entry");
    // The phone puts the bookmark in a folder, and a pull passes by: the
    // bookmark stays as it is here, since its move waits in the queue.
    rig.phone()
        .move_bookmark(rig.bookmark, MoveTarget::Folder(rig.folder))
        .await
        .expect("moved");
    rig.advance(60);
    rig.pull().await;
    assert!(rig.here().await.archived);

    let undone = rig.world.core.undo(moved).await.expect("undone");
    assert_eq!(undone.outcome, UndoOutcome::Reverted);
    rig.advance(60);
    rig.push().await;
    assert_eq!(rig.writes(), [], "nothing is asked of Instapaper");
    rig.advance(60);
    rig.pull().await;

    // The phone's move stands, on both sides.
    assert_eq!(rig.there().folder_id, Some(rig.folder));
    let here = rig.here().await;
    assert_eq!(here.folder_id, Some(rig.work().await));
    assert!(!here.archived);
    rig.settle().await;
}

#[tokio::test]
async fn a_like_taken_back_before_it_left_does_not_undo_the_unlike_of_another_device() {
    let rig = Rig::new(NewBookmark::url(PAGE).liked()).await;
    assert!(rig.here().await.liked);
    let unliked = rig
        .world
        .core
        .set_liked(rig.item, false)
        .await
        .expect("unliked")
        .expect("an entry");
    rig.phone()
        .unlike_bookmark(rig.bookmark)
        .await
        .expect("unliked");
    rig.advance(60);
    rig.pull().await;

    rig.world.core.undo(unliked).await.expect("undone");
    assert!(rig.here().await.liked, "the like is back here");
    rig.advance(60);
    rig.push().await;
    assert_eq!(rig.writes(), []);
    rig.advance(60);
    rig.pull().await;

    // The phone's unlike stands.
    assert!(!rig.there().liked);
    assert!(!rig.here().await.liked);
    rig.settle().await;
}

#[tokio::test]
async fn a_tag_taken_back_before_it_left_does_not_take_the_same_tag_from_another_device() {
    let rig = Rig::new(NewBookmark::url(PAGE)).await;
    let tagged = rig
        .world
        .core
        .add_tag(rig.item, super::input::Name::new("rust").expect("a name"))
        .await
        .expect("tagged")
        .expect("an entry");
    rig.phone()
        .tag_bookmark(
            rig.bookmark,
            &TagsRequest {
                add_tags: vec![TagRef::Name("rust".to_owned())],
                ..TagsRequest::default()
            },
        )
        .await
        .expect("tagged");
    rig.advance(60);
    rig.pull().await;

    rig.world.core.undo(tagged).await.expect("undone");
    rig.advance(60);
    rig.push().await;
    assert_eq!(rig.writes(), []);
    rig.advance(60);
    rig.pull().await;

    // The phone's tag stands.
    assert_eq!(rig.tags_there(), ["rust"]);
    assert_eq!(rig.tags_here().await, ["rust"]);
    rig.settle().await;
}

#[tokio::test]
async fn an_untag_taken_back_before_it_left_does_not_bring_back_what_another_device_took_off() {
    let rig = Rig::new(NewBookmark::url(PAGE).tagged("rust")).await;
    let tag = rig.world.sql(|c| Ok(tags::list(c)?[0].tag.id)).await;
    let removed = rig
        .world
        .core
        .remove_tag(rig.item, tag)
        .await
        .expect("untagged")
        .expect("an entry");
    let remote = rig.there().tags[0].id;
    rig.phone()
        .tag_bookmark(
            rig.bookmark,
            &TagsRequest {
                remove_tags: vec![TagIdRef { id: remote }],
                ..TagsRequest::default()
            },
        )
        .await
        .expect("untagged");
    rig.advance(60);
    rig.pull().await;

    rig.world.core.undo(removed).await.expect("undone");
    rig.advance(60);
    rig.push().await;
    assert_eq!(rig.writes(), []);
    rig.advance(60);
    rig.pull().await;

    // The phone's removal stands.
    assert_eq!(rig.tags_there(), Vec::<String>::new());
    assert_eq!(rig.tags_here().await, Vec::<String>::new());
    rig.settle().await;
}

#[tokio::test]
async fn an_undo_after_the_move_was_sent_and_the_phone_moved_it_again_changes_nothing() {
    let rig = Rig::new(NewBookmark::url(PAGE)).await;
    let moved = rig
        .world
        .core
        .move_to(rig.item, Destination::Archive)
        .await
        .expect("moved")
        .expect("an entry");
    rig.advance(60);
    rig.push().await;
    assert_eq!(rig.writes(), [Endpoint::MoveBookmark]);
    assert!(rig.there().archived);
    // Another device moves it, and a pull brings that here.
    rig.phone()
        .move_bookmark(rig.bookmark, MoveTarget::Folder(rig.folder))
        .await
        .expect("moved");
    rig.advance(60);
    rig.pull().await;
    assert_eq!(rig.here().await.folder_id, Some(rig.work().await));

    let undone = rig.world.core.undo(moved).await.expect("undone");
    assert_eq!(undone.outcome, UndoOutcome::ChangedSince);
    assert_eq!(undone.item, Some(rig.item));
    rig.advance(60);
    rig.push().await;
    assert_eq!(rig.writes(), []);
    assert_eq!(rig.there().folder_id, Some(rig.folder));
    rig.settle().await;
}

#[tokio::test]
async fn an_undo_of_a_move_whose_answer_was_lost_asks_for_the_opposite_and_both_sides_agree() {
    let rig = Rig::new(NewBookmark::url(PAGE)).await;
    let moved = rig
        .world
        .core
        .move_to(rig.item, Destination::Archive)
        .await
        .expect("moved")
        .expect("an entry");
    // Instapaper moves it, and the answer is lost on the way back.
    rig.world.fake.script_on(
        Endpoint::MoveBookmark,
        [Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout))],
    );
    rig.advance(60);
    let library = rig.world.core.library().expect("a library");
    let fake = rig.world.fake.clone();
    outbox::push(&library, &fake, rig.account, || fake.now(), |_| {})
        .await
        .expect("a push");
    assert!(rig.there().archived, "the request reached Instapaper");

    let undone = rig.world.core.undo(moved).await.expect("undone");
    assert_eq!(undone.outcome, UndoOutcome::Reverted);
    assert!(!rig.here().await.archived);
    rig.settle().await;
    assert!(!rig.there().archived, "the undo reached it too");
}
