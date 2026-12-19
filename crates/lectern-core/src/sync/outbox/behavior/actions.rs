// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What each action does here and adds to the queue, and what it joins.

use super::*;

async fn every_action(app: &App, item: ItemId) -> TestResult<FolderId> {
    let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
    app.act(move |t, now| {
        move_item(t, item, Destination::Folder(folder), now)?;
        like(t, item, true, now)?;
        let progress = Progress {
            percentage: 0.5,
            timestamp: now,
        };
        record_progress(t, item, progress, now)?;
        let tag = create_tag(t, "Rust", now)?;
        add_tag(t, item, tag, now)
    })
    .await?;
    Ok(folder)
}

#[tokio::test]
async fn each_action_changes_the_library_at_once_and_reaches_instapaper_later() -> TestResult {
    let (app, item) = App::with_page().await?;
    let folder = every_action(&app, item).await?;

    let here = app.item(item).await?;
    assert_eq!((here.folder_id, here.liked), (Some(folder), true));
    assert_eq!(here.progress.map(|progress| progress.percentage), Some(0.5));
    assert_eq!(app.tags_of(item).await?, ["Rust"]);
    let queue = [
        "create_folder",
        "move",
        "like",
        "progress",
        "create_tag",
        "add_tag",
    ];
    assert_eq!(app.queue().await?, queue);
    assert_eq!(app.calls(), []);

    assert_eq!(app.push_all().await?, 6);
    app.assert_same().await?;
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.notices(), []);
    let calls = [
        Endpoint::CreateFolder,
        Endpoint::MoveBookmark,
        Endpoint::LikeBookmark,
        Endpoint::UpdateBookmark,
        Endpoint::CreateTag,
        Endpoint::TagBookmark,
    ];
    assert_eq!(app.endpoints(), calls);
    Ok(())
}

#[tokio::test]
async fn with_the_switch_off_the_actions_wait_and_nothing_is_called() -> TestResult {
    let (app, item) = App::with_page().await?;
    account::set_sync(&app.library, false).await?;
    app.act(move |t, now| {
        move_item(t, item, Destination::Archive, now)?;
        like(t, item, true, now)
    })
    .await?;
    let (local, _) = app.save("https://example.org/only-here").await?;
    assert_eq!(app.item(local).await?.residence, Residence::Local);
    assert_eq!(app.queue().await?, ["move", "like"]);

    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, Some(Stopped::NotSyncing));
    assert_eq!((pushed.sent, pushed.waiting), (0, 2));
    assert_eq!(app.calls(), []);

    account::set_sync(&app.library, true).await?;
    assert_eq!(app.push_all().await?, 2);
    app.assert_same().await
}

#[tokio::test]
async fn with_the_account_disconnected_the_actions_wait() -> TestResult {
    let (app, item) = App::with_page().await?;
    account::disconnect(&app.library).await?;
    app.act(move |t, now| like(t, item, true, now)).await?;
    let (local, _) = app.save("https://example.org/only-here").await?;
    assert_eq!(app.item(local).await?.residence, Residence::Local);
    assert_eq!(app.push().await?.stopped, Some(Stopped::NotSyncing));
    assert_eq!(app.calls(), []);

    app.connect().await?;
    assert_eq!(app.push_all().await?, 1);
    app.assert_same().await
}

#[tokio::test]
async fn what_is_only_in_lectern_never_enters_the_queue() -> TestResult {
    let app = App::new().await?;
    let mut new = NewItem::new(Origin::Url, Residence::Instapaper, app.now());
    new.url = Some(PAGE.to_owned());
    let saved = app
        .act(move |t, now| {
            let folder = folders::create(t, "Mine", Residence::Local)?;
            new.folder_id = Some(folder.id);
            save(t, &new, true, now, None)
        })
        .await?;
    let Saved::New { item, undo } = saved else {
        return Err("it was there already".into());
    };
    app.act(move |t, now| {
        move_item(t, item, Destination::Archive, now)?;
        like(t, item, true, now)?;
        let tag = tags::create(t, "Mine")?;
        add_tag(t, item, tag, now)?;
        remove_tag(t, item, tag, now)?;
        rename_tag(t, tag, "Ours", now)?;
        undo_save(t, &undo, now)
    })
    .await?;
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.count().await?, 0);
    Ok(())
}

