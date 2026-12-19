// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What becomes of each action when Instapaper does not answer as hoped: each
//! line of the table of the failures, for each action, and the waits.

use std::io::ErrorKind;

use super::*;
use crate::instapaper::fake::Step;
use crate::instapaper::ApiError;
use crate::net::RequestFailure;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

fn forbidden() -> ApiError {
    ApiError::Forbidden {
        message: "The application is suspended".to_owned(),
    }
}

fn bad_request() -> ApiError {
    ApiError::BadRequest {
        message: "Invalid".to_owned(),
    }
}

fn failing() -> ApiError {
    ApiError::Server {
        status: 503,
        retry_after: None,
    }
}

fn rate_limited(seconds: u64) -> ApiError {
    ApiError::RateLimited {
        retry_after: Some(Duration::from_secs(seconds)),
    }
}

/// `kind` is done on the account, its first request fails as `step` says, and
/// the push runs once.
async fn fail_once(kind: Kind, step: Step) -> TestResult<(App, Pushed)> {
    let (app, item) = account().await?;
    kind.act(&app, item).await?;
    app.server.script_on(kind.endpoint(), [step]);
    let pushed = app.push().await?;
    Ok((app, pushed))
}

/// What Instapaper has when `kind` goes through at once.
async fn clean(kind: Kind) -> TestResult<String> {
    let (app, item) = account().await?;
    kind.act(&app, item).await?;
    app.sync().await?;
    Ok(there(&app))
}

/// The row that `kind` queues, as it is before anything is sent.
fn untouched(kind: Kind) -> Row {
    Row {
        action: kind.row().to_owned(),
        attempts: 0,
        not_before: None,
        sent_at: None,
    }
}

/// The notices that refuse an action: its name and why.
fn refused(app: &App) -> TestResult<Vec<(String, Refusal)>> {
    let mut refused = Vec::new();
    for notice in app.notices() {
        if let Notice::Refused { action, reason } = notice {
            refused.push((action.encode()?.0, reason));
        }
    }
    Ok(refused)
}

/// Sets how many attempts the rows of the queue have had.
async fn set_attempts(app: &App, attempts: u32) -> TestResult {
    app.act(move |t, _| {
        t.execute("UPDATE outbox SET attempts = ?1", [attempts])?;
        Ok(())
    })
    .await?;
    Ok(())
}

// --- The ones that stop the push, and count for nothing --------------------

