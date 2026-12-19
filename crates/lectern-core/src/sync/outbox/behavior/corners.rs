// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the push does with the rows that the user's own actions do not leave in
//! the queue: those of another version of Lectern, those whose article or tag
//! is gone, and those that wait for what failed. Each test here began as a rule
//! of the push that no other test noticed when it was broken.

use super::*;
use crate::instapaper::fake::Step;
use crate::instapaper::types::{SaveRequest, TagName, TagRef};
use crate::instapaper::{ApiError, TagsApi};
use crate::library::content::{self, Text};
use crate::library::types::ContentSource;
use crate::net::RequestFailure;

const HOUR: i64 = 3600;

/// The page that Instapaper knows by two URLs.
const REDIRECTED: &str = "https://example.org/redirected";

/// Puts a row in the queue as the library never would.
async fn enqueue(
    app: &App,
    action: Action,
    item: Option<(ItemId, Option<BookmarkId>)>,
) -> TestResult {
    app.act(move |t, now| queue::add(t, &action, item, now, None))
        .await?;
    Ok(())
}

/// Holds back the rows of this action for an hour.
async fn hold(app: &App, action: &'static str) -> TestResult {
    let until = app.now().as_second() + HOUR;
    app.act(move |t, _| {
        t.execute(
            "UPDATE outbox SET not_before = ?1 WHERE action = ?2",
            rusqlite::params![until, action],
        )?;
        Ok(())
    })
    .await?;
    Ok(())
}

/// What a pull that does not know the outbox does: it brings the bookmarks.
async fn bring_without_joining(app: &App) -> TestResult {
    let bookmarks = app.server.bookmarks();
    app.act(move |t, _| {
        for bookmark in &bookmarks {
            take_bookmark(t, bookmark)?;
        }
        Ok(())
    })
    .await?;
    Ok(())
}

// --- The report ------------------------------------------------------------------

#[tokio::test]
async fn the_push_tells_when_the_next_row_put_off_may_go_and_a_row_due_now_is_not_that(
) -> TestResult {
    let (app, _) = account().await?;
    let (item, _) = app.save_held(NEW, Some(HOUR)).await?;
    app.act(move |t, now| like(t, item, true, now)).await?;
    // The like is due this very second, and waits for the save all the same.
    let now = app.now().as_second();
    app.act(move |t, _| {
        t.execute(
            "UPDATE outbox SET not_before = ?1 WHERE action = 'like'",
            [now],
        )?;
        Ok(())
    })
    .await?;
    let pushed = app.push().await?;
    assert_eq!(pushed.sent, 0);
    assert_eq!(pushed.waiting, 2);
    assert_eq!(pushed.next, Some(at(now + HOUR)));
    assert_eq!(app.calls(), []);
    Ok(())
}

// --- A row that goes round and round -----------------------------------------------

#[tokio::test]
async fn a_creation_that_is_not_found_and_not_read_is_looked_for_three_times_and_put_off(
) -> TestResult {
    let app = App::new().await?;
    app.act(|t, now| create_folder(t, "Work", now)).await?;
    let sent = app.now().as_second();
    app.act(move |t, _| {
        t.execute("UPDATE outbox SET sent_at = ?1", [sent])?;
        Ok(())
    })
    .await?;
    // The list says it is not there, and the creation is never read.
    let unread = vec![Step::Fail(ApiError::InvalidResponse); 8];
    app.server.script_on(Endpoint::CreateFolder, unread);
    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, None);
    let list = Endpoint::ListFolders;
    let create = Endpoint::CreateFolder;
    // One look at the start, and each time after it that the creation failed.
    assert_eq!(
        app.endpoints(),
        [list, create, list, create, list, create, list]
    );
    let row = Row {
        attempts: 1,
        not_before: Some(sent + 60),
        sent_at: None,
        ..untouched_folder()
    };
    assert_eq!(app.rows().await?, [row]);
    Ok(())
}

fn untouched_folder() -> Row {
    Row {
        action: "create_folder".to_owned(),
        attempts: 0,
        not_before: None,
        sent_at: None,
    }
}

// --- A save that the pull joined behind the push's back -----------------------------

#[tokio::test]
async fn a_push_joins_a_save_with_the_bookmark_that_a_pull_brought_and_did_not_join() -> TestResult
{
    let app = App::new().await?;
    let (gone, _) = app.save(PAGE).await?;
    let request = SaveRequest {
        url: Some(PAGE.to_owned()),
        ..SaveRequest::default()
    };
    app.server.other_app().save_bookmark(&request).await?;
    bring_without_joining(&app).await?;
    assert_eq!(app.count().await?, 2);

    app.push_all().await?;
    let kept = app.item_of(PAGE).await?;
    assert_eq!(app.notices(), [Notice::Merged { gone, kept }]);
    // It says where the article is, and does not save the page again.
    assert_eq!(app.endpoints(), [Endpoint::MoveBookmark]);
    assert_eq!(app.count().await?, 1);
    app.sync().await
}

// --- A row that the library refuses ---------------------------------------------------

#[tokio::test]
async fn what_a_row_refused_by_the_library_told_is_not_told() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.upload().await?;
    app.act(move |t, now| like(t, item, true, now)).await?;
    // The refusal of the file is written, and then the rows that went with the
    // upload cannot leave.
    app.sql(
        "CREATE TRIGGER stuck BEFORE DELETE ON outbox WHEN OLD.action = 'like'
         BEGIN SELECT RAISE(ABORT, 'stuck'); END;",
    )
    .await?;
    app.server.script_on(
        Endpoint::UploadBookmark,
        [Step::Fail(ApiError::BadRequest {
            message: "Invalid".to_owned(),
        })],
    );
    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, None);
    // Nothing of it was written, and nobody was told.
    assert_eq!(app.notices(), []);
    assert_eq!(app.item(item).await?.residence, Residence::Instapaper);
    let rows = app.rows().await?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].attempts, 1);
    Ok(())
}

// --- A row that waits for what is not there yet ---------------------------------------