#[tokio::test]
async fn a_page_already_in_the_library_is_not_saved_again() -> TestResult {
    let (app, item) = App::with_page().await?;
    app.act(move |t, now| move_item(t, item, Destination::Archive, now))
        .await?;
    app.push_all().await?;
    let place = Place {
        archived: true,
        folder_id: None,
    };
    assert_eq!(
        app.try_save(PAGE, None).await?,
        Saved::Already { item, place }
    );
    assert_eq!(app.queue().await?, [""; 0]);
    assert!(app.item(item).await?.archived);
    Ok(())
}

#[tokio::test]
async fn an_article_for_instapaper_does_not_go_into_a_folder_only_here() -> TestResult {
    let app = App::new().await?;
    let mut new = NewItem::new(Origin::Url, Residence::Local, app.now());
    new.url = Some(PAGE.to_owned());
    let saved = app
        .act(move |t, now| {
            new.folder_id = Some(folders::create(t, "Mine", Residence::Local)?.id);
            save(t, &new, false, now, None)
        })
        .await;
    assert_eq!(saved, Err(LibraryError::LocalFolder));
    assert_eq!(app.count().await?, 0);
    Ok(())
}

#[tokio::test]
async fn of_the_actions_on_one_thing_the_last_is_sent() -> TestResult {
    let (app, item) = App::with_page().await?;
    app.act(move |t, now| {
        let rust = tags::create(t, "Rust")?;
        let gtk = tags::create(t, "GTK")?;
        like(t, item, true, now)?;
        move_item(t, item, Destination::Archive, now)?;
        add_tag(t, item, rust, now)?;
        add_tag(t, item, gtk, now)?;
        for percentage in [0.1, 0.2, 0.3] {
            let timestamp = now;
            record_progress(
                t,
                item,
                Progress {
                    percentage,
                    timestamp,
                },
                now,
            )?;
        }
        remove_tag(t, item, rust, now)?;
        move_item(t, item, Destination::ToRead, now)?;
        like(t, item, false, now)
    })
    .await?;
    let queue = ["add_tag", "progress", "remove_tag", "move", "like"];
    assert_eq!(app.queue().await?, queue);

    // The unlike is sent, though nothing was liked there.
    app.push_all().await?;
    let calls = app.calls();
    let id = app.item(item).await?.remote_id.ok_or("no bookmark")?;
    assert!(calls.contains(&Call::UnlikeBookmark(id)));
    assert!(calls.contains(&Call::MoveBookmark(id, remote::MoveTarget::Home)));
    app.assert_same().await
}

#[tokio::test]
async fn a_save_carries_the_place_and_the_tags() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    app.act(move |t, now| {
        let tag = create_tag(t, "Rust", now)?;
        add_tag(t, item, tag, now)?;
        move_item(t, item, Destination::Archive, now)?;
        like(t, item, true, now)
    })
    .await?;
    app.push_all().await?;
    // The save also made the tag, so its creation has nothing to send.
    let calls = [Endpoint::SaveBookmark, Endpoint::LikeBookmark];
    assert_eq!(app.endpoints(), calls);
    app.assert_same().await?;
    assert!(app.item(item).await?.remote_id.is_some());
    Ok(())
}

#[tokio::test]
async fn what_is_taken_back_before_the_save_leaves_is_not_sent() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    app.act(move |t, now| {
        let tag = tags::create(t, "Rust")?;
        add_tag(t, item, tag, now)?;
        like(t, item, true, now)?;
        move_item(t, item, Destination::Archive, now)?;
        move_item(t, item, Destination::ToRead, now)?;
        like(t, item, false, now)?;
        remove_tag(t, item, tag, now)
    })
    .await?;
    assert_eq!(app.queue().await?, ["save"]);
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::SaveBookmark]);
    app.assert_same().await
}