#[tokio::test]
async fn a_refused_token_a_suspension_and_no_connection_stop_the_push_and_count_for_nothing(
) -> TestResult {
    let cases = [
        (ApiError::Unauthorized, Stopped::TokenRefused),
        (forbidden(), Stopped::Suspended),
        (ApiError::Network(RequestFailure::Dns), Stopped::Offline),
        (
            ApiError::Network(RequestFailure::Connect(None)),
            Stopped::Offline,
        ),
        (
            ApiError::Network(RequestFailure::Connect(Some(ErrorKind::ConnectionRefused))),
            Stopped::Offline,
        ),
        (ApiError::Network(RequestFailure::Tls), Stopped::Offline),
    ];
    for kind in KINDS {
        let expected = clean(kind).await?;
        for (error, stopped) in &cases {
            let case = format!("{kind:?}, {error:?}");
            let (app, pushed) = fail_once(kind, Step::Fail(error.clone())).await?;
            assert_eq!(pushed.stopped, Some(*stopped), "{case}");
            let waiting = (pushed.sent, pushed.waiting, pushed.next);
            assert_eq!(waiting, (0, 1, None), "{case}");
            // It is no attempt, it is not put off, and it is not marked as sent.
            assert_eq!(app.rows().await?, [untouched(kind)], "{case}");
            assert_eq!(app.endpoints(), [kind.endpoint()], "{case}");
            assert_eq!(app.notices(), [], "{case}");

            // With Instapaper back, it goes.
            app.sync().await?;
            assert_eq!(there(&app), expected, "{case}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_row_that_waited_for_the_connection_goes_at_once_when_it_is_back() -> TestResult {
    let (app, item) = account().await?;
    app.act(move |t, now| like(t, item, true, now)).await?;
    app.server.fail_all(ApiError::Network(RequestFailure::Dns));
    for _ in 0..3 {
        let pushed = app.push().await?;
        assert_eq!(pushed.stopped, Some(Stopped::Offline));
        app.advance(1);
    }
    app.server.end_outage();
    app.calls();
    assert_eq!(app.push_all().await?, 1);
    assert_eq!(app.endpoints(), [Endpoint::LikeBookmark]);
    Ok(())
}

// --- 429 --------------------------------------------------------------------

#[tokio::test]
async fn too_many_requests_put_the_row_off_as_the_server_says_and_count_for_no_attempt(
) -> TestResult {
    let cases = [
        // When the server does not say, 15 minutes.
        (ApiError::RateLimited { retry_after: None }, 15 * MINUTE),
        (rate_limited(120), 2 * MINUTE),
        // A day at most.
        (rate_limited(3 * 24 * 3_600), DAY),
    ];
    for kind in KINDS {
        let expected = clean(kind).await?;
        for (error, wait) in &cases {
            let case = format!("{kind:?}, {error:?}");
            let (app, pushed) = fail_once(kind, Step::Fail(error.clone())).await?;
            let not_before = app.now().as_second() + wait;
            assert_eq!(pushed.stopped, Some(Stopped::RateLimited), "{case}");
            assert_eq!(pushed.next, Some(at(not_before)), "{case}");
            let row = Row {
                not_before: Some(not_before),
                ..untouched(kind)
            };
            assert_eq!(app.rows().await?, std::slice::from_ref(&row), "{case}");

            // Nothing goes before it is time: the push says when to come back.
            app.calls();
            app.advance(1);
            let pushed = app.push().await?;
            assert_eq!(pushed.stopped, Some(Stopped::RateLimited), "{case}");
            assert_eq!(pushed.next, Some(at(not_before)), "{case}");
            assert_eq!(pushed.waiting, 1, "{case}");
            assert_eq!(app.calls(), [], "{case}");

            // A second one counts for no attempt either.
            app.server
                .script_on(kind.endpoint(), [Step::Fail(error.clone())]);
            app.advance(u64::try_from(wait - 1)?);
            let pushed = app.push().await?;
            assert_eq!(pushed.stopped, Some(Stopped::RateLimited), "{case}");
            let again = Row {
                not_before: Some(app.now().as_second() + wait),
                ..row
            };
            assert_eq!(app.rows().await?, [again], "{case}");

            app.sync().await?;
            assert_eq!(there(&app), expected, "{case}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn the_rows_of_one_request_are_put_off_together() -> TestResult {
    let (app, item) = account().await?;
    app.act(move |t, now| {
        for name in ["One", "Two"] {
            let tag = tags::create(t, name)?;
            add_tag(t, item, tag, now)?;
        }
        Ok(())
    })
    .await?;
    let error = ApiError::RateLimited { retry_after: None };
    app.server.fail_next_on(Endpoint::TagBookmark, error);
    let pushed = app.push().await?;
    assert_eq!(app.endpoints(), [Endpoint::TagBookmark]);
    assert_eq!(pushed.stopped, Some(Stopped::RateLimited));
    let rows = app.rows().await?;
    let not_before = Some(app.now().as_second() + 15 * MINUTE);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.not_before == not_before));
    Ok(())
}

// --- 5xx, 408, no answer in time, a broken one --------------------------------

#[tokio::test]
async fn a_failing_server_puts_the_row_off_for_a_minute() -> TestResult {
    // The error, and whether the request may have arrived.
    let cases = [
        (failing(), true),
        (
            ApiError::Server {
                status: 500,
                retry_after: None,
            },
            true,
        ),
        (ApiError::UnexpectedStatus { status: 408 }, true),
        (ApiError::UnexpectedStatus { status: 302 }, true),
        (ApiError::Network(RequestFailure::Timeout), true),
        (ApiError::Network(RequestFailure::Body), true),
        (ApiError::Network(RequestFailure::Redirects), true),
        (ApiError::Network(RequestFailure::Other), true),
        // It never left.
        (ApiError::Setup, false),
    ];
    for kind in KINDS {
        let expected = clean(kind).await?;
        for (error, arrived) in &cases {
            let case = format!("{kind:?}, {error:?}");
            let (app, pushed) = fail_once(kind, Step::Fail(error.clone())).await?;
            let now = app.now().as_second();
            assert_eq!(pushed.stopped, None, "{case}");
            assert_eq!((pushed.sent, pushed.waiting), (0, 1), "{case}");
            assert_eq!(pushed.next, Some(at(now + MINUTE)), "{case}");
            // It may have arrived: the push says so before it asks again.
            let sent_at = (*arrived && kind.is_marked()).then_some(now);
            let row = Row {
                attempts: 1,
                not_before: Some(now + MINUTE),
                sent_at,
                ..untouched(kind)
            };
            assert_eq!(app.rows().await?, [row], "{case}");
            assert_eq!(app.notices(), [], "{case}");

            app.sync().await?;
            assert_eq!(there(&app), expected, "{case}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn the_wait_doubles_with_each_failure() -> TestResult {
    let (app, item) = account().await?;
    app.act(move |t, now| like(t, item, true, now)).await?;
    app.server.fail_all(failing());
    let mut waits = Vec::new();
    for _ in 0..9 {
        assert_eq!(app.push().await?.stopped, None);
        let [row] = &app.rows().await?[..] else {
            return Err("the row left".into());
        };
        let wait = row.not_before.ok_or("it is not put off")? - app.now().as_second();
        waits.push(wait);
        app.advance(wait.unsigned_abs());
    }
    let minutes = [1, 2, 4, 8, 16, 32, 64, 128, 256];
    assert_eq!(waits, minutes.map(|minutes| minutes * MINUTE));
    Ok(())
}

#[tokio::test]
async fn the_wait_is_six_hours_at_most_and_the_server_may_ask_for_more() -> TestResult {
    // The attempts before, what the server asks in seconds, and the wait.
    let cases = [
        (10, None, 6 * HOUR),
        (30, None, 6 * HOUR),
        (u32::MAX - 1, None, 6 * HOUR),
        (0, Some(10 * MINUTE), 10 * MINUTE),
        // What the server asks counts only when it is longer.
        (3, Some(30), 8 * MINUTE),
        (0, Some(3 * DAY), DAY),
    ];
    for (attempts, asked, wait) in cases {
        let (app, item) = account().await?;
        app.act(move |t, now| like(t, item, true, now)).await?;
        set_attempts(&app, attempts).await?;
        // No whole pull in the last day: such a row is never refused.
        app.advance(2 * 24 * 3_600);
        let error = ApiError::Server {
            status: 503,
            retry_after: asked.map(|seconds| Duration::from_secs(seconds.unsigned_abs())),
        };
        app.server.fail_next_on(Endpoint::LikeBookmark, error);
        app.push().await?;
        let case = format!("{attempts} attempts, asked {asked:?}");
        let [row] = &app.rows().await?[..] else {
            return Err(format!("{case}: the row left").into());
        };
        assert_eq!(row.attempts, attempts.saturating_add(1), "{case}");
        assert_eq!(row.not_before, Some(app.now().as_second() + wait), "{case}");
    }
    Ok(())
}

#[tokio::test]
async fn the_second_failure_of_a_push_stops_it() -> TestResult {
    let app = App::new().await?;
    for page in 0..3 {
        let url = format!("https://example.org/{page}");
        app.server.add_bookmark(NewBookmark::url(url));
    }
    app.pull().await?;
    app.advance(60);
    let items = app.ids().await?;
    app.act(move |t, now| {
        for item in items {
            like(t, item, true, now)?;
        }
        Ok(())
    })
    .await?;

    app.server.fail_all(failing());
    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, Some(Stopped::Failing));
    assert_eq!((pushed.sent, pushed.waiting), (0, 3));
    assert_eq!(app.endpoints(), [Endpoint::LikeBookmark; 2]);
    let attempts: Vec<u32> = app.rows().await?.iter().map(|row| row.attempts).collect();
    assert_eq!(attempts, [1, 1, 0], "the third was not even tried");

    // One failure alone stops nothing.
    app.server.end_outage();
    app.advance(MINUTE.unsigned_abs());
    app.server
        .script_on(Endpoint::LikeBookmark, [Step::Fail(failing())]);
    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, None);
    assert_eq!((pushed.sent, pushed.waiting), (2, 1));
    Ok(())
}

// --- The tenth time ------------------------------------------------------------

#[tokio::test]
async fn the_tenth_failure_is_refused_when_a_whole_pull_ended_in_the_last_day() -> TestResult {
    for kind in KINDS {
        let (app, item) = account().await?;
        kind.act(&app, item).await?;
        set_attempts(&app, 9).await?;
        app.server
            .script_on(kind.endpoint(), [Step::Fail(failing())]);
        let pushed = app.push().await?;
        let case = format!("{kind:?}");
        assert_eq!(pushed.stopped, None, "{case}");
        assert_eq!((pushed.sent, pushed.waiting), (0, 0), "{case}");
        assert_eq!(app.rows().await?, [], "{case}");
        // What the server has comes back in a whole pull.
        assert!(app.pulls_all().await?, "{case}");

        let notices = app.notices();
        let [notice] = &notices[..] else {
            return Err(format!("{case}: {notices:?}").into());
        };
        match (kind, notice) {
            (
                Kind::Save | Kind::Upload,
                Notice::OnlyHere {
                    reason: Refusal::Failing,
                    ..
                },
            )
            | (Kind::CreateFolder, Notice::FolderOnlyHere { .. })
            | (Kind::CreateTag, Notice::TagOnlyHere { .. }) => {}
            (
                _,
                Notice::Refused {
                    action,
                    reason: Refusal::Failing,
                },
            ) => assert_eq!(action.encode()?.0, kind.row(), "{case}"),
            _ => return Err(format!("{case}: {notice:?}").into()),
        }
    }
    Ok(())
}

#[tokio::test]
async fn an_article_that_failed_ten_times_stays_only_here() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    set_attempts(&app, 9).await?;
    app.server
        .script_on(Endpoint::SaveBookmark, [Step::Fail(failing())]);
    app.push().await?;
    let reason = Refusal::Failing;
    assert_eq!(app.notices(), [Notice::OnlyHere { item, reason }]);
    let kept = app.item(item).await?;
    assert_eq!((kept.residence, kept.remote_id), (Residence::Local, None));
    assert_eq!(app.rows().await?, []);
    assert_eq!(app.bookmark(PAGE), None);
    Ok(())
}

#[tokio::test]
async fn the_ninth_failure_and_one_with_no_pull_in_the_last_day_refuse_nothing() -> TestResult {
    // The attempts before, the days with no whole pull, and the attempts after.
    for (attempts, days, after) in [(8, 0, 9), (9, 2, 10), (20, 2, 21)] {
        for kind in KINDS {
            let (app, item) = account().await?;
            kind.act(&app, item).await?;
            set_attempts(&app, attempts).await?;
            app.advance(days * 24 * 3_600);
            app.server
                .script_on(kind.endpoint(), [Step::Fail(failing())]);
            app.push().await?;
            let case = format!("{kind:?}, {attempts} attempts, {days} days");
            let rows = app.rows().await?;
            assert_eq!(rows.len(), 1, "{case}");
            assert_eq!(rows[0].attempts, after, "{case}");
            assert_eq!(app.notices(), [], "{case}");
        }
    }
    Ok(())
}

// --- 4xx -----------------------------------------------------------------------

#[tokio::test]
async fn a_save_that_instapaper_refuses_is_tried_twice_more_and_then_stays_only_here() -> TestResult
{
    let errors = [
        bad_request(),
        ApiError::NotFound,
        ApiError::QuotaExhausted,
        ApiError::UnexpectedStatus { status: 418 },
    ];
    for error in errors {
        let app = App::new().await?;
        let (item, _) = app.save(PAGE).await?;
        let steps = std::iter::repeat_n(Step::Fail(error.clone()), 3);
        app.server.script_on(Endpoint::SaveBookmark, steps);
        let case = format!("{error:?}");

        for refused in [1, 2] {
            let pushed = app.push().await?;
            assert_eq!((pushed.stopped, pushed.sent), (None, 0), "{case}");
            let now = app.now().as_second();
            let row = Row {
                not_before: Some(now + 4 * HOUR),
                ..untouched(Kind::Save)
            };
            assert_eq!(app.rows().await?, [row], "{case}");
            let saved = Action::Save {
                item,
                url: None,
                refused,
            };
            assert_eq!(app.actions().await?, [saved], "{case}");
            assert_eq!(app.notices(), [], "{case}");

            // It waits.
            app.calls();
            app.advance(4 * 3_600 - 1);
            app.push().await?;
            assert_eq!(app.calls(), [], "{case}");
            app.advance(1);
        }
        app.push().await?;
        assert_eq!(app.server.unused_steps(), 0, "{case}: three attempts");
        let reason = Refusal::NotAccepted;
        assert_eq!(app.notices(), [Notice::OnlyHere { item, reason }], "{case}");
        assert_eq!(app.rows().await?, [], "{case}");
        assert!(app.pulls_all().await?, "{case}");
        let kept = app.item(item).await?;
        assert_eq!((kept.residence, kept.remote_id), (Residence::Local, None));
        assert_eq!(app.bookmark(PAGE), None);
    }
    Ok(())
}

#[tokio::test]
async fn an_upload_that_instapaper_refuses_stays_only_here_at_once() -> TestResult {
    let errors = [
        (ApiError::PremiumRequired, Refusal::NeedsPremium),
        (ApiError::UnsupportedUpload, Refusal::UnsupportedFile),
        (
            ApiError::UploadTooLarge { limit: 10 },
            Refusal::FileTooLarge { limit: 10 },
        ),
        (bad_request(), Refusal::NotAccepted),
        (ApiError::NotFound, Refusal::NotAccepted),
    ];
    for (error, reason) in errors {
        let app = App::new().await?;
        let (item, _) = app.upload().await?;
        app.server
            .script_on(Endpoint::UploadBookmark, [Step::Fail(error.clone())]);
        app.push().await?;
        let case = format!("{error:?}");
        assert_eq!(app.notices(), [Notice::OnlyHere { item, reason }], "{case}");
        assert_eq!(app.rows().await?, [], "{case}");
        assert!(app.pulls_all().await?, "{case}");
        let kept = app.item(item).await?;
        assert_eq!((kept.residence, kept.remote_id), (Residence::Local, None));
    }
    Ok(())
}

#[tokio::test]
async fn an_action_that_instapaper_refuses_leaves_with_a_notice_and_a_whole_pull() -> TestResult {
    let errors = [
        bad_request(),
        ApiError::NotFound,
        ApiError::QuotaExhausted,
        ApiError::UnexpectedStatus { status: 418 },
    ];
    // The actions that a 4xx refuses, and those that the list of the tags
    // judges, which tell the same: there is nothing there to change.
    let refused_by_the_server = [
        (Kind::Move, Refusal::NotAccepted),
        (Kind::Like, Refusal::NotAccepted),
        (Kind::Progress, Refusal::NotAccepted),
        (Kind::ReorderFolders, Refusal::NotAccepted),
        (Kind::RenameTag, Refusal::NotAccepted),
        (Kind::AddTag, Refusal::Gone),
        (Kind::RemoveTag, Refusal::Gone),
    ];
    for error in errors {
        for (kind, reason) in &refused_by_the_server {
            let case = format!("{kind:?}, {error:?}");
            let (app, pushed) = fail_once(*kind, Step::Fail(error.clone())).await?;
            assert_eq!(pushed.stopped, None, "{case}");
            assert_eq!(refused(&app)?, [(kind.row().to_owned(), *reason)], "{case}");
            assert_eq!(app.rows().await?, [], "{case}");
            assert!(app.pulls_all().await?, "{case}");
            if *kind == Kind::Progress {
                // Reading progress never goes back: the whole pull leaves it,
                // and Instapaper, which refused it, has none.
                app.pull().await?;
                let item = app.item_of(PAGE).await?;
                let kept = app.item(item).await?.progress;
                assert_eq!(
                    kept.map(|progress| progress.percentage),
                    Some(0.5),
                    "{case}"
                );
            } else {
                app.sync().await?;
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_delete_that_was_done_is_done_and_one_that_is_refused_leaves_a_notice() -> TestResult {
    for kind in [Kind::Delete, Kind::DeleteFolder] {
        // 400: it was already deleted, so what is wanted is true.
        let (app, pushed) = fail_once(kind, Step::Fail(bad_request())).await?;
        assert_eq!(pushed.stopped, None, "{kind:?}");
        assert_eq!(app.rows().await?, [], "{kind:?}");
        assert_eq!(app.notices(), [], "{kind:?}");
        assert!(!app.pulls_all().await?, "{kind:?}");

        for error in [
            ApiError::NotFound,
            ApiError::UnexpectedStatus { status: 418 },
        ] {
            let case = format!("{kind:?}, {error:?}");
            let (app, _) = fail_once(kind, Step::Fail(error)).await?;
            let told = [(kind.row().to_owned(), Refusal::NotAccepted)];
            assert_eq!(refused(&app)?, told, "{case}");
            assert_eq!(app.rows().await?, [], "{case}");
            assert!(app.pulls_all().await?, "{case}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_folder_or_a_tag_that_instapaper_refuses_stays_only_here() -> TestResult {
    for error in [bad_request(), ApiError::QuotaExhausted] {
        let (app, pushed) = fail_once(Kind::CreateFolder, Step::Fail(error.clone())).await?;
        assert_eq!(pushed.stopped, None);
        let notices = app.notices();
        let [Notice::FolderOnlyHere { folder }] = &notices[..] else {
            return Err(format!("the folder was not kept: {notices:?}").into());
        };
        let folder = *folder;
        let kept = app.act(move |t, _| folders::get(t, folder)).await?;
        assert_eq!((kept.residence, kept.remote_id), (Residence::Local, None));
        assert_eq!(app.rows().await?, []);
        assert!(app.pulls_all().await?);

        let (app, _) = fail_once(Kind::CreateTag, Step::Fail(error)).await?;
        let notices = app.notices();
        let [Notice::TagOnlyHere { tag }] = &notices[..] else {
            return Err(format!("the tag was not kept: {notices:?}").into());
        };
        let tag = *tag;
        let kept = app.act(move |t, _| tags::get(t, tag)).await?;
        assert_eq!(kept.remote_id, None);
        assert_eq!(app.rows().await?, []);
    }
    Ok(())
}

// --- A broken answer ---------------------------------------------------------------

#[tokio::test]
async fn an_answer_that_cannot_be_read_is_a_failure_for_a_save_and_a_look_for_a_creation(
) -> TestResult {
    for kind in KINDS {
        let expected = clean(kind).await?;
        let step = Step::LoseAnswer(ApiError::InvalidResponse);
        let (app, pushed) = fail_once(kind, step).await?;
        let case = format!("{kind:?}");
        let now = app.now().as_second();
        assert_eq!(pushed.stopped, None, "{case}");
        match kind {
            // It is there, and a pull brings it.
            Kind::Save | Kind::Upload => {
                let row = Row {
                    attempts: 1,
                    not_before: Some(now + MINUTE),
                    sent_at: Some(now),
                    ..untouched(kind)
                };
                assert_eq!(app.rows().await?, [row], "{case}");
            }
            // The list of the account tells.
            Kind::CreateTag | Kind::CreateFolder => {
                let list = if kind == Kind::CreateTag {
                    Endpoint::ListTags
                } else {
                    Endpoint::ListFolders
                };
                assert_eq!(app.endpoints(), [kind.endpoint(), list], "{case}");
                assert_eq!(app.rows().await?, [], "{case}");
                assert!(!app.pulls_all().await?, "{case}");
            }
            // The others say how a thing is to be: it is, and a whole pull
            // says how.
            _ => {
                assert_eq!(app.rows().await?, [], "{case}");
                assert!(app.pulls_all().await?, "{case}");
                assert_eq!(app.notices(), [], "{case}");
            }
        }
        app.sync().await?;
        assert_eq!(there(&app), expected, "{case}");
    }
    Ok(())
}

#[tokio::test]
async fn a_list_that_cannot_be_read_counts_as_a_failure() -> TestResult {
    let app = App::new().await?;
    let folder = app.act(|t, now| create_folder(t, "Work", now)).await?.id;
    // The creation arrived and its answer was not read, and the list was not
    // read either.
    app.server.script([
        Step::LoseAnswer(ApiError::InvalidResponse),
        Step::Fail(ApiError::InvalidResponse),
    ]);
    app.push().await?;
    let now = app.now().as_second();
    let row = Row {
        attempts: 1,
        not_before: Some(now + MINUTE),
        sent_at: Some(now),
        ..untouched(Kind::CreateFolder)
    };
    assert_eq!(app.rows().await?, [row]);

    app.sync().await?;
    let there = app.act(move |t, _| folders::get(t, folder)).await?;
    assert!(there.remote_id.is_some());
    Ok(())
}

// --- What the push does with a row that cannot go ---------------------------------

#[tokio::test]
async fn a_row_that_lectern_cannot_read_leaves_and_stops_no_other() -> TestResult {
    let (app, item) = account().await?;
    app.act(move |t, now| like(t, item, true, now)).await?;
    app.act(move |t, _| {
        // An action of another version, one with no item, and one on an
        // article that has its bookmark already.
        t.execute_batch(
            "INSERT INTO outbox (item_id, action, data, created_at)
             VALUES (NULL, 'launch', '{\"item\":1}', 0), (NULL, 'save', '{}', 0)",
        )?;
        t.execute(
            "INSERT INTO outbox (item_id, action, data, created_at)
             VALUES (?1, 'launch', '{}', 0)",
            [item],
        )?;
        Ok(())
    })
    .await?;
    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, None);
    assert_eq!(pushed.sent, 1);
    assert_eq!(app.endpoints(), [Endpoint::LikeBookmark]);
    assert_eq!(app.rows().await?, []);
    // Each is told, by the name that it had.
    let unreadable = |action: &str| Notice::Unreadable {
        action: action.to_owned(),
    };
    assert_eq!(
        app.notices(),
        [
            unreadable("launch"),
            unreadable("save"),
            unreadable("launch")
        ]
    );
    // What the server has comes back in a whole pull.
    assert!(app.pulls_all().await?);
    app.sync().await
}

#[tokio::test]
async fn an_article_whose_save_cannot_be_read_stays_only_here() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    app.sql("UPDATE outbox SET action = 'launch'").await?;
    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, None);
    assert_eq!(app.calls(), []);
    let reason = Refusal::NotAccepted;
    assert_eq!(app.notices(), [Notice::OnlyHere { item, reason }]);
    assert_eq!(app.item(item).await?.residence, Residence::Local);
    assert!(app.pulls_all().await?);
    Ok(())
}

#[tokio::test]
async fn a_row_put_off_waits_and_a_clock_that_was_put_back_does_not_hold_it() -> TestResult {
    // How far ahead the time of the row is, and whether the row goes.
    let cases = [
        (1, false),
        (DAY, false),
        // So far ahead that it is of a clock that was put back since.
        (DAY + 1, true),
        (400 * DAY, true),
        (0, true),
        (-1, true),
    ];
    for (ahead, goes) in cases {
        let (app, item) = account().await?;
        app.act(move |t, now| like(t, item, true, now)).await?;
        let not_before = app.now().as_second() + ahead;
        app.act(move |t, _| {
            t.execute("UPDATE outbox SET not_before = ?1", [not_before])?;
            Ok(())
        })
        .await?;
        let pushed = app.push().await?;
        let case = format!("{ahead} seconds ahead");
        assert_eq!(pushed.sent, u64::from(goes), "{case}");
        assert_eq!(app.calls().len(), usize::from(goes), "{case}");
    }
    Ok(())
}

/// A trigger that refuses what the answer to a save writes.
const REFUSE_AN_ANSWER: &str = "
    CREATE TRIGGER refuse_an_answer BEFORE UPDATE OF remote_id ON items
    WHEN OLD.url = 'https://example.org/refused'
    BEGIN SELECT RAISE(ABORT, 'refused'); END;";

#[tokio::test]
async fn a_row_that_the_library_refuses_is_put_off_and_stops_no_other() -> TestResult {
    let app = App::new().await?;
    let (refused, _) = app.save("https://example.org/refused").await?;
    let (other, _) = app.save("https://example.org/other").await?;
    app.sql(REFUSE_AN_ANSWER).await?;
    app.calls();

    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, None);
    assert_eq!(app.endpoints(), [Endpoint::SaveBookmark; 2]);
    // The other one is written, and the one refused has nothing of its answer.
    assert!(app.item(other).await?.remote_id.is_some());
    assert_eq!(app.item(refused).await?.remote_id, None);
    let now = app.now().as_second();
    let row = Row {
        attempts: 1,
        not_before: Some(now + MINUTE),
        sent_at: Some(now),
        ..untouched(Kind::Save)
    };
    assert_eq!(app.rows().await?, [row]);
    assert_eq!(app.notices(), []);

    // When the library takes it, the row is settled, and nothing is twice.
    app.sql("DROP TRIGGER refuse_an_answer").await?;
    app.sync().await?;
    assert_eq!(app.count().await?, 2);
    assert!(app.item(refused).await?.remote_id.is_some());
    Ok(())
}

#[tokio::test]
async fn a_row_that_the_library_will_not_even_let_go_is_put_off_all_the_same() -> TestResult {
    let app = App::new().await?;
    let (refused, _) = app.save("https://example.org/refused").await?;
    set_attempts(&app, 9).await?;
    // Only an article that stays here is refused.
    app.sql(
        "CREATE TRIGGER refuse_a_refusal BEFORE UPDATE OF residence ON items
         WHEN NEW.residence = 'local'
         BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .await?;
    let (other, _) = app.save("https://example.org/other").await?;
    app.server
        .script_on(Endpoint::SaveBookmark, [Step::Fail(failing())]);
    let pushed = app.push().await?;
    // The first failed for the tenth time and its refusal was refused; the
    // second went through.
    assert_eq!(pushed.stopped, None);
    assert!(app.item(other).await?.remote_id.is_some());
    let rows = app.rows().await?;
    let now = app.now().as_second();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].attempts, 10);
    assert_eq!(rows[0].not_before, Some(now + 6 * HOUR));
    assert_eq!(app.item(refused).await?.residence, Residence::Instapaper);
    Ok(())
}

#[tokio::test]
async fn an_upload_with_no_file_in_the_queue_leaves_the_article_only_here_with_a_notice(
) -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.upload().await?;
    app.sql("UPDATE outbox SET attachment = NULL").await?;
    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, None);
    assert_eq!(app.endpoints(), []);
    let reason = Refusal::NotAccepted;
    assert_eq!(app.notices(), [Notice::OnlyHere { item, reason }]);
    let kept = app.item(item).await?;
    assert_eq!((kept.residence, kept.remote_id), (Residence::Local, None));
    assert_eq!(app.rows().await?, []);
    assert!(app.pulls_all().await?);
    app.sync().await
}

/// The save is told to wait by a 429 while the user deletes the article, and
/// Instapaper never heard of either.
#[tokio::test]
async fn a_save_that_surely_did_not_arrive_cancels_out_with_the_delete_of_its_article() -> TestResult
{
    for error in [
        ApiError::RateLimited { retry_after: None },
        ApiError::Network(RequestFailure::Dns),
        ApiError::Setup,
    ] {
        let app = App::new().await?;
        let (item, _) = app.save(PAGE).await?;
        let mut held = app.server.hold_next(Endpoint::SaveBookmark);
        app.server
            .script_on(Endpoint::SaveBookmark, [Step::Fail(error.clone())]);
        let (pushed, deleted) = tokio::join!(app.push(), async {
            arrived(&mut held).await;
            let deleted = app.act(move |t, now| delete(t, item, now, None)).await;
            held.release();
            deleted
        });
        deleted?;
        pushed?;
        let case = format!("{error:?}");
        assert_eq!(app.rows().await?, [], "{case}");
        app.calls();
        app.advance(DAY.unsigned_abs());
        app.push_all().await?;
        assert_eq!(app.calls(), [], "{case}");
        assert_eq!(app.server.bookmarks(), [], "{case}");
        assert_eq!(app.notices(), [], "{case}");
    }
    Ok(())
}

/// A save that went out before and may have arrived: its delete goes after it,
/// whatever the next try says.
#[tokio::test]
async fn a_save_that_may_have_arrived_before_is_not_cancelled_with_its_delete() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save(PAGE).await?;
    let timed_out = Step::Fail(ApiError::Network(RequestFailure::Timeout));
    app.server.script_on(Endpoint::SaveBookmark, [timed_out]);
    app.push().await?;
    app.act(move |t, now| delete(t, item, now, None)).await?;
    app.advance(DAY.unsigned_abs());
    app.pull().await?;
    app.advance(DAY.unsigned_abs());
    let dns = Step::Fail(ApiError::Network(RequestFailure::Dns));
    app.server.script_on(Endpoint::SaveBookmark, [dns]);
    app.push().await?;
    assert_eq!(app.queue().await?, ["save", "delete"]);
    Ok(())
}