#[tokio::test]
async fn a_move_waits_for_its_folder_to_have_its_id_there() -> TestResult {
    let (app, item) = account().await?;
    let folder = app.act(|t, now| create_folder(t, "Fresh", now)).await?.id;
    app.act(move |t, now| move_item(t, item, Destination::Folder(folder), now))
        .await?;
    hold(&app, "create_folder").await?;
    let pushed = app.push().await?;
    assert_eq!((pushed.sent, pushed.stopped), (0, None));
    assert_eq!(app.endpoints(), []);
    assert_eq!(app.queue().await?, ["create_folder", "move"]);
    assert!(!app.pulls_all().await?);

    app.advance(HOUR as u64 + 1);
    app.sync().await?;
    let bookmark = app.bookmark(PAGE).ok_or("no bookmark")?;
    let there = app.server.folders();
    let fresh = there.iter().find(|folder| folder.title == "Fresh");
    assert_eq!(bookmark.folder_id, fresh.map(|folder| folder.id));
    Ok(())
}

#[tokio::test]
async fn the_rename_of_a_tag_waits_for_the_creation_of_the_tag() -> TestResult {
    let app = App::new().await?;
    let tag = app.act(|t, now| create_tag(t, "Rust", now)).await?;
    app.act(move |t, now| rename_tag(t, tag, "GTK", now))
        .await?;
    hold(&app, "create_tag").await?;
    app.push().await?;
    assert_eq!(app.endpoints(), []);
    assert_eq!(app.queue().await?, ["create_tag", "rename_tag"]);

    app.advance(HOUR as u64 + 1);
    app.push_all().await?;
    assert_eq!(app.calls(), [Call::CreateTag("GTK".to_owned())]);
    assert_eq!(app.queue().await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn the_rename_of_a_tag_that_is_gone_is_dropped_with_a_whole_pull() -> TestResult {
    let app = App::new().await?;
    let ghost = QueuedTag {
        id: TagId(999),
        name: "Ghost".to_owned(),
        remote_id: None,
    };
    enqueue(&app, Action::RenameTag { tag: ghost }, None).await?;
    assert!(!app.pulls_all().await?);
    let pushed = app.push().await?;
    assert_eq!((pushed.sent, pushed.waiting), (0, 0));
    assert_eq!(app.calls(), []);
    assert!(app.pulls_all().await?);
    Ok(())
}

#[tokio::test]
async fn a_row_that_needs_a_save_nobody_has_queued_is_dropped_with_a_whole_pull() -> TestResult {
    let (app, item) = account().await?;
    // Instapaper never had it, and nothing is going to save it.
    let action = Action::Like { item, liked: true };
    enqueue(&app, action, Some((item, None))).await?;
    assert!(!app.pulls_all().await?);
    let pushed = app.push().await?;
    assert_eq!((pushed.sent, pushed.waiting), (0, 0));
    assert_eq!(app.calls(), []);
    assert!(app.pulls_all().await?);
    Ok(())
}

#[tokio::test]
async fn a_row_that_lectern_cannot_read_does_not_take_the_article_whose_save_is_queued(
) -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save_held(PAGE, Some(HOUR)).await?;
    app.act(move |t, _| {
        t.execute(
            "INSERT INTO outbox (item_id, action, data, created_at)
             VALUES (?1, 'launch', '{}', 0)",
            [item],
        )?;
        Ok(())
    })
    .await?;
    app.push().await?;
    // The save is still to go: the article is not kept only here.
    let unreadable = Notice::Unreadable {
        action: "launch".to_owned(),
    };
    assert_eq!(app.notices(), [unreadable]);
    assert_eq!(app.item(item).await?.residence, Residence::Instapaper);
    assert_eq!(app.queue().await?, ["save"]);
    app.advance(HOUR as u64 + 1);
    app.sync().await?;
    assert!(app.item(item).await?.remote_id.is_some());
    Ok(())
}

// --- Folders and their order ------------------------------------------------------------

#[tokio::test]
async fn a_creation_of_a_folder_only_here_is_dropped_and_nothing_is_sent() -> TestResult {
    let app = App::new().await?;
    let folder = app
        .act(|t, _| folders::create(t, "Mine", Residence::Local))
        .await?
        .id;
    enqueue(&app, Action::CreateFolder { folder }, None).await?;
    let pushed = app.push().await?;
    assert_eq!((pushed.sent, pushed.waiting), (0, 0));
    assert_eq!(app.calls(), []);
    Ok(())
}

#[tokio::test]
async fn the_order_of_the_folders_waits_for_the_creations_before_it_and_not_for_those_after_it(
) -> TestResult {
    let app = App::new().await?;
    app.act(|t, now| {
        let a = create_folder(t, "A", now)?.id;
        let b = create_folder(t, "B", now)?.id;
        reorder_folders(t, &[b, a], now)
    })
    .await?;
    hold(&app, "create_folder").await?;
    app.push().await?;
    assert_eq!(app.endpoints(), []);
    assert_eq!(
        app.queue().await?,
        ["create_folder", "create_folder", "reorder_folders"]
    );
    app.advance(HOUR as u64 + 1);
    app.sync().await?;
    let titles: Vec<String> = app.server.folders().into_iter().map(|f| f.title).collect();
    assert_eq!(titles, ["B", "A"]);

    // A creation queued after the order does not hold it back.
    let (app, _) = account().await?;
    app.act(|t, now| {
        let listed = folders::list(t)?;
        let order: Vec<FolderId> = listed.iter().rev().map(|folder| folder.id).collect();
        reorder_folders(t, &order, now)?;
        create_folder(t, "Late", now).map(drop)
    })
    .await?;
    hold(&app, "create_folder").await?;
    app.push().await?;
    assert_eq!(app.endpoints().len(), 1);
    Ok(())
}

#[tokio::test]
async fn an_order_of_no_folder_the_account_has_is_not_sent() -> TestResult {
    let app = App::new().await?;
    enqueue(&app, Action::ReorderFolders {}, None).await?;
    let pushed = app.push().await?;
    assert_eq!((pushed.sent, pushed.waiting), (0, 0));
    assert_eq!(app.calls(), []);
    Ok(())
}

// --- A tag whose name is the only thing the row knows --------------------------------------

#[tokio::test]
async fn a_tag_added_by_a_name_that_the_library_knows_goes_by_its_id() -> TestResult {
    let (app, _) = account().await?;
    app.server
        .add_bookmark(NewBookmark::url("https://example.org/two"));
    app.pull().await?;
    let two = app.item_of("https://example.org/two").await?;
    let old = app.server.tags()[0].id;
    // The id of the tag in the row is of one that is no more.
    let gone = QueuedTag {
        id: TagId(999),
        name: "Old".to_owned(),
        remote_id: None,
    };
    let action = Action::AddTag {
        item: two,
        tag: gone,
    };
    let bookmark = app.item(two).await?.remote_id;
    enqueue(&app, action, Some((two, bookmark))).await?;
    app.push_all().await?;
    let calls = app.calls();
    let Some(Call::TagBookmark(_, request)) = calls.first() else {
        return Err(format!("no tag request in {calls:?}").into());
    };
    assert_eq!(request.add_tags, [TagRef::Id(old)]);
    Ok(())
}

#[tokio::test]
async fn a_tag_created_after_it_was_renamed_is_looked_for_by_the_name_it_went_with() -> TestResult {
    let app = App::new().await?;
    let tag = app.act(|t, now| create_tag(t, "Alpha", now)).await?;
    // Renamed here with no row for it, so that the row still says "Alpha".
    app.act(move |t, _| tags::rename(t, tag, "Beta")).await?;
    let lost = Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::CreateTag, [lost]);
    app.push().await?;
    assert_eq!(app.calls(), [Call::CreateTag("Beta".to_owned())]);

    app.advance(120);
    app.push_all().await?;
    // The list has "Beta", which is the tag, and it is not created again.
    assert_eq!(app.calls(), [Call::ListTags]);
    assert_eq!(app.server.tags().len(), 1);
    let known = app.act(move |t, _| tags::get(t, tag)).await?;
    assert!(known.remote_id.is_some());
    Ok(())
}