#[tokio::test]
async fn an_article_only_here_can_be_sent_whole() -> TestResult {
    let app = App::new().await?;
    account::set_sync(&app.library, false).await?;
    let (item, _) = app.save(PAGE).await?;
    app.act(move |t, now| {
        move_item(t, item, Destination::Archive, now)?;
        like(t, item, true, now)?;
        let tag = tags::create(t, "Rust")?;
        add_tag(t, item, tag, now)?;
        record_progress(
            t,
            item,
            Progress {
                percentage: 0.5,
                timestamp: now,
            },
            now,
        )
    })
    .await?;
    let goes = |t: &mut Transaction<'_>, now| send(t, ItemId(1), None, now);
    assert_eq!(item, ItemId(1));
    assert!(!app.act(goes).await?, "the switch is off");
    account::set_sync(&app.library, true).await?;
    assert!(app.act(goes).await?);
    assert!(!app.act(goes).await?, "it lives there already");
    app.push_all().await?;
    assert!(app
        .bookmark(PAGE)
        .is_some_and(|there| there.archived && there.liked));
    app.assert_same().await
}

#[tokio::test]
async fn the_folders_keep_their_order() -> TestResult {
    let app = App::new().await?;
    app.act(|t, now| {
        let ids: Vec<FolderId> = ["A", "B", "C"]
            .into_iter()
            .map(|title| create_folder(t, title, now).map(|folder| folder.id))
            .collect::<Result<_, _>>()?;
        reorder_folders(t, &[ids[0], ids[2], ids[1]], now)?;
        reorder_folders(t, &[ids[2], ids[0], ids[1]], now)
    })
    .await?;
    assert_eq!(app.queue().await?.len(), 4);
    app.push_all().await?;
    let titles: Vec<String> = app.server.folders().into_iter().map(|f| f.title).collect();
    assert_eq!(titles, ["C", "A", "B"]);
    app.assert_same().await
}

#[tokio::test]
async fn a_tag_is_renamed_there_only_if_instapaper_knows_it() -> TestResult {
    let app = App::new().await?;
    let known = app.act(|t, now| create_tag(t, "Rust", now)).await?;
    app.push_all().await?;
    app.calls();
    app.act(move |t, now| {
        rename_tag(t, known, "GTK", now)?;
        rename_tag(t, known, "Rustlang", now)?;
        assert!(!rename_tag(t, known, "Rustlang", now)?);
        let mine = tags::create(t, "Mine")?;
        rename_tag(t, mine, "Ours", now)
    })
    .await?;
    assert_eq!(app.queue().await?, ["rename_tag"]);
    app.push_all().await?;
    let names: Vec<String> = app.server.tags().into_iter().map(|tag| tag.name).collect();
    assert_eq!(names, ["Rustlang"]);
    Ok(())
}

#[tokio::test]
async fn the_rename_of_a_tag_never_created_goes_with_its_creation() -> TestResult {
    let app = App::new().await?;
    let tag = app.act(|t, now| create_tag(t, "Rust", now)).await?;
    app.act(move |t, now| rename_tag(t, tag, "GTK", now))
        .await?;
    app.push_all().await?;
    assert_eq!(app.calls(), [Call::CreateTag("GTK".to_owned())]);
    assert_eq!(app.queue().await?, [""; 0]);
    Ok(())
}

// --- What an action says of itself ------------------------------------------------

fn theirs(id: i64, title: &str) -> remote::Folder {
    remote::Folder {
        id: remote::FolderId(id),
        title: title.to_owned(),
        slug: title.to_lowercase(),
        position: 0,
        public: false,
        count: 0,
    }
}

fn delete_folder(remote_id: Option<i64>, title: &str) -> Action {
    Action::DeleteFolder {
        folder: FolderId(1),
        title: title.to_owned(),
        remote_id: remote_id.map(remote::FolderId),
    }
}

#[test]
fn a_delete_of_a_folder_with_its_id_deletes_that_folder_and_no_other() {
    let delete = delete_folder(Some(7), "Work");
    assert!(delete.deletes_folder(&theirs(7, "Work")));
    // The title does not count when the id is known.
    assert!(delete.deletes_folder(&theirs(7, "Another")));
    assert!(!delete.deletes_folder(&theirs(8, "Work")));
}

