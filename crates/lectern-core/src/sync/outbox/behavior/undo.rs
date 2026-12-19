// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The undo of a save, of a delete and of the delete of a folder, at each state
//! of the row that it undoes, and the pins of the manager.

use super::*;
use crate::instapaper::fake::Step;
use crate::instapaper::ApiError;
use crate::library::content::{self, Text};
use crate::net::RequestFailure;

/// An article as the user knows it: what it is, its tags and its text.
type Whole = (Item, Vec<String>, Text);

impl App {
    /// Deletes an article as the facade does, with ten seconds to undo it or
    /// with none.
    async fn delete_item(&self, item: ItemId, held: bool) -> TestResult<Deleted> {
        let not_before = held.then(|| at(self.now().as_second() + 10));
        Ok(self
            .act(move |t, now| delete(t, item, now, not_before))
            .await?)
    }

    async fn undo_delete(&self, deleted: &Deleted) -> TestResult<Restored> {
        let deleted = deleted.clone();
        Ok(self
            .act(move |t, now| undo_delete(t, &deleted, now))
            .await?)
    }

    async fn delete_a_folder(&self, folder: FolderId, held: bool) -> TestResult<DeletedFolder> {
        let not_before = held.then(|| at(self.now().as_second() + 10));
        Ok(self
            .act(move |t, now| delete_folder(t, folder, now, not_before))
            .await?)
    }

    async fn undo_delete_a_folder(&self, deleted: &DeletedFolder) -> TestResult<RestoredFolder> {
        let deleted = deleted.clone();
        Ok(self
            .act(move |t, now| undo_delete_folder(t, &deleted, now))
            .await?)
    }

    async fn undo_a_save(&self, undo: Unsave) -> TestResult<Unsaved> {
        Ok(self.act(move |t, now| undo_save(t, &undo, now)).await?)
    }

    async fn whole(&self, id: ItemId) -> TestResult<Whole> {
        let item = self.item(id).await?;
        let mut names = self.tags_of(id).await?;
        names.sort();
        let text = self.act(move |t, _| content::get(t, id)).await?;
        Ok((item, names, text))
    }

    /// The items that the search finds for `query`.
    async fn found(&self, query: &'static str) -> TestResult<Vec<ItemId>> {
        Ok(self
            .act(move |t, _| {
                let mut found = t.prepare(
                    "SELECT rowid FROM items_fts WHERE items_fts MATCH ?1 ORDER BY rowid",
                )?;
                let found = found.query_map([query], |row| row.get(0))?;
                Ok(found.collect::<rusqlite::Result<_>>()?)
            })
            .await?)
    }

    async fn folder(&self, id: FolderId) -> Result<Folder, LibraryError> {
        self.act(move |t, _| folders::get(t, id)).await
    }

    /// The folders, in the order of the list.
    async fn titles(&self) -> TestResult<Vec<String>> {
        let list = self.act(|t, _| folders::list(t)).await?;
        Ok(list.into_iter().map(|folder| folder.title).collect())
    }

    /// The titles of the folders of the account, in its order.
    fn their_titles(&self) -> Vec<String> {
        let folders = self.server.folders();
        folders.into_iter().map(|folder| folder.title).collect()
    }

    /// Where each item is: its folder and whether it is in the Archive.
    async fn places(&self) -> TestResult<Vec<(ItemId, Option<FolderId>, bool)>> {
        let mut places = Vec::new();
        for id in self.ids().await? {
            let item = self.item(id).await?;
            places.push((id, item.folder_id, item.archived));
        }
        Ok(places)
    }

    /// Everything that a push writes.
    async fn dump(&self) -> TestResult<Vec<String>> {
        Ok(self.act(|t, _| library_dump(t)).await?)
    }

    /// What the user sees of each article: the page, the place, the like and
    /// the tags. Not the bookmark, which is another after a delete and a save.
    async fn seen(&self) -> TestResult<Vec<(Option<String>, bool, bool, Vec<String>)>> {
        let mut seen = Vec::new();
        for id in self.ids().await? {
            let (item, names, _) = self.whole(id).await?;
            seen.push((item.url, item.archived, item.liked, names));
        }
        Ok(seen)
    }

    /// Connected, and no pull has ended: nobody knows what the account has.
    async fn unpulled() -> TestResult<Self> {
        let app = Self::new().await?;
        app.sql("UPDATE sync_state SET since = NULL, pulled_at = NULL, known_at = NULL")
            .await?;
        Ok(app)
    }
}

/// An article of the account with all that an article has: a title, a like, a
/// progress, two tags, a place in the Archive and a text, all sent.
async fn rich() -> TestResult<(App, ItemId)> {
    let app = App::new().await?;
    let title = "A walnut desk";
    app.server
        .add_bookmark(NewBookmark::url(PAGE).title(title).tagged("Old"));
    app.pull().await?;
    app.advance(60);
    let item = app.item_of(PAGE).await?;
    app.act(move |t, now| {
        like(t, item, true, now)?;
        let progress = Progress {
            percentage: 0.5,
            timestamp: now,
        };
        record_progress(t, item, progress, now)?;
        let tag = create_tag(t, "Rust", now)?;
        add_tag(t, item, tag, now)?;
        move_item(t, item, Destination::Archive, now)?;
        t.execute(
            "INSERT INTO content (item_id, state, markdown, plain_text, source, fetched_at)
             VALUES (?1, 'ready', '# Sanded by hand', 'Sanded by hand', 'local', 0)",
            [item],
        )?;
        Ok(())
    })
    .await?;
    app.push_all().await?;
    app.advance(60);
    app.calls();
    Ok((app, item))
}

/// The place of an article, as an undo says it.
async fn place_of(app: &App, item: ItemId) -> TestResult<Place> {
    Ok(Place::from(&app.item(item).await?))
}

// --- The undo of a save ---------------------------------------------------------

#[tokio::test]
async fn a_save_taken_back_before_it_leaves_leaves_no_trace() -> TestResult {
    for held in [None, Some(10)] {
        let app = App::new().await?;
        let (item, undo) = app.save_held(PAGE, held).await?;
        assert_eq!(app.undo_a_save(undo).await?, Unsaved::Gone);
        assert_eq!(app.queue().await?, [""; 0]);
        assert_eq!(app.item(item).await, Err(LibraryError::NotFound));
        assert_eq!(app.push_all().await?, 0);
        assert_eq!(app.calls(), []);
        assert_eq!(app.count().await?, 0);
    }
    Ok(())
}