// --- A save -----------------------------------------------------------------------------

#[tokio::test]
async fn an_upload_whose_file_is_not_in_the_queue_is_dropped_with_a_whole_pull() -> TestResult {
    let app = App::new().await?;
    app.upload().await?;
    app.sql("UPDATE outbox SET attachment = NULL").await?;
    assert!(!app.pulls_all().await?);
    let pushed = app.push().await?;
    assert_eq!((pushed.sent, pushed.waiting), (0, 0));
    assert_eq!(app.calls(), []);
    assert!(app.pulls_all().await?);
    Ok(())
}

#[tokio::test]
async fn a_save_carries_the_title_of_its_article() -> TestResult {
    let app = App::new().await?;
    let mut item = NewItem::new(Origin::Url, Residence::Local, app.now());
    item.url = Some(PAGE.to_owned());
    item.title = Some("A page".to_owned());
    app.act(move |t, now| save(t, &item, false, now, None))
        .await?;
    app.push_all().await?;
    let calls = app.calls();
    let Some(Call::SaveBookmark(request)) = calls.first() else {
        return Err(format!("no save in {calls:?}").into());
    };
    assert_eq!(request.title.as_deref(), Some("A page"));
    Ok(())
}

#[tokio::test]
async fn a_save_for_an_article_that_has_its_bookmark_or_stays_here_sends_nothing() -> TestResult {
    let (app, item) = account().await?;
    // The bookmark is there already.
    enqueue(
        &app,
        Action::Save {
            item,
            url: None,
            refused: 0,
        },
        Some((item, None)),
    )
    .await?;
    // And this one stays only in Lectern.
    let mut mine = NewItem::new(Origin::Url, Residence::Local, app.now());
    mine.url = Some(NEW.to_owned());
    let (here, _) = app.act(move |t, _| items::upsert(t, &mine)).await?;
    enqueue(
        &app,
        Action::Save {
            item: here,
            url: None,
            refused: 0,
        },
        Some((here, None)),
    )
    .await?;
    let pushed = app.push().await?;
    assert_eq!((pushed.sent, pushed.waiting), (0, 0));
    assert_eq!(app.calls(), []);
    Ok(())
}

#[tokio::test]
async fn a_save_that_may_have_arrived_waits_until_a_pull_ended_after_it_left() -> TestResult {
    let app = App::new().await?;
    app.save(PAGE).await?;
    assert!(app.cut_push(Endpoint::SaveBookmark).await?);
    app.calls();
    let sent = app.now().as_second();
    // A pull that ended in the same second may be older than the request.
    app.act(move |t, _| {
        t.execute("UPDATE sync_state SET pulled_at = ?1", [sent])?;
        Ok(())
    })
    .await?;
    assert_eq!(app.push_all().await?, 0);
    assert_eq!(app.calls(), []);
    app.act(move |t, _| {
        t.execute("UPDATE sync_state SET pulled_at = ?1", [sent + 1])?;
        Ok(())
    })
    .await?;
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::SaveBookmark]);
    Ok(())
}

#[tokio::test]
async fn a_save_marked_after_the_clock_goes_again() -> TestResult {
    let app = App::new().await?;
    app.save(PAGE).await?;
    // The clock was put back since the request left.
    let ahead = app.now().as_second() + 1000;
    app.act(move |t, _| {
        t.execute("UPDATE outbox SET sent_at = ?1", [ahead])?;
        Ok(())
    })
    .await?;
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::SaveBookmark]);
    Ok(())
}

#[tokio::test]
async fn a_save_waits_for_an_older_delete_of_its_own_article_whatever_the_url() -> TestResult {
    let app = App::new().await?;
    // The first article of the library is the one that this delete is of.
    let delete = Action::Delete {
        item: ItemId(1),
        url: None,
    };
    enqueue(&app, delete, None).await?;
    hold(&app, "delete").await?;
    let (item, _) = app.save(PAGE).await?;
    assert_eq!(item, ItemId(1));
    app.push().await?;
    assert_eq!(app.endpoints(), []);
    assert_eq!(app.queue().await?, ["delete", "save"]);
    Ok(())
}

#[tokio::test]
async fn an_upload_does_not_wait_for_the_delete_of_another_article_that_had_no_url_either(
) -> TestResult {
    let app = App::new().await?;
    let delete = Action::Delete {
        item: ItemId(500),
        url: None,
    };
    enqueue(&app, delete, None).await?;
    hold(&app, "delete").await?;
    app.upload().await?;
    app.push().await?;
    assert_eq!(app.endpoints(), [Endpoint::UploadBookmark]);
    Ok(())
}

// --- The tags of an article ----------------------------------------------------------------

