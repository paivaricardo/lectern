// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is written with each answer.

use super::*;
use crate::instapaper::fake::Step;
use crate::instapaper::types::{MoveTarget, TagName, TagRef, TagsRequest};
use crate::instapaper::{ApiError, FoldersApi, TagsApi};
use crate::library::content::{self, Text};
use crate::library::types::ContentSource;

const REDIRECTED: &str = "https://example.org/r";

const BAD_STATUS: ApiError = ApiError::Server {
    status: 500,
    retry_after: None,
};

#[tokio::test]
async fn a_save_of_a_page_known_by_another_url_becomes_one_with_it() -> TestResult {
    let (app, kept) = App::with_page().await?;
    app.server.redirect(REDIRECTED, PAGE);
    app.act(move |t, now| {
        like(t, kept, true, now)?;
        move_item(t, kept, Destination::Archive, now)
    })
    .await?;
    let (gone, undo) = app.save(REDIRECTED).await?;
    app.act(move |t, now| {
        let tag = tags::create(t, "Rust")?;
        add_tag(t, gone, tag, now)?;
        let timestamp = now;
        record_progress(
            t,
            gone,
            Progress {
                percentage: 0.5,
                timestamp,
            },
            now,
        )
    })
    .await?;
    app.push_all().await?;

    assert_eq!(app.notices(), [Notice::Merged { gone, kept }]);
    assert_eq!(app.item(gone).await, Err(LibraryError::NotFound));
    let item = app.item(kept).await?;
    assert!(
        item.liked && !item.archived,
        "the save is later than the archiving"
    );
    assert_eq!(item.progress.map(|progress| progress.percentage), Some(0.5));
    assert_eq!(app.tags_of(kept).await?, ["Rust"]);
    app.assert_same().await?;

    // It was there before the save: an undo leaves it.
    let unsaved = app.act(move |t, now| undo_save(t, &undo, now)).await?;
    assert_eq!(unsaved, Unsaved::Kept);
    assert_eq!(app.count().await?, 1);
    Ok(())
}

#[tokio::test]
async fn an_action_put_off_is_not_undone_by_a_later_save_of_the_same_page() -> TestResult {
    let (app, kept) = App::with_page().await?;
    app.server.redirect(REDIRECTED, PAGE);
    app.act(move |t, now| {
        move_item(t, kept, Destination::Archive, now)?;
        like(t, kept, true, now)
    })
    .await?;
    let (gone, _) = app.save(REDIRECTED).await?;
    app.act(move |t, now| like(t, gone, false, now)).await?;
    // The move waits, and the rest goes.
    app.server.fail_next_on(Endpoint::MoveBookmark, BAD_STATUS);
    app.push_all().await?;
    app.notices();
    assert_eq!(app.queue().await?, [""; 0], "the save came after the move");
    assert!(!app.item(kept).await?.archived);
    assert!(
        app.item(kept).await?.liked,
        "the later save says nothing of the like"
    );
    app.sync().await
}

#[tokio::test]
async fn a_save_takes_the_title_of_the_answer_and_replaces_none() -> TestResult {
    let app = App::new().await?;
    let known = remote::SaveRequest {
        url: Some(PAGE.to_owned()),
        title: Some("What Instapaper calls it".to_owned()),
        ..remote::SaveRequest::default()
    };
    app.server.other_app().save_bookmark(&known).await?;
    let (item, _) = app.save(PAGE).await?;
    assert_eq!(app.item(item).await?.title, None);
    app.push_all().await?;
    let title = app.item(item).await?.title;
    assert_eq!(title.as_deref(), Some("What Instapaper calls it"));

    let other = "https://example.org/blank";
    let blank = remote::SaveRequest {
        url: Some(other.to_owned()),
        title: Some("  ".to_owned()),
        ..remote::SaveRequest::default()
    };
    app.server.other_app().save_bookmark(&blank).await?;
    let (item, _) = app.save(other).await?;
    app.push_all().await?;
    assert_eq!(app.item(item).await?.title, None);
    Ok(())
}

#[tokio::test]
async fn the_mark_of_no_text_leaves_with_the_first_answer() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    app.act(move |t, now| content::mark_unavailable(t, item, ContentSource::Local, now))
        .await?;
    app.push_all().await?;
    let text = app.act(move |t, _| content::get(t, item)).await?;
    assert_eq!(text, Text::NotFetched);
    Ok(())
}