#[tokio::test]
async fn a_save_taken_back_after_it_was_answered_is_deleted_there() -> TestResult {
    let app = App::new().await?;
    let (item, undo) = app.save(PAGE).await?;
    app.push_all().await?;
    assert!(app.bookmark(PAGE).is_some());
    app.calls();

    assert_eq!(app.undo_a_save(undo).await?, Unsaved::Gone);
    assert_eq!(app.item(item).await, Err(LibraryError::NotFound));
    assert_eq!(app.queue().await?, ["delete"]);
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::DeleteBookmark]);
    assert!(app.bookmark(PAGE).is_none());
    app.sync().await?;
    assert_eq!(app.count().await?, 0);
    Ok(())
}

#[tokio::test]
async fn a_save_taken_back_while_its_answer_is_unknown_deletes_what_may_be_there() -> TestResult {
    for arrives in [true, false] {
        let app = App::new().await?;
        let (_, undo) = app.save(PAGE).await?;
        if !arrives {
            let lost = Step::Fail(ApiError::Network(RequestFailure::Timeout));
            app.server.script_on(Endpoint::SaveBookmark, [lost]);
        }
        assert!(app.cut_push(Endpoint::SaveBookmark).await?);
        assert_eq!(app.bookmark(PAGE).is_some(), arrives);
        app.calls();

        assert_eq!(app.undo_a_save(undo).await?, Unsaved::Gone);
        assert_eq!(app.count().await?, 0);
        assert_eq!(app.queue().await?, ["save", "delete"]);
        // Nothing goes before a whole pull says whether the save arrived.
        assert_eq!(app.push_all().await?, 0);
        assert_eq!(app.calls(), []);

        app.advance(60);
        app.sync().await?;
        assert!(app.bookmark(PAGE).is_none(), "arrives: {arrives}");
        assert_eq!(app.count().await?, 0, "arrives: {arrives}");
        assert_eq!(app.notices(), [], "arrives: {arrives}");
    }
    Ok(())
}

#[tokio::test]
async fn a_save_taken_back_after_a_pull_brought_it_is_deleted_there() -> TestResult {
    let app = App::new().await?;
    let (item, undo) = app.save(PAGE).await?;
    assert!(app.cut_push(Endpoint::SaveBookmark).await?);
    app.advance(60);
    app.pull().await?;
    // The article keeps its id, and has the bookmark of its own save.
    assert!(app.item(item).await?.remote_id.is_some());
    assert_eq!(app.count().await?, 1);

    assert_eq!(app.undo_a_save(undo).await?, Unsaved::Gone);
    app.sync().await?;
    assert!(app.bookmark(PAGE).is_none());
    assert_eq!(app.count().await?, 0);
    Ok(())
}

#[tokio::test]
async fn a_save_taken_back_before_any_whole_pull_may_be_of_a_page_that_was_there() -> TestResult {
    // Connected, and no pull yet: nobody knows what the account had.
    let app = App::unpulled().await?;
    let (item, undo) = app.save(PAGE).await?;
    app.push_all().await?;
    assert_eq!(app.undo_a_save(undo).await?, Unsaved::Kept);
    assert!(app.item(item).await?.remote_id.is_some());
    assert_eq!(app.queue().await?, [""; 0]);
    assert!(app.bookmark(PAGE).is_some());

    // One never sent leaves no trace, and nobody has to know.
    let (other, undo) = app.save("https://example.org/other").await?;
    assert_eq!(app.undo_a_save(undo).await?, Unsaved::Gone);
    assert_eq!(app.item(other).await, Err(LibraryError::NotFound));
    Ok(())
}