#[tokio::test]
async fn a_tag_put_off_does_not_go_with_the_others_of_its_article() -> TestResult {
    let (app, item) = App::with_page().await?;
    app.act(move |t, now| {
        let first = tags::create(t, "First")?;
        add_tag(t, item, first, now)?;
        let second = tags::create(t, "Second")?;
        add_tag(t, item, second, now)
    })
    .await?;
    let later = app.now().as_second() + HOUR;
    app.act(move |t, _| {
        t.execute(
            "UPDATE outbox SET not_before = ?1 WHERE id = (SELECT max(id) FROM outbox)",
            [later],
        )?;
        Ok(())
    })
    .await?;
    app.push_all().await?;
    let calls = app.calls();
    let Some(Call::TagBookmark(_, request)) = calls.first() else {
        return Err(format!("no tag request in {calls:?}").into());
    };
    assert_eq!(request.add_tags, [TagRef::Name("First".to_owned())]);
    assert_eq!(app.queue().await?, ["add_tag"]);
    Ok(())
}

#[tokio::test]
async fn a_tag_that_the_account_knows_goes_by_its_id_and_the_removal_of_one_it_lost_is_dropped(
) -> TestResult {
    let (app, item) = account().await?;
    app.server
        .add_bookmark(NewBookmark::url("https://example.org/two"));
    app.pull().await?;
    let two = app.item_of("https://example.org/two").await?;
    let old = app.server.tags()[0].id;
    app.act(move |t, now| {
        let known = tags::find_by_name(t, "Old")?.ok_or(LibraryError::NotFound)?;
        add_tag(t, two, known.id, now)
    })
    .await?;
    app.push_all().await?;
    let calls = app.calls();
    let Some(Call::TagBookmark(_, request)) = calls.first() else {
        return Err(format!("no tag request in {calls:?}").into());
    };
    assert_eq!(request.add_tags, [TagRef::Id(old)]);

    // Another app deletes the tag from the account while the user takes it off.
    app.act(move |t, now| {
        let known = tags::find_by_name(t, "Old")?.ok_or(LibraryError::NotFound)?;
        remove_tag(t, item, known.id, now)
    })
    .await?;
    app.server.remove_tag(old)?;
    assert!(!app.pulls_all().await?);
    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, None);
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.notices(), []);
    assert!(app.pulls_all().await?);
    Ok(())
}

// --- A folder or a tag that has an id already --------------------------------------------

fn server_failure() -> ApiError {
    ApiError::Server {
        status: 500,
        retry_after: None,
    }
}

fn bad_request() -> ApiError {
    ApiError::BadRequest {
        message: "Invalid".to_owned(),
    }
}

#[tokio::test]
async fn the_id_of_a_folder_made_as_it_was_deleted_goes_to_its_own_delete_only() -> TestResult {
    let app = App::new().await?;
    let other = app.act(|t, now| create_folder(t, "Other", now)).await?.id;
    // It may have arrived, and then it is deleted: nobody knows its id.
    app.server
        .script_on(Endpoint::CreateFolder, [Step::Fail(server_failure())]);
    app.push().await?;
    app.act(move |t, now| delete_folder(t, other, now, None))
        .await?;
    hold(&app, "delete_folder").await?;

    // A creation that is on its way while the folder is deleted.
    let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
    let mut held = app.server.hold_next(Endpoint::CreateFolder);
    let (pushed, deleted) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        let delete = move |t: &mut Transaction<'_>, now| delete_folder(t, folder, now, None);
        let deleted = app.act(delete).await;
        held.release();
        deleted
    });
    deleted?;
    pushed?;
    // Its delete went with the id, and the other one is still to find its folder.
    let actions = app.actions().await?;
    let waiting = Action::DeleteFolder {
        folder: other,
        title: "Other".to_owned(),
        remote_id: None,
    };
    assert_eq!(actions, [waiting]);
    Ok(())
}

#[tokio::test]
async fn the_tags_that_went_with_a_request_whose_first_row_was_undone_did_arrive() -> TestResult {
    let (app, item) = App::with_page().await?;
    let first = app
        .act(move |t, now| {
            let first = tags::create(t, "First")?;
            add_tag(t, item, first, now)?;
            let second = tags::create(t, "Second")?;
            add_tag(t, item, second, now)?;
            Ok(first)
        })
        .await?;
    let mut held = app.server.hold_next(Endpoint::TagBookmark);
    let (pushed, acted) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        // Both tags are on their way: the user takes the first one off.
        let acted = app.act(move |t, now| remove_tag(t, item, first, now)).await;
        held.release();
        acted
    });
    acted?;
    pushed?;
    // The request with both, the look for the tag that was taken off, and the
    // removal: nothing of the second one is sent again.
    let tag = Endpoint::TagBookmark;
    assert_eq!(app.endpoints(), [tag, Endpoint::ListTags, tag]);
    assert_eq!(app.queue().await?, [""; 0]);
    app.sync().await
}

#[tokio::test]
async fn a_tag_that_the_account_lost_is_asked_about_once() -> TestResult {
    let (app, _) = account().await?;
    app.server
        .add_bookmark(NewBookmark::url("https://example.org/two"));
    app.pull().await?;
    let two = app.item_of("https://example.org/two").await?;
    let old = app.server.tags()[0].id;
    let known = app
        .act(move |t, now| {
            let known = tags::find_by_name(t, "Old")?.ok_or(LibraryError::NotFound)?;
            add_tag(t, two, known.id, now)?;
            Ok(known.id)
        })
        .await?;
    app.server.remove_tag(old)?;
    // The account says no both times, whatever the tag.
    let steps = [Step::Fail(bad_request()), Step::Fail(bad_request())];
    app.server.script_on(Endpoint::TagBookmark, steps);
    app.push_all().await?;
    let tag = Endpoint::TagBookmark;
    let list = Endpoint::ListTags;
    assert_eq!(app.endpoints(), [tag, list, tag, list]);
    let action = Action::AddTag {
        item: two,
        tag: QueuedTag {
            id: known,
            name: "Old".to_owned(),
            remote_id: Some(old),
        },
    };
    assert_eq!(
        app.notices(),
        [Notice::Refused {
            action,
            reason: Refusal::Gone
        }]
    );
    Ok(())
}