#[tokio::test]
async fn the_newer_progress_of_another_app_stays() -> TestResult {
    let (app, item) = App::with_page().await?;
    let id = app.item(item).await?.remote_id.ok_or("no bookmark")?;
    let mine = Progress {
        percentage: 0.2,
        timestamp: app.now(),
    };
    app.act(move |t, now| record_progress(t, item, mine, now))
        .await?;
    app.advance(60);
    let theirs = remote::Progress {
        percentage: 0.8,
        timestamp: app.now(),
    };
    let request = remote::UpdateRequest {
        progress: Some(theirs),
        ..remote::UpdateRequest::default()
    };
    app.server.other_app().update_bookmark(id, &request).await?;
    app.push_all().await?;
    let here = app.item(item).await?.progress.ok_or("no progress")?;
    assert_eq!((here.percentage, here.timestamp), (0.8, theirs.timestamp));
    app.assert_same().await
}

#[tokio::test]
async fn the_tags_that_other_apps_gave_come_with_the_answer() -> TestResult {
    let (app, item) = App::with_page().await?;
    let id = app.item(item).await?.remote_id.ok_or("no bookmark")?;
    let request = TagsRequest {
        add_tags: vec![TagRef::Name("Theirs".to_owned())],
        ..TagsRequest::default()
    };
    app.server.other_app().tag_bookmark(id, &request).await?;
    app.act(move |t, now| {
        let tag = tags::create(t, "Mine")?;
        add_tag(t, item, tag, now)
    })
    .await?;
    app.push_all().await?;
    assert_eq!(app.tags_of(item).await?, ["Mine", "Theirs"]);
    app.assert_same().await
}

#[tokio::test]
async fn a_tag_put_on_while_an_answer_is_on_its_way_stays() -> TestResult {
    let (app, item) = App::with_page().await?;
    let tag = |name: &'static str| {
        move |t: &mut Transaction<'_>, now| {
            let tag = tags::create(t, name)?;
            add_tag(t, item, tag, now)
        }
    };
    app.act(tag("First")).await?;
    let mut held = app.server.hold_next(Endpoint::TagBookmark);
    let (pushed, acted) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        let acted = app.act(tag("Second")).await;
        assert_eq!(app.tags_of(item).await.unwrap(), ["First", "Second"]);
        held.release();
        acted
    });
    acted?;
    assert_eq!(pushed?.sent, 2);
    assert_eq!(app.tags_of(item).await?, ["First", "Second"]);
    app.assert_same().await
}

#[tokio::test]
async fn an_action_done_while_the_older_one_is_on_its_way_is_sent_too() -> TestResult {
    let (app, item) = App::with_page().await?;
    app.act(move |t, now| like(t, item, true, now)).await?;
    let mut held = app.server.hold_next(Endpoint::LikeBookmark);
    let (pushed, acted) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        let acted = app.act(move |t, now| like(t, item, false, now)).await;
        held.release();
        acted
    });
    acted?;
    assert_eq!(pushed?.waiting, 0);
    assert_eq!(
        app.endpoints(),
        [Endpoint::LikeBookmark, Endpoint::UnlikeBookmark]
    );
    app.assert_same().await
}

#[tokio::test]
async fn a_tag_goes_by_its_new_name_however_it_is_renamed() -> TestResult {
    let (app, item) = App::with_page().await?;
    let tag = app
        .act(move |t, now| {
            let tag = tags::create(t, "Rust")?;
            add_tag(t, item, tag, now)?;
            Ok(tag)
        })
        .await?;
    // The old name is on its way when the tag is renamed.
    let mut held = app.server.hold_next(Endpoint::TagBookmark);
    let (pushed, renamed) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        let renamed = app.act(move |t, now| rename_tag(t, tag, "GTK", now)).await;
        held.release();
        renamed
    });
    assert!(renamed?);
    pushed?;
    assert_eq!(app.tags_of(item).await?, ["GTK"]);
    let names: Vec<String> = app.server.tags().into_iter().map(|tag| tag.name).collect();
    assert_eq!(names, ["GTK"]);
    app.assert_same().await
}

// --- Creations ---------------------------------------------------------------

/// A folder and a tag that were never sent.
async fn new_lists(app: &App) -> TestResult<(FolderId, TagId)> {
    Ok(app
        .act(|t, now| {
            let folder = create_folder(t, "Work", now)?;
            Ok((folder.id, create_tag(t, "Rust", now)?))
        })
        .await?)
}