/// The older bookmark of the page, which the save finds and answers with, is
/// still in the account after the undo: the proof that the library holds all that
/// the account has is fixed when the article is saved (TAR-082).
async fn an_older_bookmark_survives_the_undo(app: &App, undo: Unsave) -> TestResult {
    app.push_all().await?;
    assert_eq!(app.undo_a_save(undo).await?, Unsaved::Kept);
    app.push_all().await?;
    assert!(app.bookmark(PAGE).is_some());
    assert_eq!(app.queue().await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn a_save_after_weeks_with_the_app_closed_is_kept_by_its_undo() -> TestResult {
    let app = App::new().await?;
    app.server.add_bookmark(NewBookmark::url(PAGE));
    app.advance(21 * 24 * 3_600);
    let (_, undo) = app.save(PAGE).await?;
    an_older_bookmark_survives_the_undo(&app, undo).await
}

#[tokio::test]
async fn a_save_after_weeks_disconnected_is_kept_by_its_undo() -> TestResult {
    let app = App::new().await?;
    account::disconnect(&app.library).await?;
    app.advance(21 * 24 * 3_600);
    app.server.add_bookmark(NewBookmark::url(PAGE));
    app.connect().await?;
    let (_, undo) = app.save(PAGE).await?;
    an_older_bookmark_survives_the_undo(&app, undo).await
}

#[tokio::test]
async fn a_save_out_before_the_first_pull_is_kept_by_its_undo_also_after_that_pull() -> TestResult {
    for pulled in [false, true] {
        let app = App::unpulled().await?;
        app.server.add_bookmark(NewBookmark::url(PAGE));
        let (_, undo) = app.save(PAGE).await?;
        app.push_all().await?;
        if pulled {
            // The pull ends whole, and is the proof for the next saves.
            app.pull().await?;
            assert!(app.known_at().await?.is_some());
        }
        assert_eq!(
            app.undo_a_save(undo).await?,
            Unsaved::Kept,
            "pulled: {pulled}"
        );
        app.push_all().await?;
        assert!(app.bookmark(PAGE).is_some(), "pulled: {pulled}");
    }
    Ok(())
}

#[tokio::test]
async fn a_save_after_a_pull_with_a_proof_is_taken_back_again() -> TestResult {
    // The proof was lost for weeks, a pull gives it back, and the next save
    // counts on it. The proof moves with every pull: two days is the age that
    // it may have, and the interval of the sync goes up to one day.
    let app = App::new().await?;
    app.advance(21 * 24 * 3_600);
    let (_, undo) = app.save("https://example.org/before").await?;
    app.push_all().await?;
    assert_eq!(app.undo_a_save(undo).await?, Unsaved::Kept);
    app.pull().await?;
    app.advance(24 * 3_600);
    let (_, undo) = app.save(PAGE).await?;
    app.push_all().await?;
    assert_eq!(app.undo_a_save(undo).await?, Unsaved::Gone);
    app.push_all().await?;
    assert!(app.bookmark(PAGE).is_none());

    // At the edge: a proof of a day and a half is a proof, one of two days is not.
    for (age, undone) in [(47 * 3_600, Unsaved::Gone), (48 * 3_600, Unsaved::Kept)] {
        let app = App::new().await?;
        app.advance(age);
        let (_, undo) = app.save(PAGE).await?;
        app.push_all().await?;
        assert_eq!(app.undo_a_save(undo).await?, undone, "age {age}");
    }

    // A proof from the future was written by a clock that has been put right.
    let app = App::new().await?;
    app.act(|t, now| {
        let later = now.as_second() + 3_600;
        t.execute("UPDATE sync_state SET known_at = ?1", [later])?;
        Ok(())
    })
    .await?;
    let (_, undo) = app.save(PAGE).await?;
    app.push_all().await?;
    assert_eq!(app.undo_a_save(undo).await?, Unsaved::Kept);
    Ok(())
}

#[tokio::test]
async fn a_save_taken_back_twice_changes_nothing_the_second_time() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    app.push_all().await?;
    let first = app.undo_a_save(Unsave::of(item, true)).await?;
    assert_eq!(first, Unsaved::Gone);
    let before = app.dump().await?;
    let second = app.undo_a_save(Unsave::of(item, true)).await?;
    assert_eq!(second, Unsaved::Kept);
    assert_eq!(app.dump().await?, before);
    Ok(())
}

#[tokio::test]
async fn a_save_that_stayed_only_here_is_taken_back_with_nothing_to_delete() -> TestResult {
    let app = App::new().await?;
    let (item, undo) = app.save(PAGE).await?;
    let refuse = std::iter::repeat_n(Step::Fail(ApiError::NotFound), 3);
    app.server.script_on(Endpoint::SaveBookmark, refuse);
    for _ in 0..3 {
        app.push().await?;
        app.advance(4 * 3_600);
    }
    assert_eq!(app.item(item).await?.residence, Residence::Local);
    assert_eq!(app.undo_a_save(undo).await?, Unsaved::Gone);
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.count().await?, 0);
    Ok(())
}

// --- The undo of a delete -------------------------------------------------------

#[tokio::test]
async fn a_delete_taken_back_before_it_leaves_leaves_no_trace_and_the_article_is_whole(
) -> TestResult {
    for held in [true, false] {
        let (app, item) = rich().await?;
        // A change that waits, which the delete takes with it.
        app.act(move |t, now| move_item(t, item, Destination::Inbox, now))
            .await?;
        let before = app.whole(item).await?;
        let rows = app.rows().await?;
        assert_eq!(app.found("walnut").await?, [item]);

        let deleted = app.delete_item(item, held).await?;
        assert_eq!(app.item(item).await, Err(LibraryError::NotFound));
        assert_eq!(app.found("walnut OR sanded OR rust").await?, []);
        assert_eq!(app.queue().await?, ["delete"]);

        let restored = app.undo_delete(&deleted).await?;
        let place = Place::from(&before.0);
        assert_eq!(restored, Restored::Back { item, place });
        // The article of the user, with the id it had, as it was.
        assert_eq!(app.whole(item).await?, before);
        assert_eq!(app.rows().await?, rows);
        // And in the search: its title, its text and its tags.
        assert_eq!(app.found("walnut").await?, [item]);
        assert_eq!(app.found("sanded").await?, [item]);
        assert_eq!(app.found("rust").await?, [item]);
        // Instapaper never heard of it, and no whole pull is needed.
        app.push_all().await?;
        assert_eq!(app.endpoints(), [Endpoint::MoveBookmark]);
        assert!(!app.pulls_all().await?);
        app.sync().await?;
        assert_eq!(app.whole(item).await?.0.remote_id, before.0.remote_id);
    }
    Ok(())
}

#[tokio::test]
async fn a_delete_taken_back_after_a_pull_asks_for_a_whole_one() -> TestResult {
    let (app, item) = rich().await?;
    let deleted = app.delete_item(item, true).await?;
    app.advance(5);
    // The pull passes over the bookmark, whose delete waits.
    app.pull().await?;
    assert_eq!(app.count().await?, 0);

    app.undo_delete(&deleted).await?;
    assert!(app.pulls_all().await?);
    app.sync().await?;
    assert_eq!(app.count().await?, 1);
    Ok(())
}

#[tokio::test]
async fn a_delete_taken_back_after_it_was_sent_saves_the_article_again() -> TestResult {
    let (app, item) = rich().await?;
    let before = app.whole(item).await?;
    let deleted = app.delete_item(item, false).await?;
    app.push_all().await?;
    assert_eq!(app.bookmark(PAGE), None);
    app.calls();

    let place = Place::from(&before.0);
    let restored = app.undo_delete(&deleted).await?;
    assert_eq!(restored, Restored::SavedAgain { item, place });
    let (back, names, text) = app.whole(item).await?;
    assert_eq!((back.remote_id, back.id), (None, item));
    assert_eq!((names, text), (before.1.clone(), before.2.clone()));
    // A save with the place, the tags, the like and the progress.
    let queue = ["save", "move", "like", "progress", "add_tag", "add_tag"];
    assert_eq!(app.queue().await?, queue);
    app.push_all().await?;
    assert_eq!(app.endpoints()[0], Endpoint::SaveBookmark);
    app.sync().await?;
    let now = app.whole(item).await?;
    assert!(now.0.remote_id.is_some());
    assert_eq!((now.0.liked, now.0.archived), (true, true));
    assert_eq!(now.1, before.1);
    assert_eq!(app.count().await?, 1);
    Ok(())
}

