// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The push stopped at every step: before the request gets there, after the
//! server did it and before it is written here, with the account changed, with
//! the switch off; and what the next push does.

use super::*;
use crate::instapaper::fake::Step;
use crate::instapaper::types::{MoveTarget, SaveRequest};
use crate::instapaper::ApiError;
use crate::net::RequestFailure;

#[tokio::test]
async fn an_action_cut_short_ends_as_if_it_were_not() -> TestResult {
    for kind in KINDS {
        let (app, item) = account().await?;
        kind.act(&app, item).await?;
        app.sync().await?;
        let expected = there(&app);

        for (arrives, pull) in [(false, false), (false, true), (true, false), (true, true)] {
            let (app, item) = account().await?;
            kind.act(&app, item).await?;
            let before = app.ids().await?;
            if !arrives {
                let lost = Step::Fail(ApiError::Network(RequestFailure::Timeout));
                app.server.script_on(kind.endpoint(), [lost]);
            }
            let case = format!("{kind:?}, arrives: {arrives}, pull: {pull}");
            assert!(app.cut_push(kind.endpoint()).await?, "{case}");
            assert_eq!(app.queue().await?.len(), 1, "{case}");
            app.calls();
            app.advance(60);
            if pull {
                app.pull().await?;
            }
            app.sync().await?;
            assert_eq!(there(&app), expected, "{case}");
            // An upload has no address to be found by, so one that arrived is sent
            // again, and the article that a pull brought for it is told.
            let notices = app.notices();
            if matches!(kind, Kind::Upload) && arrives {
                let ok =
                    matches!(&notices[..], [Notice::Merged { kept, .. }] if before.contains(kept));
                assert!(ok, "{case}: {notices:?}");
            } else {
                assert_eq!(notices, [], "{case}");
            }
            // The article that the user knows is still that one.
            assert_eq!(app.ids().await?, before, "{case}");

            // A save or a creation that arrived is found, and not sent again.
            let found = matches!(kind, Kind::Save | Kind::CreateTag | Kind::CreateFolder);
            let again = app.server.calls_to(kind.endpoint()).len();
            assert_eq!(again, usize::from(!(arrives && found)), "{case}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_save_that_may_have_arrived_waits_for_a_whole_pull() -> TestResult {
    let app = App::new().await?;
    app.save(PAGE).await?;
    assert!(app.cut_push(Endpoint::SaveBookmark).await?);
    let id = app.bookmark(PAGE).ok_or("it did not arrive")?.id;
    app.calls();
    app.advance(60);
    assert_eq!(app.push_all().await?, 0);
    assert_eq!(app.calls(), []);

    // Another app archives it: a second save would bring it back to To Read.
    let others = app.server.other_app();
    others.move_bookmark(id, MoveTarget::Archive).await?;
    app.pull().await?;
    app.push_all().await?;
    assert_eq!(app.calls(), []);
    assert_eq!(app.queue().await?, [""; 0]);
    assert!(app.item_of(PAGE).await.is_ok());
    assert!(app.bookmark(PAGE).is_some_and(|there| there.archived));
    app.assert_same().await
}

#[tokio::test]
async fn a_save_that_the_pull_did_not_bring_goes_again() -> TestResult {
    for pull in [true, false] {
        let app = App::new().await?;
        let (item, _) = app.save(PAGE).await?;
        let lost = Step::Fail(ApiError::Network(RequestFailure::Timeout));
        app.server.script_on(Endpoint::SaveBookmark, [lost]);
        assert!(app.cut_push(Endpoint::SaveBookmark).await?);
        app.calls();
        if pull {
            app.advance(60);
            app.pull().await?;
        } else {
            // After a day without a pull, it goes anyway.
            app.advance(24 * 3600 - 1);
            app.push_all().await?;
            assert_eq!(app.calls(), []);
            app.advance(1);
        }
        app.push_all().await?;
        assert_eq!(app.endpoints(), [Endpoint::SaveBookmark]);
        assert!(app.item(item).await?.remote_id.is_some());
    }
    Ok(())
}

#[tokio::test]
async fn what_follows_a_save_waits_for_it_and_the_rest_goes() -> TestResult {
    let (app, page) = account().await?;
    let (item, _) = app.save(NEW).await?;
    app.act(move |t, now| {
        like(t, item, true, now)?;
        like(t, page, true, now)
    })
    .await?;
    assert!(app.cut_push(Endpoint::SaveBookmark).await?);
    app.calls();
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::LikeBookmark]);
    assert_eq!(app.queue().await?, ["save", "like"]);
    app.sync().await?;
    assert!(app.item(item).await?.liked);
    Ok(())
}

/// A queue with one of each action, and more.
async fn long_queue() -> TestResult<App> {
    let (app, item) = account().await?;
    app.save("https://example.org/1").await?;
    let (second, _) = app.save("https://example.org/2").await?;
    app.act(move |t, now| {
        for kind in [
            Kind::CreateFolder,
            Kind::CreateTag,
            Kind::RenameTag,
            Kind::AddTag,
        ] {
            kind.act_in(t, item, now)?;
        }
        let created = folders::list(t)?.last().map(|folder| folder.id);
        let created = created.ok_or(LibraryError::NotFound)?;
        move_item(t, item, Destination::Folder(created), now)?;
        move_item(t, second, Destination::Folder(created), now)?;
        like(t, second, true, now)?;
        Kind::Progress.act_in(t, second, now)?;
        Kind::ReorderFolders.act_in(t, item, now)?;
        Kind::DeleteFolder.act_in(t, item, now)?;
        Ok(())
    })
    .await?;
    let (third, _) = app.save("https://example.org/3").await?;
    app.act(move |t, now| Kind::Like.act_in(t, third, now))
        .await?;
    Ok(app)
}

#[tokio::test]
async fn a_long_queue_cut_at_any_request_ends_the_same() -> TestResult {
    let app = long_queue().await?;
    app.push_all().await?;
    let requests = app.calls();
    app.sync().await?;
    let expected = there(&app);
    assert!(requests.len() > 10, "{requests:?}");

    for cut in 0..requests.len() {
        for arrives in [true, false] {
            let app = long_queue().await?;
            let endpoint = requests[cut].endpoint();
            let earlier = requests[..cut]
                .iter()
                .filter(|call| call.endpoint() == endpoint)
                .count();
            // The holds of the calls before it are let go at once.
            for _ in 0..earlier {
                app.server.hold_next(endpoint).release();
            }
            let error = ApiError::Network(RequestFailure::Timeout);
            let step = if arrives {
                Step::Answer
            } else {
                Step::Fail(error)
            };
            let steps = std::iter::repeat_n(Step::Answer, earlier).chain([step]);
            app.server.script_on(endpoint, steps);
            assert!(app.cut_push(endpoint).await?);
            assert_eq!(app.calls(), requests[..=cut]);
            app.sync().await?;
            let after = format!("cut at {cut}, {endpoint:?}, arrives: {arrives}");
            assert_eq!(there(&app), expected, "{after}");
            assert_eq!(app.notices(), [], "{after}");
        }
    }
    Ok(())
}

// --- The account and the switch ------------------------------------------------

#[tokio::test]
async fn an_answer_for_the_account_of_before_is_not_written() -> TestResult {
    for kind in KINDS {
        let (app, item) = account().await?;
        kind.act(&app, item).await?;
        // What is done in the second account has the same tables.
        app.save("https://example.org/later").await?;
        let mut held = app.server.hold_next(kind.endpoint());
        let (pushed, changed) = tokio::join!(app.push(), async {
            arrived(&mut held).await;
            let other = app.change_account().await;
            let before = app.act(|t, _| library_dump(t)).await;
            held.release();
            (other, before)
        });
        let pushed = pushed?;
        let (other, before) = changed;
        let other = other?;
        assert_eq!(pushed.stopped, Some(Stopped::NotSyncing), "{kind:?}");
        assert_eq!((pushed.sent, pushed.waiting), (0, 0), "{kind:?}");
        assert_eq!(app.act(|t, _| library_dump(t)).await?, before?, "{kind:?}");
        assert_eq!(app.notices(), []);
        assert_eq!(app.calls(), []);
        assert_eq!(other.bookmarks(), []);

        // The client of the old account sends nothing more.
        let (item, _) = app.save("https://example.org/second").await?;
        assert_eq!(app.push().await?.stopped, Some(Stopped::NotSyncing));
        assert_eq!(app.calls(), []);
        assert_eq!(app.item(item).await?.remote_id, None);
        let account = other.user().id;
        push(&app.library, &other, account, || app.now(), |_| {}).await?;
        assert_eq!(other.bookmarks().len(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn the_switch_turned_off_stops_the_push_after_the_answer() -> TestResult {
    for disconnect in [false, true] {
        let (app, item) = account().await?;
        let (saved, _) = app.save(NEW).await?;
        Kind::Like.act(&app, item).await?;
        let mut held = app.server.hold_next(Endpoint::SaveBookmark);
        let (pushed, changed) = tokio::join!(app.push(), async {
            arrived(&mut held).await;
            let changed = if disconnect {
                account::disconnect(&app.library).await
            } else {
                account::set_sync(&app.library, false).await
            };
            held.release();
            changed
        });
        changed?;
        let pushed = pushed?;
        assert_eq!(pushed.stopped, Some(Stopped::NotSyncing));
        assert_eq!(app.endpoints(), [Endpoint::SaveBookmark]);
        // The library is still of the account: the answer is written.
        assert!(app.item(saved).await?.remote_id.is_some());
        assert_eq!(pushed.sent, 1);

        if disconnect {
            app.connect().await?;
        } else {
            account::set_sync(&app.library, true).await?;
        }
        app.sync().await?;
        assert_eq!(app.server.calls_to(Endpoint::SaveBookmark), []);
        assert!(app.item(item).await?.liked);
    }
    Ok(())
}

/// Turns the account off for the push: the switch, or the connection.
async fn turn_off(app: &App, disconnect: bool) -> TestResult {
    if disconnect {
        account::disconnect(&app.library).await?;
    } else {
        account::set_sync(&app.library, false).await?;
    }
    Ok(())
}

#[tokio::test]
async fn with_the_switch_off_or_nobody_connected_no_request_of_any_kind_is_made() -> TestResult {
    for kind in KINDS {
        for (disconnect, done_before) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let (app, item) = account().await?;
            let case = format!("{kind:?}, disconnected: {disconnect}, done before: {done_before}");
            if !done_before {
                turn_off(&app, disconnect).await?;
            }
            kind.act(&app, item).await?;
            if done_before {
                turn_off(&app, disconnect).await?;
            }
            let queue = app.rows().await?;

            // The push does not call, however often it is asked and however
            // much time goes by, and what waits is not touched.
            for _ in 0..3 {
                let pushed = app.push().await?;
                assert_eq!(pushed.stopped, Some(Stopped::NotSyncing), "{case}");
                assert_eq!(pushed.sent, 0, "{case}");
                app.advance(7 * 3600);
            }
            assert_eq!(app.calls(), [], "{case}");
            assert_eq!(app.rows().await?, queue, "{case}");
            assert_eq!(app.notices(), [], "{case}");

            // On again, what waits goes, and nothing is lost.
            if disconnect {
                app.connect().await?;
            } else {
                account::set_sync(&app.library, true).await?;
            }
            app.sync().await?;
            assert_eq!(app.rows().await?, [], "{case}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_folder_deleted_with_its_creation_unknown_does_not_come_back() -> TestResult {
    let app = App::new().await?;
    let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
    assert!(app.cut_push(Endpoint::CreateFolder).await?);
    app.act(move |t, now| delete_folder(t, folder, now, None))
        .await?;
    app.pull().await?;
    let folders = app.act(|t, _| folders::list(t)).await?;
    assert_eq!(folders, [], "the pull passes over it, by its title");
    app.sync().await?;
    assert_eq!(app.server.folders(), []);
    Ok(())
}

#[tokio::test]
async fn a_page_saved_by_another_app_as_the_answer_was_lost_is_the_same() -> TestResult {
    let app = App::new().await?;
    app.save(PAGE).await?;
    let lost = Step::Fail(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [lost]);
    app.push().await?;
    let request = SaveRequest {
        url: Some(PAGE.to_owned()),
        ..SaveRequest::default()
    };
    app.server.other_app().save_bookmark(&request).await?;
    app.sync().await?;
    assert_eq!(app.count().await?, 1);
    Ok(())
}