async fn assert_linked(app: &App, folder: FolderId, tag: TagId) -> TestResult {
    let (folder, tag) = app
        .act(move |t, _| Ok((folders::get(t, folder)?, tags::get(t, tag)?)))
        .await?;
    let folders: Vec<_> = app
        .server
        .folders()
        .into_iter()
        .map(|f| Some(f.id))
        .collect();
    let tags: Vec<_> = app
        .server
        .tags()
        .into_iter()
        .map(|tag| Some(tag.id))
        .collect();
    assert_eq!(
        (folders, tags),
        (vec![folder.remote_id], vec![tag.remote_id])
    );
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.notices(), []);
    Ok(())
}

#[tokio::test]
async fn a_creation_that_arrived_with_no_answer_is_found_in_the_list() -> TestResult {
    for error in [
        BAD_STATUS,
        ApiError::Network(crate::net::RequestFailure::Timeout),
        ApiError::InvalidResponse,
    ] {
        let app = App::new().await?;
        let (folder, tag) = new_lists(&app).await?;
        for endpoint in [Endpoint::CreateFolder, Endpoint::CreateTag] {
            app.server
                .script_on(endpoint, [Step::LoseAnswer(error.clone())]);
        }
        app.push().await?;
        app.advance(3600);
        app.push_all().await?;
        let calls = app.endpoints();
        for endpoint in [Endpoint::CreateFolder, Endpoint::CreateTag] {
            let sent = calls.iter().filter(|call| **call == endpoint).count();
            assert_eq!(sent, 1, "{endpoint:?} after {error}");
        }
        assert_linked(&app, folder, tag).await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_creation_that_did_not_arrive_is_sent_again_after_the_list() -> TestResult {
    let app = App::new().await?;
    let (folder, tag) = new_lists(&app).await?;
    for endpoint in [Endpoint::CreateFolder, Endpoint::CreateTag] {
        app.server.fail_next_on(endpoint, BAD_STATUS);
    }
    app.push().await?;
    app.advance(3600);
    app.calls();
    app.push_all().await?;
    let calls = [
        Endpoint::ListFolders,
        Endpoint::CreateFolder,
        Endpoint::ListTags,
        Endpoint::CreateTag,
    ];
    assert_eq!(app.endpoints(), calls);
    assert_linked(&app, folder, tag).await
}

#[tokio::test]
async fn a_name_that_the_account_already_has_is_taken() -> TestResult {
    let app = App::new().await?;
    let (folder, tag) = new_lists(&app).await?;
    let others = app.server.other_app();
    others.create_folder("WORK").await?;
    others.create_tag("rust").await?;
    app.push_all().await?;
    assert_linked(&app, folder, tag).await
}

#[tokio::test]
async fn a_folder_that_is_refused_stays_only_here() -> TestResult {
    let (app, item) = App::with_page().await?;
    let (folder, tag) = new_lists(&app).await?;
    app.act(move |t, now| move_item(t, item, Destination::Folder(folder), now))
        .await?;
    let refused = || ApiError::BadRequest {
        message: "Invalid title".to_owned(),
    };
    app.server.fail_next_on(Endpoint::CreateFolder, refused());
    app.server.fail_next_on(Endpoint::CreateTag, refused());
    app.push_all().await?;
    let notices = [
        Notice::FolderOnlyHere { folder },
        Notice::TagOnlyHere { tag },
    ];
    assert_eq!(app.notices(), notices);
    assert!(app.pulls_all().await?);
    let kept = app.act(move |t, _| folders::get(t, folder)).await?;
    assert_eq!((kept.residence, kept.remote_id), (Residence::Local, None));
    assert_eq!(
        app.item(item).await?.folder_id,
        None,
        "it lives on Instapaper"
    );
    assert!(app
        .act(move |t, _| tags::get(t, tag))
        .await?
        .remote_id
        .is_none());
    assert_eq!(app.queue().await?, [""; 0]);
    app.calls();
    app.push_all().await?;
    assert_eq!(app.calls(), [], "neither is sent again");
    app.assert_same().await
}

#[tokio::test]
async fn a_folder_that_a_pull_linked_first_is_not_created() -> TestResult {
    let app = App::new().await?;
    let (folder, tag) = new_lists(&app).await?;
    let others = app.server.other_app();
    others.create_folder("Work").await?;
    others.create_tag("Rust").await?;
    app.pull().await?;
    app.push_all().await?;
    assert_eq!(app.calls(), []);
    assert_linked(&app, folder, tag).await
}

#[tokio::test]
async fn a_new_folder_that_is_an_old_one_renamed_there_becomes_one_with_it() -> TestResult {
    let (app, item) = App::with_page().await?;
    let theirs = app.server.add_folder("Old");
    app.pull().await?;
    app.server.rename_folder(theirs, "Work")?;
    let folder = app
        .act(move |t, now| {
            let folder = create_folder(t, "Work", now)?.id;
            move_item(t, item, Destination::Folder(folder), now)?;
            Ok(folder)
        })
        .await?;
    app.push_all().await?;
    let gone = app.act(move |t, _| folders::get(t, folder)).await;
    assert_eq!(gone, Err(LibraryError::NotFound));
    assert_eq!(
        app.bookmark(PAGE).and_then(|there| there.folder_id),
        Some(theirs)
    );
    // The article is in the old folder here too, before any pull says so.
    let kept = app
        .act(move |t, _| folders::by_remote_id(t, theirs))
        .await?
        .ok_or("no such folder")?;
    assert_eq!(app.item(item).await?.folder_id, Some(kept.id));
    app.pull().await?;
    app.assert_same().await
}

#[tokio::test]
async fn a_folder_deleted_while_its_creation_is_on_its_way_is_deleted_there() -> TestResult {
    let app = App::new().await?;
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
    assert_eq!(pushed?.waiting, 0);
    assert_eq!(
        app.endpoints(),
        [Endpoint::CreateFolder, Endpoint::DeleteFolder]
    );
    app.assert_same().await
}

#[tokio::test]
async fn a_folder_of_unknown_creation_is_looked_for_before_it_is_deleted() -> TestResult {
    // Whether it arrived, and whether another app put something in it.
    for (arrives, used) in [(true, false), (true, true), (false, false)] {
        let (app, item) = App::with_page().await?;
        let id = app.item(item).await?.remote_id.ok_or("no bookmark")?;
        let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
        let step = if arrives {
            Step::LoseAnswer(BAD_STATUS)
        } else {
            Step::Fail(BAD_STATUS)
        };
        app.server.script_on(Endpoint::CreateFolder, [step]);
        app.push().await?;
        app.act(move |t, now| delete_folder(t, folder, now, None))
            .await?;
        if used {
            let there = app.server.folders()[0].id;
            let others = app.server.other_app();
            others.move_bookmark(id, MoveTarget::Folder(there)).await?;
        }
        app.push_all().await?;
        assert_eq!(app.queue().await?, [""; 0]);
        assert_eq!(app.server.folders().len(), usize::from(used));
        app.sync().await?;
    }
    Ok(())
}

// --- What is about something gone ---------------------------------------------

#[tokio::test]
async fn a_move_to_a_folder_that_is_gone_goes_to_to_read() -> TestResult {
    let (app, item) = App::with_page().await?;
    let theirs = app.server.add_folder("Work");
    app.pull().await?;
    app.act(move |t, now| {
        let folder = folders::by_remote_id(t, theirs)?.ok_or(LibraryError::NotFound)?;
        move_item(t, item, Destination::Folder(folder.id), now)
    })
    .await?;
    app.server.other_app().delete_folder(theirs).await?;
    app.pull().await?;
    app.push_all().await?;
    let id = app.item(item).await?.remote_id.ok_or("no bookmark")?;
    assert_eq!(app.calls(), [Call::MoveBookmark(id, MoveTarget::Home)]);
    app.assert_same().await
}

#[tokio::test]
async fn a_tag_that_the_account_lost_goes_by_its_name() -> TestResult {
    let (app, item) = App::with_page().await?;
    let gone = app.server.add_tag("Gone");
    let off = app.server.add_tag("Off");
    app.pull().await?;
    app.act(move |t, now| {
        let tag = |name| Ok::<_, LibraryError>(tags::find_by_name(t, name)?.map(|tag| tag.id));
        let (gone, off) = (tag("Gone")?, tag("Off")?);
        let (Some(gone), Some(off)) = (gone, off) else {
            return Err(LibraryError::NotFound);
        };
        add_tag(t, item, gone, now)?;
        remove_tag(t, item, off, now)
    })
    .await?;
    app.server.remove_tag(gone)?;
    app.server.remove_tag(off)?;
    app.push_all().await?;
    assert_eq!(app.notices(), []);
    let there = app.bookmark(PAGE).ok_or("no bookmark")?;
    let names: Vec<_> = there.tags.into_iter().map(|tag| tag.name).collect();
    assert_eq!(names, ["Gone"]);
    app.sync().await
}

#[tokio::test]
async fn a_tag_with_no_id_is_looked_for_before_it_comes_off() -> TestResult {
    let (app, item) = App::with_page().await?;
    let tag = app
        .act(move |t, now| {
            let tag = tags::create(t, "Rust")?;
            add_tag(t, item, tag, now)?;
            Ok(tag)
        })
        .await?;
    app.server
        .script_on(Endpoint::TagBookmark, [Step::LoseAnswer(BAD_STATUS)]);
    app.push().await?;
    app.act(move |t, now| remove_tag(t, item, tag, now)).await?;
    app.calls();
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::ListTags, Endpoint::TagBookmark]);
    app.assert_same().await?;

    // The second time it never got there, so there is nothing to take off.
    let (app, item) = App::with_page().await?;
    app.act(move |t, now| {
        let tag = tags::create(t, "Rust")?;
        add_tag(t, item, tag, now)?;
        remove_tag(t, item, tag, now)
    })
    .await?;
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::ListTags]);
    assert!(app.pulls_all().await?);
    app.sync().await
}