#[tokio::test]
async fn a_delete_that_may_have_arrived_goes_before_the_save_that_follows_its_undo() -> TestResult {
    // The delete arrived and its answer was lost, or it never arrived.
    for arrives in [true, false] {
        let (app, item) = rich().await?;
        let deleted = app.delete_item(item, false).await?;
        if !arrives {
            let lost = Step::Fail(ApiError::Network(RequestFailure::Timeout));
            app.server.script_on(Endpoint::DeleteBookmark, [lost]);
        }
        assert!(app.cut_push(Endpoint::DeleteBookmark).await?);
        assert_eq!(app.bookmark(PAGE).is_none(), arrives);
        app.calls();

        app.undo_delete(&deleted).await?;
        assert_eq!(app.item(item).await?.remote_id, None);
        app.advance(60);
        app.push_all().await?;
        let calls = app.endpoints();
        let case = format!("arrives: {arrives}, {calls:?}");
        // It goes again, which is a 400 when it arrived, and then the save.
        assert_eq!(
            calls[..2],
            [Endpoint::DeleteBookmark, Endpoint::SaveBookmark],
            "{case}"
        );
        // The article that was just saved is never the one that is deleted.
        app.sync().await?;
        assert!(app.bookmark(PAGE).is_some(), "{case}");
        assert_eq!(app.count().await?, 1, "{case}");
        assert!(app.item(item).await?.remote_id.is_some(), "{case}");
        assert_eq!(app.notices(), [], "{case}");
    }
    Ok(())
}

#[tokio::test]
async fn a_delete_of_an_article_never_sent_is_taken_back_with_its_rows() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save_held(PAGE, Some(30)).await?;
    app.act(move |t, now| {
        like(t, item, true, now)?;
        let tag = tags::create(t, "Rust")?;
        add_tag(t, item, tag, now)
    })
    .await?;
    let before = app.whole(item).await?;
    let rows = app.rows().await?;
    assert_eq!(rows.len(), 3);

    let deleted = app.delete_item(item, false).await?;
    // Instapaper never heard of it: there is nothing to delete there.
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.push_all().await?, 0);
    assert_eq!(app.calls(), []);

    let place = Place::from(&before.0);
    let restored = app.undo_delete(&deleted).await?;
    assert_eq!(restored, Restored::Back { item, place });
    assert_eq!(app.whole(item).await?, before);
    assert_eq!(app.rows().await?, rows);
    app.advance(60);
    app.sync().await?;
    assert!(app.bookmark(PAGE).is_some());
    Ok(())
}

#[tokio::test]
async fn a_delete_of_a_save_with_no_answer_is_taken_back_with_that_save() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    assert!(app.cut_push(Endpoint::SaveBookmark).await?);
    let deleted = app.delete_item(item, true).await?;
    assert_eq!(app.queue().await?, ["save", "delete"]);

    app.undo_delete(&deleted).await?;
    assert_eq!(app.queue().await?, ["save"]);
    assert_eq!(app.item(item).await?.remote_id, None);
    app.advance(60);
    app.sync().await?;
    assert_eq!(app.count().await?, 1);
    assert!(app.item(item).await?.remote_id.is_some());
    Ok(())
}

#[tokio::test]
async fn a_delete_taken_back_after_the_answer_of_its_save_has_the_bookmark_and_no_second_save(
) -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    // The article is deleted while its save is on its way, and the answer comes
    // before the delete does.
    let mut held = app.server.hold_next(Endpoint::SaveBookmark);
    let (pushed, deleted) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        let deleted = app.delete_item(item, true).await;
        held.release();
        deleted
    });
    pushed?;
    let deleted = deleted?;
    assert_eq!(app.queue().await?, ["delete"]);

    let restored = app.undo_delete(&deleted).await?;
    assert!(matches!(restored, Restored::Back { .. }), "{restored:?}");
    assert!(app.item(item).await?.remote_id.is_some());
    assert_eq!(app.queue().await?, [""; 0]);
    app.advance(60);
    app.sync().await?;
    assert_eq!(app.count().await?, 1);
    assert_eq!(app.server.bookmarks().len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_save_with_no_answer_that_comes_back_does_not_keep_the_url_of_the_delete() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    assert!(app.cut_push(Endpoint::SaveBookmark).await?);
    let deleted = app.delete_item(item, true).await?;
    // The delete knows where to look for the bookmark: the save carries the URL.
    assert!(matches!(
        app.actions().await?[0],
        Action::Save { url: Some(_), .. }
    ));
    app.undo_delete(&deleted).await?;
    assert!(matches!(
        app.actions().await?[..],
        [Action::Save { url: None, .. }]
    ));
    Ok(())
}

#[tokio::test]
async fn a_file_that_was_not_sent_comes_back_with_its_bytes() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.upload().await?;
    let deleted = app.delete_item(item, true).await?;
    assert_eq!(app.queue().await?, [""; 0]);
    app.undo_delete(&deleted).await?;
    assert_eq!(app.queue().await?, ["upload"]);
    app.advance(60);
    app.push_all().await?;
    let sent: Vec<Vec<u8>> = app
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::UploadBookmark(request) => Some(request.bytes),
            _ => None,
        })
        .collect();
    assert_eq!(sent, [b"# Notes".to_vec()]);
    Ok(())
}

#[tokio::test]
async fn a_delete_of_an_upload_with_no_answer_is_taken_back_with_that_upload() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.upload().await?;
    assert!(app.cut_push(Endpoint::UploadBookmark).await?);
    // The file may have arrived: the delete goes after the upload, which stays to
    // learn the bookmark.
    let deleted = app.delete_item(item, true).await?;
    assert_eq!(app.queue().await?, ["upload", "delete"]);

    app.undo_delete(&deleted).await?;
    assert_eq!(app.queue().await?, ["upload"]);
    app.advance(60);
    app.sync().await?;
    assert_eq!(app.count().await?, 1);
    assert!(app.item(item).await?.remote_id.is_some());
    Ok(())
}

#[tokio::test]
async fn a_delete_of_an_upload_that_never_left_takes_it_out_of_the_queue() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.upload().await?;
    app.delete_item(item, true).await?;
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.push_all().await?, 0);
    Ok(())
}