#[tokio::test]
async fn a_tag_that_the_account_has_under_the_name_of_another_is_left_to_the_pull() -> TestResult {
    let app = App::new().await?;
    let theirs = app.server.add_tag("Alpha");
    app.pull().await?;
    app.server.other_app().rename_tag(theirs, "Beta").await?;
    // Instapaper answers with the tag that has that name, and it is another one here.
    app.act(|t, now| create_tag(t, "Beta", now)).await?;
    app.push_all().await?;
    assert_eq!(app.notices(), []);
    assert_eq!(app.queue().await?, [""; 0]);
    Ok(())
}

// --- An article that the pull and the save made twice ------------------------------------------

#[tokio::test]
async fn an_article_joined_to_another_keeps_what_the_user_did_while_its_save_was_on_its_way(
) -> TestResult {
    let (app, kept) = App::with_page().await?;
    app.server.redirect(REDIRECTED, PAGE);
    app.act(move |t, now| like(t, kept, true, now)).await?;
    // The like of the other article is put off, and will be taken back.
    hold(&app, "like").await?;
    let (gone, _) = app.save(REDIRECTED).await?;
    let mut held = app.server.hold_next(Endpoint::SaveBookmark);
    let later = app.now().as_second() + HOUR;
    let (pushed, acted) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        let acted = app
            .act(move |t, now| {
                like(t, gone, false, now)?;
                move_item(t, gone, Destination::Archive, now)?;
                t.execute(
                    "UPDATE outbox SET not_before = ?1 WHERE not_before IS NULL AND action <> 'save'",
                    [later],
                )?;
                Ok(())
            })
            .await;
        held.release();
        acted
    });
    acted?;
    pushed?;
    assert_eq!(app.notices(), [Notice::Merged { gone, kept }]);
    // The rows of the article are those of the one that stays, and the older
    // like of it is not to be sent after the newer one.
    let actions = app.actions().await?;
    let unlike = Action::Like {
        item: kept,
        liked: false,
    };
    let archive = Action::Move {
        item: kept,
        to: Destination::Archive,
    };
    assert_eq!(actions, [unlike, archive]);
    let item = app.item(kept).await?;
    assert!(!item.liked && item.archived);

    app.advance(HOUR as u64 + 1);
    app.sync().await
}

#[tokio::test]
async fn a_move_of_the_article_that_stays_after_the_save_is_not_taken_back_by_it() -> TestResult {
    let (app, kept) = App::with_page().await?;
    app.server.redirect(REDIRECTED, PAGE);
    let (gone, _) = app.save(REDIRECTED).await?;
    app.act(move |t, now| move_item(t, kept, Destination::Archive, now))
        .await?;
    app.push_all().await?;
    assert_eq!(app.notices(), [Notice::Merged { gone, kept }]);
    assert!(app.item(kept).await?.archived);
    assert!(app.bookmark(PAGE).is_some_and(|there| there.archived));
    app.sync().await
}

#[tokio::test]
async fn a_delete_of_a_bookmark_that_a_save_answers_with_never_goes_whichever_is_older(
) -> TestResult {
    let (app, old) = App::with_page().await?;
    app.server.redirect(REDIRECTED, PAGE);
    // The user deletes the article and saves the same page by another address,
    // while the delete is held back.
    let wait = app.now().as_second() + HOUR;
    app.act(move |t, now| delete(t, old, now, Some(at(wait))))
        .await?;
    let (_, _) = app.save(REDIRECTED).await?;
    app.push_all().await?;
    // The delete would have deleted the article just saved.
    assert_eq!(app.endpoints(), [Endpoint::SaveBookmark]);
    assert_eq!(app.queue().await?, [""; 0]);
    assert!(app.bookmark(PAGE).is_some());

    // One that comes after the save would delete it as well: the article that
    // the user has is the one that stays.
    let (app, old) = App::with_page().await?;
    app.server.redirect(REDIRECTED, PAGE);
    let (mine, _) = app.save(REDIRECTED).await?;
    app.act(move |t, now| delete(t, old, now, None)).await?;
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::SaveBookmark]);
    assert!(app.bookmark(PAGE).is_some());
    assert_eq!(app.ids().await?, [mine]);
    assert_eq!(app.queue().await?, [""; 0]);
    assert!(app.pulls_all().await?);
    app.sync().await
}

#[tokio::test]
async fn an_article_whose_save_was_never_answered_keeps_what_the_user_did_when_the_pull_brings_its_bookmark(
) -> TestResult {
    let app = App::new().await?;
    app.server.add_folder("Work");
    app.pull().await?;
    let folder = app.act(|t, _| folders::list(t)).await?[0].id;
    let (item, _) = app.save(PAGE).await?;
    let mine = app
        .act(move |t, now| {
            let tag = tags::create(t, "Mine")?;
            add_tag(t, item, tag, now)?;
            content::mark_unavailable(t, item, ContentSource::Local, now)?;
            Ok(tag)
        })
        .await?;
    // The save arrives with the tag, and its answer is lost.
    let lost = Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [lost]);
    app.push().await?;
    app.advance(60);
    // Another app reads it up to a point, long before the user does.
    let id = app.bookmark(PAGE).ok_or("it did not arrive")?.id;
    let before = remote::Progress {
        percentage: 0.2,
        timestamp: at(app.now().as_second() - 30),
    };
    let request = remote::UpdateRequest {
        progress: Some(before),
        ..remote::UpdateRequest::default()
    };
    app.server.other_app().update_bookmark(id, &request).await?;
    app.act(move |t, now| {
        remove_tag(t, item, mine, now)?;
        like(t, item, true, now)?;
        move_item(t, item, Destination::Folder(folder), now)?;
        let timestamp = now;
        let progress = Progress {
            percentage: 0.5,
            timestamp,
        };
        record_progress(t, item, progress, now)
    })
    .await?;
    app.advance(60);

    let notices = app.pull().await?;
    // The bookmark is the article's own: the same id, no second article, and
    // the screen is told that the one brought is the first.
    assert!(
        matches!(&notices[..], [Notice::Merged { kept, .. }] if *kept == item),
        "{notices:?}"
    );
    assert_eq!(app.count().await?, 1);
    assert_eq!(app.item_of(PAGE).await?, item);
    let adopted = app.item(item).await?;
    assert_eq!(adopted.remote_id, Some(id));
    assert!(adopted.liked);
    assert_eq!(adopted.folder_id, Some(folder));
    assert_eq!(
        adopted.progress.map(|progress| progress.percentage),
        Some(0.5)
    );
    assert_eq!(app.tags_of(item).await?, [""; 0]);
    let text = app.act(move |t, _| content::get(t, item)).await?;
    assert_eq!(text, Text::NotFetched);
    app.sync().await?;
    assert_eq!(app.tags_of(item).await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn an_article_adopted_by_its_save_takes_the_rows_of_the_item_that_a_pull_brought(
) -> TestResult {
    let app = App::new().await?;
    app.server.add_bookmark(NewBookmark::url(PAGE));
    app.server.redirect(REDIRECTED, PAGE);
    let (item, _) = app.save(REDIRECTED).await?;
    let lost = Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [lost]);
    app.push().await?;
    app.advance(60);
    // The pull brings the bookmark as another item: its URL is not the one saved.
    app.pull().await?;
    let brought = app.item_of(PAGE).await?;
    assert!(brought > item);
    app.act(move |t, now| like(t, brought, true, now)).await?;
    hold(&app, "like").await?;
    app.advance(60);
    app.push_all().await?;

    let notice = Notice::Merged {
        gone: brought,
        kept: item,
    };
    assert_eq!(app.notices(), [notice]);
    assert_eq!(app.ids().await?, [item]);
    assert!(app.item(item).await?.liked);
    assert_eq!(app.actions().await?, [Action::Like { item, liked: true }]);
    Ok(())
}