#[tokio::test]
async fn the_list_tells_what_became_of_a_rename_that_is_refused() -> TestResult {
    let bad = || ApiError::BadRequest {
        message: "Invalid or missing tag_id".to_owned(),
    };
    for case in ["done", "gone", "taken"] {
        let app = App::new().await?;
        let theirs = app.server.add_tag("Rust");
        app.pull().await?;
        let tag = app
            .act(|t, now| {
                let tag = tags::find_by_name(t, "Rust")?.ok_or(LibraryError::NotFound)?;
                rename_tag(t, tag.id, "GTK", now)?;
                Ok(tag.id)
            })
            .await?;
        match case {
            "done" => {
                app.server.other_app().rename_tag(theirs, "GTK").await?;
                app.server.fail_next_on(Endpoint::RenameTag, bad());
            }
            "gone" => app.server.remove_tag(theirs)?,
            _ => {
                app.server.add_tag("GTK");
            }
        }
        app.push_all().await?;
        assert_eq!(app.endpoints(), [Endpoint::RenameTag, Endpoint::ListTags]);
        let reasons: Vec<Refusal> = app
            .notices()
            .into_iter()
            .filter_map(|notice| match notice {
                Notice::Refused {
                    action: Action::RenameTag { tag: refused },
                    reason,
                } if refused.id == tag => Some(reason),
                _ => None,
            })
            .collect();
        let expected = match case {
            "done" => vec![],
            "gone" => vec![Refusal::Gone],
            _ => vec![Refusal::NotAccepted],
        };
        assert_eq!(reasons, expected, "{case}");
        assert_eq!(app.pulls_all().await?, case != "done");
        assert_eq!(app.queue().await?, [""; 0]);
    }
    Ok(())
}

#[tokio::test]
async fn a_page_that_another_app_saved_while_the_save_waits_is_there_once() -> TestResult {
    let app = App::new().await?;
    let (gone, undo) = app.save_held(PAGE, Some(3600)).await?;
    app.act(move |t, now| move_item(t, gone, Destination::Archive, now))
        .await?;
    let request = remote::SaveRequest {
        url: Some(PAGE.to_owned()),
        tags: vec![TagName {
            name: "Theirs".to_owned(),
        }],
        ..remote::SaveRequest::default()
    };
    app.server.other_app().save_bookmark(&request).await?;
    let notices = app.pull().await?;
    let kept = app.item_of(PAGE).await?;
    assert_eq!(notices, [Notice::Merged { gone, kept }]);
    assert_eq!(app.count().await?, 1);
    assert_eq!(app.queue().await?, ["move"]);
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::MoveBookmark]);
    app.sync().await?;
    assert!(app.item(kept).await?.archived);
    assert_eq!(app.tags_of(kept).await?, ["Theirs"]);

    // Another app saved it: the undo of the save does not delete it.
    let unsaved = app.act(move |t, now| undo_save(t, &undo, now)).await?;
    assert_eq!(unsaved, Unsaved::Kept);
    Ok(())
}