#[tokio::test]
async fn a_delete_taken_back_when_the_page_is_there_again_changes_nothing() -> TestResult {
    let (app, item) = rich().await?;
    let deleted = app.delete_item(item, false).await?;
    app.push_all().await?;
    // The user saves the same page again.
    let (again, _) = app.save(PAGE).await?;
    let before = app.dump().await?;

    let place = place_of(&app, again).await?;
    let restored = app.undo_delete(&deleted).await?;
    assert_eq!(restored, Restored::Already { item: again, place });
    assert_eq!(app.dump().await?, before);
    Ok(())
}

#[tokio::test]
async fn a_delete_taken_back_is_not_the_other_article_that_had_the_same_page() -> TestResult {
    let app = App::new().await?;
    // One copy only here and one on Instapaper, of the same page.
    let mut mine = NewItem::new(Origin::Url, Residence::Local, app.now());
    mine.url = Some(PAGE.to_owned());
    let (twin, _) = app.act(move |t, _| items::upsert(t, &mine)).await?;
    let mut theirs = NewItem::new(Origin::Instapaper, Residence::Instapaper, app.now());
    theirs.url = Some(PAGE.to_owned());
    theirs.remote_id = Some(BookmarkId(77));
    let (item, _) = app.act(move |t, _| items::upsert(t, &theirs)).await?;
    assert_ne!(item, twin);
    let deleted = app.delete_item(item, true).await?;

    let restored = app.undo_delete(&deleted).await?;
    assert!(matches!(restored, Restored::Back { item: back, .. } if back == item));
    assert_eq!(app.ids().await?.len(), 2);
    Ok(())
}

#[tokio::test]
async fn a_delete_taken_back_twice_is_taken_back_once() -> TestResult {
    let (app, item) = rich().await?;
    let deleted = app.delete_item(item, true).await?;
    app.undo_delete(&deleted).await?;
    let before = app.dump().await?;

    // The id is there: nothing is written over the article.
    let place = place_of(&app, item).await?;
    let restored = app.undo_delete(&deleted).await?;
    assert_eq!(restored, Restored::Already { item, place });
    assert_eq!(app.dump().await?, before);
    Ok(())
}

#[tokio::test]
async fn a_delete_taken_back_when_the_page_cannot_be_saved_again_is_kept_only_here() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.upload().await?;
    app.push_all().await?;
    assert!(app.item(item).await?.remote_id.is_some());
    let deleted = app.delete_item(item, false).await?;
    app.push_all().await?;
    app.calls();

    // A file has no URL to save again.
    let restored = app.undo_delete(&deleted).await?;
    let place = place_of(&app, item).await?;
    assert_eq!(restored, Restored::OnlyHere { item, place });
    let back = app.item(item).await?;
    assert_eq!((back.residence, back.remote_id), (Residence::Local, None));
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.push_all().await?, 0);
    assert_eq!(app.calls(), []);
    app.sync().await
}

#[tokio::test]
async fn a_delete_taken_back_after_the_account_changed_is_kept_only_here() -> TestResult {
    let (app, item) = rich().await?;
    let deleted = app.delete_item(item, true).await?;
    app.change_account().await?;

    let restored = app.undo_delete(&deleted).await?;
    let place = place_of(&app, item).await?;
    assert_eq!(restored, Restored::OnlyHere { item, place });
    let back = app.item(item).await?;
    assert_eq!((back.residence, back.remote_id), (Residence::Local, None));
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.found("walnut").await?, [item]);
    Ok(())
}

#[tokio::test]
async fn an_article_only_here_comes_back_whatever_the_account() -> TestResult {
    let app = App::new().await?;
    let mut new = NewItem::new(Origin::Url, Residence::Local, app.now());
    new.url = Some(PAGE.to_owned());
    let (item, _) = app.act(move |t, _| items::upsert(t, &new)).await?;
    let deleted = app.delete_item(item, true).await?;
    app.change_account().await?;

    // It never was on Instapaper: no account is to blame for it.
    let restored = app.undo_delete(&deleted).await?;
    let place = place_of(&app, item).await?;
    assert_eq!(restored, Restored::Back { item, place });
    Ok(())
}

#[tokio::test]
async fn an_article_of_a_folder_that_is_gone_comes_back_to_to_read() -> TestResult {
    let (app, item) = rich().await?;
    let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
    app.act(move |t, now| move_item(t, item, Destination::Folder(folder), now))
        .await?;
    app.push_all().await?;
    let deleted = app.delete_item(item, true).await?;
    app.act(move |t, now| delete_folder(t, folder, now, None))
        .await?;

    let restored = app.undo_delete(&deleted).await?;
    let place = Place {
        archived: false,
        folder_id: None,
    };
    assert_eq!(restored, Restored::Back { item, place });
    assert_eq!(app.item(item).await?.folder_id, None);
    Ok(())
}

#[tokio::test]
async fn three_deletes_taken_back_one_after_the_other_bring_the_three_back() -> TestResult {
    let app = App::new().await?;
    let pages = [
        "https://example.org/a",
        "https://example.org/b",
        "https://example.org/c",
    ];
    for page in pages {
        app.server.add_bookmark(NewBookmark::url(page).title(page));
    }
    app.pull().await?;
    app.advance(60);
    let mut items = Vec::new();
    for page in pages {
        items.push(app.item_of(page).await?);
    }
    let before = app.seen().await?;

    // One that never left, one that was sent and answered, and one that was
    // sent and not answered.
    let first = app.delete_item(items[0], true).await?;
    let second = app.delete_item(items[1], false).await?;
    app.push_all().await?;
    let third = app.delete_item(items[2], false).await?;
    let lost = Step::Fail(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::DeleteBookmark, [lost]);
    assert!(app.cut_push(Endpoint::DeleteBookmark).await?);
    assert_eq!(app.count().await?, 0);

    for deleted in [&third, &second, &first] {
        app.undo_delete(deleted).await?;
    }
    let mut back = app.ids().await?;
    back.sort_by_key(|id| id.0);
    items.sort_by_key(|id| id.0);
    assert_eq!(back, items);
    app.advance(60);
    app.sync().await?;
    assert_eq!(app.seen().await?, before);
    assert_eq!(app.notices(), []);
    Ok(())
}

// --- The undo of the delete of a folder -----------------------------------------