// --- An article deleted while its save was on its way --------------------------------------------

#[tokio::test]
async fn a_bookmark_that_an_older_article_had_is_not_deleted_with_the_article_just_deleted(
) -> TestResult {
    let (app, kept) = App::with_page().await?;
    app.server.redirect(REDIRECTED, PAGE);
    let (gone, _) = app.save(REDIRECTED).await?;
    let mut held = app.server.hold_next(Endpoint::SaveBookmark);
    let wait = app.now().as_second() + HOUR;
    let (pushed, deleted) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        // The delete is held back, as the facade does for an undo.
        let delete = move |t: &mut Transaction<'_>, now| delete(t, gone, now, Some(at(wait)));
        let deleted = app.act(delete).await;
        held.release();
        deleted
    });
    deleted?;
    pushed?;
    // The bookmark was the one of the article that was there before.
    assert_eq!(app.endpoints(), [Endpoint::SaveBookmark]);
    assert_eq!(app.ids().await?, [kept]);
    assert!(app.bookmark(PAGE).is_some());
    assert_eq!(app.queue().await?, [""; 0]);
    assert!(app.pulls_all().await?);
    app.sync().await
}

#[tokio::test]
async fn a_bookmark_that_the_pull_brings_after_the_article_was_deleted_is_deleted_with_nobody_having_seen_it(
) -> TestResult {
    let app = App::new().await?;
    let (gone, _) = app.save(PAGE).await?;
    let lost = Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [lost]);
    app.push().await?;
    app.calls();
    app.act(move |t, now| delete(t, gone, now, None)).await?;
    app.advance(60);
    // The bookmark is the one of the save, and the article is not back.
    let notices = app.pull().await?;
    assert_eq!(notices, []);
    assert_eq!(app.count().await?, 0);
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::DeleteBookmark]);
    assert_eq!(app.server.bookmarks(), []);
    app.sync().await
}

#[tokio::test]
async fn an_article_that_the_pull_brought_by_another_address_is_not_deleted_with_the_copy_deleted(
) -> TestResult {
    let app = App::new().await?;
    app.server.redirect(REDIRECTED, PAGE);
    app.server.add_bookmark(NewBookmark::url(PAGE));
    let (gone, _) = app.save(REDIRECTED).await?;
    let lost = Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [lost]);
    app.push().await?;
    app.act(move |t, now| delete(t, gone, now, None)).await?;
    app.advance(60);
    // The pull brings the bookmark, and the user likes it before the next push.
    app.pull().await?;
    let brought = app.item_of(PAGE).await?;
    app.act(move |t, now| like(t, brought, true, now)).await?;
    app.calls();
    app.push_all().await?;
    // What the user sees and likes is not deleted, and the like goes.
    assert_eq!(
        app.endpoints(),
        [Endpoint::SaveBookmark, Endpoint::LikeBookmark]
    );
    assert_eq!(app.ids().await?, [brought]);
    assert!(app.bookmark(PAGE).is_some_and(|there| there.liked));
    assert_eq!(app.notices(), []);
    assert_eq!(app.queue().await?, [""; 0]);
    assert!(app.pulls_all().await?);
    app.sync().await
}

#[tokio::test]
async fn an_article_that_the_user_saved_by_another_address_is_not_deleted_with_the_one_deleted(
) -> TestResult {
    let app = App::new().await?;
    app.server.redirect(REDIRECTED, PAGE);
    let (gone, _) = app.save(PAGE).await?;
    let lost = Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [lost]);
    app.push().await?;
    app.act(move |t, now| delete(t, gone, now, None)).await?;
    // The page again, by another address: Instapaper answers with the same bookmark.
    let (again, _) = app.save(REDIRECTED).await?;
    app.advance(60);
    app.push_all().await?;
    assert!(app.item(again).await?.remote_id.is_some());
    app.advance(60);
    app.pull().await?;
    app.push_all().await?;
    assert_eq!(app.ids().await?, [again]);
    assert!(app.bookmark(PAGE).is_some());
    Ok(())
}

#[tokio::test]
async fn an_article_adopted_takes_what_the_user_did_to_the_two_items_and_the_last_word_stays(
) -> TestResult {
    let app = App::new().await?;
    app.server.add_bookmark(NewBookmark::url(PAGE));
    app.server.redirect(REDIRECTED, PAGE);
    let (item, _) = app.save(REDIRECTED).await?;
    let lost = Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [lost]);
    app.push().await?;
    app.advance(60);
    app.pull().await?;
    let brought = app.item_of(PAGE).await?;
    // The user likes the one and then, as it is another item, unlikes the other.
    app.act(move |t, now| like(t, item, true, now)).await?;
    app.act(move |t, now| like(t, brought, false, now)).await?;
    hold(&app, "like").await?;
    app.advance(60);
    app.push_all().await?;
    assert_eq!(app.ids().await?, [item]);
    assert!(!app.item(item).await?.liked);
    assert_eq!(app.actions().await?, [Action::Like { item, liked: false }]);
    Ok(())
}