#[test]
fn a_delete_of_a_folder_with_no_id_finds_it_by_its_title_whatever_the_case() {
    let delete = delete_folder(None, " Work ");
    assert!(delete.deletes_folder(&theirs(7, "Work")));
    assert!(delete.deletes_folder(&theirs(8, "wORK")));
    assert!(!delete.deletes_folder(&theirs(7, "Play")));
}

#[test]
fn only_the_delete_of_a_folder_deletes_a_folder() {
    let item = ItemId(1);
    let tag = QueuedTag {
        id: TagId(1),
        name: "Work".to_owned(),
        remote_id: None,
    };
    let others = [
        Action::CreateFolder {
            folder: FolderId(1),
        },
        Action::ReorderFolders {},
        Action::CreateTag { tag: tag.clone() },
        Action::RenameTag { tag: tag.clone() },
        Action::Like { item, liked: true },
        Action::AddTag { item, tag },
    ];
    for other in others {
        assert!(!other.deletes_folder(&theirs(1, "Work")), "{other:?}");
    }
}

#[test]
fn an_action_on_a_tag_or_on_a_folder_has_no_item_and_changes_no_field() {
    let tag = QueuedTag {
        id: TagId(1),
        name: "Work".to_owned(),
        remote_id: None,
    };
    let none = [
        Action::CreateTag { tag: tag.clone() },
        Action::RenameTag { tag },
        Action::CreateFolder {
            folder: FolderId(1),
        },
        delete_folder(None, "Work"),
        Action::ReorderFolders {},
    ];
    for action in none {
        assert_eq!(action.item(), None, "{action:?}");
        assert_eq!(action.fields(), [], "{action:?}");
    }
    let item = ItemId(4);
    assert_eq!(Action::Like { item, liked: true }.item(), Some(item));
    assert_eq!(Action::Like { item, liked: true }.fields(), [Field::Liked]);
}

#[tokio::test]
async fn a_save_with_no_url_is_refused_and_leaves_nothing() -> TestResult {
    let app = App::new().await?;
    let new = NewItem::new(Origin::Url, Residence::Instapaper, app.now());
    let refused = app.act(move |t, now| save(t, &new, false, now, None)).await;
    assert!(refused.is_err());
    assert_eq!(app.count().await?, 0);
    assert_eq!(app.queue().await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn a_new_article_has_no_bookmark_of_its_own_whatever_the_item_says() -> TestResult {
    let app = App::new().await?;
    let mut new = NewItem::new(Origin::Url, Residence::Instapaper, app.now());
    new.url = Some(PAGE.to_owned());
    new.remote_id = Some(BookmarkId(999));
    let Saved::New { item, .. } = app
        .act(move |t, now| save(t, &new, false, now, None))
        .await?
    else {
        return Err("it was there already".into());
    };
    assert_eq!(app.item(item).await?.remote_id, None);
    app.push_all().await?;
    app.assert_same().await
}

#[tokio::test]
async fn an_article_with_no_url_is_not_sent_without_its_file() -> TestResult {
    let app = App::new().await?;
    let mut new = NewItem::new(Origin::Document, Residence::Local, app.now());
    new.title = Some("Notes".to_owned());
    let (item, _) = app.act(move |t, _| items::upsert(t, &new)).await?;
    let refused = app.act(move |t, now| send(t, item, None, now)).await;
    assert!(refused.is_err());
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.item(item).await?.residence, Residence::Local);
    // With its file it goes.
    let file = File {
        name: "notes.md",
        bytes: b"# Notes",
    };
    assert!(
        app.act(move |t, now| send(t, item, Some(file), now))
            .await?
    );
    assert_eq!(app.queue().await?[0], "upload");
    Ok(())
}

#[tokio::test]
async fn joining_the_rows_of_an_item_again_keeps_its_save_before_its_delete() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    app.act(move |t, now| {
        let delete = Action::Delete {
            item,
            url: Some(PAGE.to_owned()),
        };
        queue::add(t, &delete, None, now, None)?;
        queue::join_again(t, item)
    })
    .await?;
    assert_eq!(app.queue().await?, ["save", "delete"]);
    Ok(())
}