/// Two folders of the account, "One" with an article in it.
async fn with_folders() -> TestResult<(App, [FolderId; 2], [ItemId; 2])> {
    let app = App::new().await?;
    app.server.add_folder("One");
    app.server.add_folder("Two");
    let pages = ["https://example.org/a", "https://example.org/b"];
    for page in pages {
        app.server.add_bookmark(NewBookmark::url(page));
    }
    app.pull().await?;
    app.advance(60);
    let list = app.act(|t, _| folders::list(t)).await?;
    let folders = [list[0].id, list[1].id];
    let items = [app.item_of(pages[0]).await?, app.item_of(pages[1]).await?];
    app.act(move |t, now| {
        move_item(t, items[0], Destination::Folder(folders[0]), now)?;
        move_item(t, items[1], Destination::Folder(folders[0]), now)?;
        Ok(())
    })
    .await?;
    app.push_all().await?;
    app.advance(60);
    app.calls();
    Ok((app, folders, items))
}

#[tokio::test]
async fn the_delete_of_a_folder_taken_back_before_it_leaves_leaves_no_trace() -> TestResult {
    let (app, [one, _], items) = with_folders().await?;
    let before = app.folder(one).await?;
    let places = app.places().await?;

    let deleted = app.delete_a_folder(one, true).await?;
    assert_eq!(app.folder(one).await, Err(LibraryError::NotFound));
    assert_eq!(app.item(items[0]).await?.folder_id, None);
    assert_eq!(app.queue().await?, ["delete_folder"]);

    let restored = app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(restored, RestoredFolder::Back { folder: one });
    assert_eq!(app.folder(one).await?, before);
    assert_eq!(app.places().await?, places);
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.push_all().await?, 0);
    assert_eq!(app.calls(), []);
    app.sync().await
}

#[tokio::test]
async fn a_folder_taken_back_after_a_pull_ended_asks_for_a_complete_pull() -> TestResult {
    for pulled in [false, true] {
        let (app, [one, _], _) = with_folders().await?;
        let deleted = app.delete_a_folder(one, true).await?;
        app.advance(60);
        if pulled {
            app.pull().await?;
        }
        app.undo_delete_a_folder(&deleted).await?;
        // A pull that passed over the folder did not bring its articles.
        assert_eq!(app.pulls_all().await?, pulled);
    }
    Ok(())
}

#[tokio::test]
async fn the_delete_of_a_folder_taken_back_after_it_was_sent_makes_it_again() -> TestResult {
    // The delete was answered, or it arrived and its answer was lost, or it
    // never arrived.
    for case in ["answered", "arrived", "lost"] {
        let (app, [one, _], items) = with_folders().await?;
        let places = app.places().await?;
        let deleted = app.delete_a_folder(one, false).await?;
        if case == "answered" {
            app.push_all().await?;
        } else {
            if case == "lost" {
                let lost = Step::Fail(ApiError::Network(RequestFailure::Timeout));
                app.server.script_on(Endpoint::DeleteFolder, [lost]);
            }
            assert!(app.cut_push(Endpoint::DeleteFolder).await?);
        }
        app.calls();

        let restored = app.undo_delete_a_folder(&deleted).await?;
        assert_eq!(restored, RestoredFolder::Back { folder: one }, "{case}");
        let back = app.folder(one).await?;
        assert_eq!(
            (back.remote_id, back.title.as_str()),
            (None, "One"),
            "{case}"
        );
        assert_eq!(app.places().await?, places, "{case}");
        // It is made again, and so it is the last one there: the order is sent.
        app.advance(60);
        app.push_all().await?;
        assert_eq!(app.titles().await?, app.their_titles(), "{case}");
        app.sync().await?;
        assert!(app.folder(one).await?.remote_id.is_some(), "{case}");
        assert_eq!(app.item(items[0]).await?.folder_id, Some(one), "{case}");
        assert_eq!(app.notices(), [], "{case}");
    }
    Ok(())
}

#[tokio::test]
async fn a_folder_comes_back_at_the_place_it_had_in_the_list() -> TestResult {
    let app = App::new().await?;
    let mut ids = Vec::new();
    for title in ["A", "B", "C", "D"] {
        ids.push(
            app.act(move |t, now| create_folder(t, title, now))
                .await?
                .id,
        );
    }
    app.push_all().await?;
    let list = app.titles().await?;
    assert_eq!(list, ["A", "B", "C", "D"]);

    // Where nothing moved, no order is sent.
    let deleted = app.delete_a_folder(ids[1], true).await?;
    app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(app.titles().await?, list);
    assert_eq!(app.queue().await?, [""; 0]);

    // The others were put in order meanwhile: it is the second still.
    let deleted = app.delete_a_folder(ids[1], true).await?;
    let others = vec![ids[3], ids[2], ids[0]];
    app.act(move |t, now| reorder_folders(t, &others, now))
        .await?;
    assert_eq!(app.titles().await?, ["D", "C", "A"]);
    app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(app.titles().await?, ["D", "B", "C", "A"]);
    app.advance(60);
    app.push_all().await?;
    assert_eq!(app.their_titles(), ["D", "B", "C", "A"]);
    app.sync().await?;
    assert_eq!(app.titles().await?, ["D", "B", "C", "A"]);
    assert_eq!(app.their_titles(), ["D", "B", "C", "A"]);
    Ok(())
}

#[tokio::test]
async fn the_articles_that_left_to_read_since_stay_where_they_are() -> TestResult {
    let (app, [one, _], items) = with_folders().await?;
    let deleted = app.delete_a_folder(one, true).await?;
    app.act(move |t, now| move_item(t, items[1], Destination::Archive, now))
        .await?;

    app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(app.item(items[0]).await?.folder_id, Some(one));
    let moved = app.item(items[1]).await?;
    assert_eq!((moved.folder_id, moved.archived), (None, true));
    app.sync().await
}

#[tokio::test]
async fn a_folder_that_was_made_again_takes_the_articles_back() -> TestResult {
    let (app, [one, _], items) = with_folders().await?;
    let deleted = app.delete_a_folder(one, false).await?;
    app.push_all().await?;
    let again = app.act(|t, now| create_folder(t, "one", now)).await?.id;

    let restored = app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(restored, RestoredFolder::Already { folder: again });
    assert_eq!(app.item(items[0]).await?.folder_id, Some(again));
    assert_eq!(app.item(items[1]).await?.folder_id, Some(again));
    assert_eq!(app.folder(one).await, Err(LibraryError::NotFound));
    app.advance(60);
    app.sync().await
}