#[tokio::test]
async fn an_article_adopted_goes_to_to_read_when_the_folder_it_was_moved_to_is_only_here(
) -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
    app.act(move |t, now| move_item(t, item, Destination::Folder(folder), now))
        .await?;
    let lost = Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [lost]);
    app.server
        .script_on(Endpoint::CreateFolder, [Step::Fail(bad_request())]);
    app.push().await?;
    // Instapaper does not take the folder, and it stays only here.
    app.act(move |t, _| folders::make_local(t, folder)).await?;
    app.advance(60);
    app.pull().await?;
    assert_eq!(app.count().await?, 1);
    let adopted = app.item(item).await?;
    assert_eq!(adopted.folder_id, None);
    assert!(adopted.remote_id.is_some());
    Ok(())
}

#[tokio::test]
async fn a_save_never_sent_is_joined_with_the_bookmark_that_the_pull_brought_and_says_so(
) -> TestResult {
    let app = App::new().await?;
    let (gone, _) = app.save(PAGE).await?;
    app.act(move |t, now| move_item(t, gone, Destination::Archive, now))
        .await?;
    let request = SaveRequest {
        url: Some(PAGE.to_owned()),
        ..SaveRequest::default()
    };
    app.server.other_app().save_bookmark(&request).await?;
    let notices = app.pull().await?;
    let kept = app.item_of(PAGE).await?;
    assert_eq!(notices, [Notice::Merged { gone, kept }]);
    // One move says where it is, in place of the save and of the older move.
    assert_eq!(app.queue().await?, ["move"]);
    assert!(app.pulls_all().await?);
    Ok(())
}

#[tokio::test]
async fn a_save_row_of_an_article_that_has_its_bookmark_is_left_for_the_push() -> TestResult {
    let (app, item) = account().await?;
    enqueue(
        &app,
        Action::Save {
            item,
            url: None,
            refused: 0,
        },
        Some((item, None)),
    )
    .await?;
    let notices = app.pull().await?;
    assert_eq!(notices, []);
    assert_eq!(app.queue().await?, ["save"]);
    Ok(())
}

#[tokio::test]
async fn a_save_that_did_not_arrive_is_sent_again_after_its_article_was_deleted() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    let lost = Step::Fail(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [lost]);
    app.push().await?;
    app.calls();
    app.act(move |t, now| delete(t, item, now, None)).await?;
    app.advance(60);
    app.pull().await?;
    app.push_all().await?;
    // The page, which is the one that the row remembers, and then its delete.
    assert_eq!(
        app.endpoints(),
        [Endpoint::SaveBookmark, Endpoint::DeleteBookmark]
    );
    assert_eq!(app.server.bookmarks(), []);
    app.sync().await
}

#[tokio::test]
async fn a_save_whose_first_request_may_have_arrived_and_is_joined_in_the_list_keeps_the_older_article(
) -> TestResult {
    let (app, kept) = App::with_page().await?;
    app.server.redirect(REDIRECTED, PAGE);
    let (gone, _) = app.save(REDIRECTED).await?;
    let lost = Step::Fail(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [lost]);
    app.push().await?;
    app.advance(60);
    app.pull().await?;
    app.push_all().await?;
    // The article that was there is the one that stays.
    assert_eq!(app.notices(), [Notice::Merged { gone, kept }]);
    assert_eq!(app.ids().await?, [kept]);
    app.sync().await
}

#[tokio::test]
async fn a_save_on_its_way_for_the_first_time_is_joined_with_a_bookmark_that_came_meanwhile(
) -> TestResult {
    let app = App::new().await?;
    app.server.redirect(REDIRECTED, PAGE);
    app.server.add_bookmark(NewBookmark::url(PAGE));
    let (gone, _) = app.save(REDIRECTED).await?;
    let mut held = app.server.hold_next(Endpoint::SaveBookmark);
    let (pushed, pulled) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        let pulled = app.pull().await;
        held.release();
        pulled
    });
    pulled?;
    pushed?;
    let kept = app.item_of(PAGE).await?;
    assert_eq!(app.notices(), [Notice::Merged { gone, kept }]);
    assert_eq!(app.ids().await?, [kept]);
    Ok(())
}

// --- The tags that an answer lists ----------------------------------------------------------------

#[tokio::test]
async fn a_tag_put_on_while_the_answer_is_on_its_way_is_not_undone_by_it() -> TestResult {
    let (app, item) = account().await?;
    app.act(move |t, now| {
        let first = tags::create(t, "First")?;
        add_tag(t, item, first, now)
    })
    .await?;
    let mut held = app.server.hold_next(Endpoint::TagBookmark);
    let later = app.now().as_second() + HOUR;
    let (pushed, acted) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        let acted = app
            .act(move |t, now| {
                let second = tags::create(t, "Second")?;
                add_tag(t, item, second, now)?;
                t.execute("UPDATE outbox SET not_before = ?1", [later])?;
                Ok(())
            })
            .await;
        held.release();
        acted
    });
    acted?;
    pushed?;
    assert_eq!(app.tags_of(item).await?, ["First", "Old", "Second"]);
    app.advance(HOUR as u64 + 1);
    app.sync().await?;
    assert_eq!(app.tags_of(item).await?, ["First", "Old", "Second"]);
    Ok(())
}

#[tokio::test]
async fn a_tag_taken_off_while_the_answer_is_on_its_way_is_not_undone_by_it() -> TestResult {
    let (app, item) = account().await?;
    let old = app
        .act(move |t, now| {
            let first = tags::create(t, "First")?;
            add_tag(t, item, first, now)?;
            Ok(tags::find_by_name(t, "Old")?
                .ok_or(LibraryError::NotFound)?
                .id)
        })
        .await?;
    let mut held = app.server.hold_next(Endpoint::TagBookmark);
    let later = app.now().as_second() + HOUR;
    let (pushed, acted) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        let acted = app
            .act(move |t, now| {
                remove_tag(t, item, old, now)?;
                t.execute("UPDATE outbox SET not_before = ?1", [later])?;
                Ok(())
            })
            .await;
        held.release();
        acted
    });
    acted?;
    pushed?;
    assert_eq!(app.tags_of(item).await?, ["First"]);
    app.advance(HOUR as u64 + 1);
    app.sync().await?;
    assert_eq!(app.tags_of(item).await?, ["First"]);
    Ok(())
}