#[tokio::test]
async fn the_rows_of_a_gone_item_are_those_with_no_bookmark_and_only_when_it_is_gone() -> TestResult
{
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    let (known, _) = app.save("https://example.org/known").await?;
    let rows = app
        .act(move |t, now| {
            let like = Action::Like { item, liked: true };
            let one = queue::add(t, &like, Some((item, None)), now, None)?;
            let like = Action::Like {
                item: known,
                liked: true,
            };
            let two = queue::add(t, &like, Some((known, Some(BookmarkId(5)))), now, None)?;
            // While they are there, the items are not gone.
            assert_eq!(queue::of_gone(t, item)?, []);
            assert_eq!(queue::of_gone(t, known)?, []);
            items::delete(t, item)?;
            items::delete(t, known)?;
            Ok((one, two))
        })
        .await?;
    let gone = app
        .act(move |t, _| {
            let ids = |item| -> Result<Vec<i64>, LibraryError> {
                Ok(queue::of_gone(t, item)?.iter().map(|row| row.id).collect())
            };
            Ok((ids(item)?, ids(known)?))
        })
        .await?;
    // Its save and its like have no bookmark; the like that knows one is another's.
    assert!(gone.0.contains(&rows.0));
    assert!(!gone.1.contains(&rows.1));
    Ok(())
}

#[tokio::test]
async fn a_row_put_back_is_as_it_was_with_its_id_its_tries_and_its_mark() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    let back = app
        .act(move |t, now| {
            let like = Action::Like { item, liked: true };
            let id = queue::add(t, &like, Some((item, Some(BookmarkId(5)))), now, None)?;
            queue::put_off(t, id, 3, now.as_second() + 600)?;
            queue::set_sent(t, id, Some(now.as_second()))?;
            let row = queue::get(t, id)?.ok_or(LibraryError::NotFound)?;
            queue::remove(t, id)?;
            queue::put_back(t, &row, Some(item), Some(BookmarkId(5)), None)?;
            let again = queue::get(t, id)?.ok_or(LibraryError::NotFound)?;
            Ok((row, again))
        })
        .await?;
    assert_eq!(back.0, back.1);
    assert_eq!(back.1.attempts, 3);
    assert!(back.1.sent_at.is_some());
    Ok(())
}

#[tokio::test]
async fn the_bookmark_of_an_item_is_given_to_the_rows_that_have_none() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    let known = app
        .act(move |t, now| {
            let like = Action::Like { item, liked: true };
            let one = queue::add(t, &like, Some((item, Some(BookmarkId(5)))), now, None)?;
            queue::set_bookmark(t, item, BookmarkId(9))?;
            Ok(queue::get(t, one)?.map(|row| row.remote_id))
        })
        .await?;
    assert_eq!(known, Some(Some(BookmarkId(5))));
    Ok(())
}

#[tokio::test]
async fn a_tag_and_a_folder_made_with_the_switch_off_stay_only_here() -> TestResult {
    let app = App::new().await?;
    account::set_sync(&app.library, false).await?;
    app.act(|t, now| create_tag(t, "Mine", now)).await?;
    let folder = app.act(|t, now| create_folder(t, "Mine", now)).await?;
    assert_eq!(folder.residence, Residence::Local);
    assert_eq!(app.queue().await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn two_tags_renamed_keep_a_rename_each() -> TestResult {
    let app = App::new().await?;
    app.server
        .add_bookmark(NewBookmark::url(PAGE).tagged("One"));
    app.server
        .add_bookmark(NewBookmark::url("https://example.org/b").tagged("Two"));
    app.pull().await?;
    app.advance(60);
    app.act(|t, now| {
        let one = tags::find_by_name(t, "One")?
            .ok_or(LibraryError::NotFound)?
            .id;
        let two = tags::find_by_name(t, "Two")?
            .ok_or(LibraryError::NotFound)?
            .id;
        rename_tag(t, one, "Uno", now)?;
        rename_tag(t, two, "Dos", now)?;
        rename_tag(t, one, "Eins", now)?;
        Ok(())
    })
    .await?;
    assert_eq!(app.queue().await?, ["rename_tag", "rename_tag"]);
    app.push_all().await?;
    let mut names: Vec<String> = app.server.tags().into_iter().map(|tag| tag.name).collect();
    names.sort();
    assert_eq!(names, ["Dos", "Eins"]);
    Ok(())
}