#[tokio::test]
async fn the_delete_of_a_folder_taken_back_after_the_account_changed_keeps_it_here() -> TestResult {
    let (app, [one, _], _) = with_folders().await?;
    let deleted = app.delete_a_folder(one, true).await?;
    app.change_account().await?;

    let restored = app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(restored, RestoredFolder::OnlyHere { folder: one });
    let back = app.folder(one).await?;
    assert_eq!((back.residence, back.remote_id), (Residence::Local, None));
    assert_eq!(app.queue().await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn a_folder_that_is_only_here_comes_back_with_nothing_queued() -> TestResult {
    let app = App::new().await?;
    let local = app
        .act(|t, _| folders::create(t, "Mine", Residence::Local))
        .await?
        .id;
    let mut new = NewItem::new(Origin::Url, Residence::Local, app.now());
    new.url = Some(PAGE.to_owned());
    new.folder_id = Some(local);
    let saved = app
        .act(move |t, now| save(t, &new, true, now, None))
        .await?;
    let Saved::New { item, .. } = saved else {
        return Err("the page was there".into());
    };

    let deleted = app.delete_a_folder(local, false).await?;
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.item(item).await?.folder_id, None);
    let restored = app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(restored, RestoredFolder::Back { folder: local });
    assert_eq!(app.item(item).await?.folder_id, Some(local));
    assert_eq!(app.queue().await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn a_folder_never_created_there_is_created_when_its_delete_is_taken_back() -> TestResult {
    // The creation never left, or it arrived and its answer was lost.
    for sent in [false, true] {
        let (app, item) = App::with_page().await?;
        let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
        app.act(move |t, now| move_item(t, item, Destination::Folder(folder), now))
            .await?;
        if sent {
            assert!(app.cut_push(Endpoint::CreateFolder).await?);
        }
        let deleted = app.delete_a_folder(folder, true).await?;
        // The move into it waits as a move to To Read.
        assert_eq!(app.item(item).await?.folder_id, None, "{sent}");
        let waiting: &[&str] = if sent {
            &["move", "delete_folder"]
        } else {
            &["move"]
        };
        assert_eq!(app.queue().await?, waiting, "{sent}");

        let restored = app.undo_delete_a_folder(&deleted).await?;
        assert_eq!(restored, RestoredFolder::Back { folder }, "{sent}");
        assert_eq!(app.item(item).await?.folder_id, Some(folder), "{sent}");
        app.advance(60);
        app.sync().await?;
        assert_eq!(app.their_titles(), ["Work"], "{sent}");
        assert!(app.folder(folder).await?.remote_id.is_some(), "{sent}");
    }
    Ok(())
}

// --- A save that waits for the delete of its page --------------------------------

#[tokio::test]
async fn a_save_waits_for_the_delete_of_the_same_page_and_goes_after_it() -> TestResult {
    let (app, item) = rich().await?;
    app.delete_item(item, true).await?;
    // The same page again: if the save went first, Instapaper would answer it
    // with the old bookmark, and the new article would get its tags and like.
    let (again, _) = app.save(PAGE).await?;
    assert_ne!(again, item);
    assert_eq!(app.push_all().await?, 0);
    assert_eq!(app.calls(), []);

    app.advance(10);
    app.push_all().await?;
    assert_eq!(
        app.endpoints()[..2],
        [Endpoint::DeleteBookmark, Endpoint::SaveBookmark]
    );
    app.sync().await?;
    assert_eq!(app.count().await?, 1);
    assert_eq!(app.tags_of(again).await?, [""; 0]);
    assert!(!app.item(again).await?.liked);
    Ok(())
}

#[tokio::test]
async fn a_save_goes_when_the_delete_it_waits_for_is_refused_ten_times() -> TestResult {
    let (app, item) = rich().await?;
    app.delete_item(item, false).await?;
    let (again, _) = app.save(PAGE).await?;
    app.sql("UPDATE outbox SET attempts = 9 WHERE action = 'delete'")
        .await?;
    app.server.script_on(
        Endpoint::DeleteBookmark,
        [Step::Fail(ApiError::Server {
            status: 503,
            retry_after: None,
        })],
    );

    app.push().await?;
    assert_eq!(
        app.endpoints()[..2],
        [Endpoint::DeleteBookmark, Endpoint::SaveBookmark]
    );
    let refused = app.notices().iter().any(|notice| {
        matches!(
            notice,
            Notice::Refused {
                reason: Refusal::Failing,
                ..
            }
        )
    });
    assert!(refused);
    assert!(app.item(again).await?.remote_id.is_some());
    assert_eq!(app.queue().await?, [""; 0]);
    app.sync().await
}

#[tokio::test]
async fn a_save_waiting_for_a_delete_stays_here_when_the_account_changes() -> TestResult {
    let (app, item) = rich().await?;
    app.delete_item(item, true).await?;
    let (again, _) = app.save(PAGE).await?;
    assert_eq!(app.queue().await?, ["delete", "save"]);

    app.change_account().await?;
    // The queue left with the account.
    assert_eq!(app.queue().await?, [""; 0]);
    let kept = app.item(again).await?;
    assert_eq!((kept.residence, kept.remote_id), (Residence::Local, None));
    Ok(())
}

#[tokio::test]
async fn an_undo_after_the_delete_was_sent_says_that_the_bookmark_is_a_new_one() -> TestResult {
    use crate::instapaper::types::HighlightRequest;
    use crate::instapaper::HighlightsApi;

    let (app, item) = App::with_page().await?;
    let id = app.bookmark(PAGE).ok_or("no bookmark")?.id;
    let request = HighlightRequest {
        text: "a line".to_owned(),
        note: None,
        position: None,
    };
    app.server
        .other_app()
        .create_highlight(id, &request)
        .await?;
    let deleted = app.delete_item(item, false).await?;
    app.push_all().await?;
    let restored = app.undo_delete(&deleted).await?;
    let place = Place::from(&app.item(item).await?);
    assert_eq!(restored, Restored::SavedAgain { item, place });
    app.sync().await?;
    // The bookmark is a new one, and what the old one had there is lost.
    let new = app.bookmark(PAGE).ok_or("no bookmark")?.id;
    assert_ne!(new, id);
    assert_eq!(app.server.highlights(new), []);
    Ok(())
}

// --- What the undo puts back with the article, and the folder half ----------------

#[tokio::test]
async fn a_delete_taken_back_brings_the_tags_back_even_when_they_left_or_were_made_again(
) -> TestResult {
    for made_again in [false, true] {
        let app = App::new().await?;
        let (item, _) = app.save(PAGE).await?;
        app.act(move |t, now| {
            let tag = tags::create(t, "Mine")?;
            add_tag(t, item, tag, now)
        })
        .await?;
        let deleted = app.delete_item(item, true).await?;
        app.sql("DELETE FROM tags").await?;
        if made_again {
            app.act(|t, _| tags::create(t, "Mine")).await?;
        }
        app.undo_delete(&deleted).await?;
        assert_eq!(app.tags_of(item).await?, ["Mine"], "{made_again}");
        let count = app
            .act(|t, _| {
                Ok(t.query_row("SELECT count(*) FROM tags", [], |row| row.get::<_, i64>(0))?)
            })
            .await?;
        assert_eq!(count, 1, "{made_again}");
    }
    Ok(())
}

#[tokio::test]
async fn a_text_that_could_not_be_had_is_still_so_when_the_delete_is_taken_back() -> TestResult {
    let (app, item) = App::with_page().await?;
    let when = app.now();
    app.act(move |t, _| {
        content::mark_unavailable(
            t,
            item,
            crate::library::types::ContentSource::Instapaper,
            when,
        )
    })
    .await?;
    let deleted = app.delete_item(item, false).await?;
    app.undo_delete(&deleted).await?;
    let state = app
        .act(move |t, _| {
            Ok(t.query_row(
                "SELECT state FROM content WHERE item_id = ?1",
                [item],
                |row| row.get::<_, String>(0),
            )?)
        })
        .await?;
    assert_eq!(state, "unavailable");
    Ok(())
}

#[tokio::test]
async fn a_folder_that_does_not_exist_cannot_be_deleted() -> TestResult {
    let app = App::new().await?;
    let missing = app
        .act(|t, now| delete_folder(t, FolderId(999), now, None))
        .await;
    assert_eq!(missing, Err(LibraryError::NotFound));
    Ok(())
}

#[tokio::test]
async fn the_move_into_a_folder_that_waits_goes_to_to_read_with_it_and_back_with_the_undo(
) -> TestResult {
    let (app, [_, two], items) = with_folders().await?;
    app.act(move |t, now| move_item(t, items[0], Destination::Folder(two), now))
        .await?;
    let deleted = app.delete_a_folder(two, true).await?;
    // What waits to put the article in the folder puts it in To Read now.
    assert_eq!(
        app.actions().await?[0],
        Action::Move {
            item: items[0],
            to: Destination::Inbox
        }
    );
    app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(app.item(items[0]).await?.folder_id, Some(two));
    assert_eq!(
        app.actions().await?,
        [Action::Move {
            item: items[0],
            to: Destination::Folder(two)
        }]
    );
    Ok(())
}

#[tokio::test]
async fn a_folder_taken_back_after_something_was_queued_puts_its_articles_back_there_too(
) -> TestResult {
    let (app, [one, _], items) = with_folders().await?;
    let deleted = app.delete_a_folder(one, true).await?;
    // Something else is queued and goes, and nobody knows what Instapaper has.
    app.act(move |t, now| like(t, items[0], true, now)).await?;
    app.advance(1);
    app.push().await?;
    assert_eq!(app.queue().await?, ["delete_folder"]);
    app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(app.queue().await?, ["move", "move"]);
    Ok(())
}

#[tokio::test]
async fn a_folder_that_comes_back_when_the_others_were_put_in_another_order_is_numbered_again(
) -> TestResult {
    let app = App::new().await?;
    let mut ids = Vec::new();
    for title in ["A", "B", "C", "D"] {
        ids.push(
            app.act(move |t, now| create_folder(t, title, now))
                .await?
                .id,
        );
    }
    app.push_all().await?;
    let deleted = app.delete_a_folder(ids[1], true).await?;
    let others = vec![ids[3], ids[0], ids[2]];
    app.act(move |t, now| reorder_folders(t, &others, now))
        .await?;
    app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(app.titles().await?, ["D", "B", "A", "C"]);
    Ok(())
}

#[tokio::test]
async fn a_folder_whose_delete_found_it_there_comes_back_with_the_id_that_was_found() -> TestResult
{
    let app = App::new().await?;
    let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
    // The creation arrived and nobody knows.
    assert!(app.cut_push(Endpoint::CreateFolder).await?);
    let deleted = app.delete_a_folder(folder, false).await?;
    // The delete finds the folder by its title, and does not get to it.
    let no_network = Step::Fail(ApiError::Network(RequestFailure::Dns));
    app.server.script_on(Endpoint::DeleteFolder, [no_network]);
    app.advance(60);
    app.push().await?;
    assert_eq!(app.queue().await?, ["delete_folder"]);

    app.undo_delete_a_folder(&deleted).await?;
    assert!(app.folder(folder).await?.remote_id.is_some());
    assert_eq!(app.queue().await?, [""; 0]);
    app.advance(60);
    app.sync().await?;
    assert_eq!(app.their_titles(), ["Work"]);
    Ok(())
}

#[tokio::test]
async fn an_article_that_went_to_instapaper_meanwhile_does_not_come_back_into_a_folder_only_here(
) -> TestResult {
    let app = App::new().await?;
    let local = app
        .act(|t, _| folders::create(t, "Mine", Residence::Local))
        .await?
        .id;
    let mut new = NewItem::new(Origin::Url, Residence::Local, app.now());
    new.url = Some(PAGE.to_owned());
    new.folder_id = Some(local);
    let Saved::New { item, .. } = app
        .act(move |t, now| save(t, &new, true, now, None))
        .await?
    else {
        return Err("the page was there".into());
    };
    let deleted = app.delete_a_folder(local, false).await?;
    assert!(app.act(move |t, now| send(t, item, None, now)).await?);

    app.undo_delete_a_folder(&deleted).await?;
    assert_eq!(app.item(item).await?.folder_id, None);
    Ok(())
}