// --- The failures, one by one ---------------------------------------------------------------------

#[tokio::test]
async fn the_rows_that_wait_for_a_save_are_not_put_off_with_it() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    app.act(move |t, now| {
        let tag = tags::create(t, "Mine")?;
        add_tag(t, item, tag, now)?;
        move_item(t, item, Destination::Archive, now)?;
        like(t, item, true, now)
    })
    .await?;
    app.server
        .script_on(Endpoint::SaveBookmark, [Step::Fail(server_failure())]);
    app.push().await?;
    let rows = app.rows().await?;
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].attempts, 1);
    assert!(rows[1..]
        .iter()
        .all(|row| row.attempts == 0 && row.not_before.is_none()));
    Ok(())
}

#[tokio::test]
async fn the_rows_that_went_with_a_save_that_is_refused_for_good_leave_with_the_article(
) -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.upload().await?;
    app.act(move |t, now| {
        let tag = tags::create(t, "Mine")?;
        add_tag(t, item, tag, now)?;
        move_item(t, item, Destination::Archive, now)?;
        like(t, item, true, now)
    })
    .await?;
    hold(&app, "like").await?;
    app.server.script_on(
        Endpoint::UploadBookmark,
        [Step::Fail(ApiError::UnsupportedUpload)],
    );
    app.push().await?;
    // The article stays only here, and nothing more is said or sent of it.
    let reason = Refusal::UnsupportedFile;
    assert_eq!(app.notices(), [Notice::OnlyHere { item, reason }]);
    assert_eq!(app.item(item).await?.residence, Residence::Local);
    assert_eq!(app.queue().await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn what_waits_for_the_delete_of_an_article_that_stayed_only_here_leaves_with_it() -> TestResult
{
    let app = App::new().await?;
    let (item, _) = app.upload().await?;
    let lost = Step::Fail(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::UploadBookmark, [lost]);
    app.push().await?;
    // Deleted while nobody knows whether the file arrived.
    let wait = app.now().as_second() + HOUR;
    app.act(move |t, now| delete(t, item, now, Some(at(wait))))
        .await?;
    app.advance(60);
    app.pull().await?;
    app.server.script_on(
        Endpoint::UploadBookmark,
        [Step::Fail(ApiError::UnsupportedUpload)],
    );
    app.push().await?;
    assert_eq!(app.notices(), []);
    assert_eq!(app.queue().await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn a_list_that_instapaper_refuses_is_a_failure_and_not_a_refusal() -> TestResult {
    let app = App::new().await?;
    app.act(|t, now| create_tag(t, "Mine", now)).await?;
    let lost = Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::CreateTag, [lost]);
    app.server
        .script_on(Endpoint::ListTags, [Step::Fail(bad_request())]);
    app.push().await?;
    app.advance(60);
    app.push().await?;
    assert_eq!(app.notices(), []);
    let rows = app.rows().await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].attempts, 2);
    Ok(())
}

#[tokio::test]
async fn a_creation_that_cannot_be_read_and_is_not_in_the_list_is_made_again() -> TestResult {
    let app = App::new().await?;
    let tag = app.act(|t, now| create_tag(t, "Mine", now)).await?;
    let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
    let unread = Step::Fail(ApiError::InvalidResponse);
    app.server.script_on(Endpoint::CreateTag, [unread.clone()]);
    app.server.script_on(Endpoint::CreateFolder, [unread]);
    app.push_all().await?;
    assert_eq!(app.notices(), []);
    let known = app.act(move |t, _| tags::get(t, tag)).await?;
    assert!(known.remote_id.is_some());
    let made = app.act(move |t, _| folders::get(t, folder)).await?;
    assert!(made.remote_id.is_some());
    Ok(())
}

#[tokio::test]
async fn the_delete_of_a_folder_with_no_id_that_the_account_does_not_have_asks_for_a_whole_pull(
) -> TestResult {
    let app = App::new().await?;
    let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
    app.server
        .script_on(Endpoint::CreateFolder, [Step::Fail(server_failure())]);
    app.push().await?;
    app.act(move |t, now| delete_folder(t, folder, now, None))
        .await?;
    app.advance(60);
    app.push_all().await?;
    assert_eq!(app.queue().await?, [""; 0]);
    assert!(app.pulls_all().await?);
    Ok(())
}

#[tokio::test]
async fn a_save_carries_the_name_that_a_tag_has_now() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    let tag = app
        .act(move |t, now| {
            let tag = tags::create(t, "Alpha")?;
            add_tag(t, item, tag, now)?;
            Ok(tag)
        })
        .await?;
    // Renamed here with no row for it, so that the row still says "Alpha".
    app.act(move |t, _| tags::rename(t, tag, "Beta")).await?;
    app.push_all().await?;
    let calls = app.calls();
    let Some(Call::SaveBookmark(request)) = calls.first() else {
        return Err(format!("no save in {calls:?}").into());
    };
    let beta = TagName {
        name: "Beta".to_owned(),
    };
    assert_eq!(request.tags, [beta]);
    Ok(())
}

#[tokio::test]
async fn the_rename_of_a_tag_waits_also_for_the_request_that_names_it_to_the_account() -> TestResult
{
    let (app, item) = App::with_page().await?;
    app.act(move |t, now| {
        let tag = tags::create(t, "Rust")?;
        add_tag(t, item, tag, now)?;
        rename_tag(t, tag, "GTK", now).map(drop)
    })
    .await?;
    hold(&app, "add_tag").await?;
    app.push().await?;
    assert_eq!(app.endpoints(), []);
    assert_eq!(app.queue().await?, ["add_tag", "rename_tag"]);

    app.advance(HOUR as u64 + 1);
    app.sync().await?;
    let names: Vec<String> = app.server.tags().into_iter().map(|tag| tag.name).collect();
    assert_eq!(names, ["GTK"]);
    Ok(())
}
