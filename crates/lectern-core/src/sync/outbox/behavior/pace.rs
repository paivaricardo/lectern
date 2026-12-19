// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! How often Instapaper is asked while it is down, or asks to be left alone:
//! what `Pushed::next` says, and when a row that keeps failing is given up.

use super::*;
use crate::instapaper::fake::Step;
use crate::instapaper::ApiError;
use crate::net::RequestFailure;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;

fn timeout() -> ApiError {
    ApiError::Network(RequestFailure::Timeout)
}

/// An account with `rows` articles, each liked: one row of the queue for each.
async fn liked(rows: usize) -> TestResult<App> {
    let app = App::new().await?;
    for page in 0..rows {
        app.server
            .add_bookmark(NewBookmark::url(format!("https://example.org/{page}")));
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
    app.calls();
    Ok(app)
}

fn failing() -> ApiError {
    ApiError::Server {
        status: 503,
        retry_after: None,
    }
}

#[tokio::test]
async fn a_429_that_asks_for_an_hour_leaves_the_whole_queue_alone_for_an_hour() -> TestResult {
    let app = liked(6).await?;
    // The first row fails for a minute, the second is told to wait an hour.
    app.server.script_on(
        Endpoint::LikeBookmark,
        [
            Step::Fail(failing()),
            Step::Fail(ApiError::RateLimited {
                retry_after: Some(Duration::from_secs(3_600)),
            }),
        ],
    );
    let pushed = app.push().await?;
    let started = app.now().as_second();
    assert_eq!(pushed.stopped, Some(Stopped::RateLimited));
    assert_eq!(pushed.next, Some(at(started + HOUR)));
    let rows = app.rows().await?;
    assert_eq!(rows.len(), 6);
    assert!(rows
        .iter()
        .all(|row| row.not_before == Some(started + HOUR)));
    // The first one failed, the others did nothing.
    let attempts: Vec<u32> = rows.iter().map(|row| row.attempts).collect();
    assert_eq!(attempts, [1, 0, 0, 0, 0, 0]);

    app.calls();
    app.advance(u64::try_from(HOUR - 1)?);
    assert_eq!(app.push().await?.stopped, Some(Stopped::RateLimited));
    assert_eq!(app.calls(), []);
    app.advance(1);
    assert_eq!(app.push_all().await?, 6);
    Ok(())
}

#[tokio::test]
async fn while_the_server_is_down_the_pushes_grow_apart_whatever_the_queue_has() -> TestResult {
    for rows in [2, 20, 200] {
        let app = liked(rows).await?;
        app.server.fail_all(failing());
        let start = app.now().as_second();
        let mut gaps = Vec::new();
        let mut requests = 0;
        let mut last = start;
        while app.now().as_second() < start + 6 * HOUR {
            let pushed = app.push().await?;
            assert_eq!(pushed.stopped, Some(Stopped::Failing), "{rows} rows");
            requests += app.calls().len();
            let next = pushed.next.ok_or("no time for the next push")?.as_second();
            let now = app.now().as_second();
            gaps.push(next - now);
            // A push that a new action starts meanwhile finds the whole queue
            // waiting, and asks for nothing.
            app.advance(1);
            let meanwhile = app.push().await?;
            assert_eq!(app.calls(), [], "{rows} rows, {} s into the wait", 1);
            assert_eq!(meanwhile.next, pushed.next, "{rows} rows");
            app.advance(u64::try_from(next - now - 1)?);
            last = now;
        }
        assert!(last > start);
        // A minute, and twice as long each time, up to six hours.
        let minutes = [1, 2, 4, 8, 16, 32, 64, 128, 256];
        assert_eq!(
            gaps[..9],
            minutes.map(|minutes| minutes * MINUTE),
            "{rows} rows"
        );
        // Two requests for each push: no more rows are asked than the first two.
        assert_eq!(requests, 2 * gaps.len(), "{rows} rows");
        assert!(gaps.len() < 12, "{rows} rows: {} pushes", gaps.len());
    }
    Ok(())
}

#[tokio::test]
async fn a_row_that_fails_for_a_day_with_no_pull_is_never_refused() -> TestResult {
    let (app, item) = App::with_page().await?;
    app.act(move |t, now| move_item(t, item, Destination::Archive, now))
        .await?;
    app.server.fail_all(timeout());
    let start = app.now().as_second();
    let mut turns = 0;
    while app.now().as_second() < start + 24 * HOUR {
        turns += 1;
        assert!(turns < 40, "the pushes do not grow apart");
        let pushed = app.push().await?;
        let next = pushed.next.ok_or("the row left the queue")?.as_second();
        assert_eq!(app.notices(), [], "after {turns} pushes");
        app.advance(u64::try_from(next - app.now().as_second())?);
    }
    // Ten attempts and more, and the row is still there.
    let rows = app.rows().await?;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].attempts > 10);
    app.server.end_outage();
    app.sync().await?;
    assert!(app.item(item).await?.archived);
    Ok(())
}

#[tokio::test]
async fn a_row_is_refused_only_if_a_whole_pull_ended_after_the_failure_before_the_last(
) -> TestResult {
    // When the pull ended, after, at the time of, or before the failure before the
    // last one.
    for (offset, refused) in [(1, true), (0, false), (-1, false)] {
        let (app, item) = App::with_page().await?;
        app.act(move |t, now| like(t, item, true, now)).await?;
        app.server.fail_all(failing());
        app.sql("UPDATE sync_state SET pulled_at = 0").await?;
        // Nine failures, the last of them at `failed`; the row is due again.
        let failed = app.now().as_second() + 2 * HOUR;
        let due = failed + 256 * MINUTE;
        let pulled = failed + offset;
        app.act(move |t, _| {
            t.execute("UPDATE outbox SET attempts = 9, not_before = ?1", [due])?;
            t.execute("UPDATE sync_state SET pulled_at = ?1", [pulled])?;
            Ok(())
        })
        .await?;
        app.advance(u64::try_from(due + 1 - app.now().as_second())?);
        app.push().await?;
        let case = format!("pulled at {offset} s from the failure");
        assert_eq!(app.rows().await?.len(), usize::from(!refused), "{case}");
        assert_eq!(app.notices().len(), usize::from(refused), "{case}");
    }
    Ok(())
}

#[tokio::test]
async fn the_time_of_the_next_push_is_read_from_an_index_and_not_from_the_files() -> TestResult {
    let app = App::new().await?;
    let plan = app
        .act(|t, _| {
            let mut statement = t.prepare(&format!("EXPLAIN QUERY PLAN {}", push::NEXT_TIME))?;
            let rows = statement.query_map([0], |row| row.get::<_, String>(3))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?.join("; "))
        })
        .await?;
    assert!(plan.contains("INDEX"), "{plan}");
    assert!(!plan.contains("SCAN"), "{plan}");
    Ok(())
}

// --- The pause of a 429 ---------------------------------------------------------

impl App {
    async fn paused_until(&self) -> TestResult<Option<i64>> {
        Ok(self
            .act(|t, _| {
                Ok(t.query_row("SELECT paused_until FROM sync_state", [], |row| row.get(0))?)
            })
            .await?)
    }
}

fn limited(seconds: Option<u64>) -> ApiError {
    ApiError::RateLimited {
        retry_after: seconds.map(Duration::from_secs),
    }
}

#[tokio::test]
async fn only_a_429_writes_the_pause_with_the_time_the_server_asked_for() -> TestResult {
    // The error, and the pause that it writes.
    let cases = [
        (limited(Some(120)), Some(120)),
        (limited(None), Some(15 * MINUTE)),
        // Nothing to wait for, nothing to keep.
        (limited(Some(0)), None),
        (limited(Some(3 * 24 * 3_600)), Some(24 * HOUR)),
        (failing(), None),
        (timeout(), None),
        (ApiError::Network(RequestFailure::Dns), None),
        (ApiError::Unauthorized, None),
    ];
    for (error, wait) in cases {
        let app = liked(2).await?;
        app.server
            .fail_next_on(Endpoint::LikeBookmark, error.clone());
        app.push().await?;
        let expected = wait.map(|wait| app.now().as_second() + wait);
        assert_eq!(app.paused_until().await?, expected, "{error:?}");
    }
    Ok(())
}

#[tokio::test]
async fn while_a_429_holds_nothing_is_sent_for_the_old_rows_nor_the_new_ones() -> TestResult {
    let app = liked(2).await?;
    app.server
        .fail_next_on(Endpoint::LikeBookmark, limited(Some(HOUR.unsigned_abs())));
    let started = app.now().as_second();
    app.push().await?;
    // A new action, and a push that it starts.
    let item = app.ids().await?[0];
    app.act(move |t, now| move_item(t, item, Destination::Archive, now))
        .await?;
    app.calls();
    app.advance(600);
    let pushed = app.push().await?;
    assert_eq!(app.calls(), []);
    assert_eq!(pushed.stopped, Some(Stopped::RateLimited));
    assert_eq!(pushed.next, Some(at(started + HOUR)));
    assert_eq!((pushed.sent, pushed.waiting), (0, 3));
    // The new row is held too, and goes with the others.
    let rows = app.rows().await?;
    assert!(rows
        .iter()
        .all(|row| row.not_before == Some(started + HOUR)));
    app.advance(u64::try_from(HOUR - 600)?);
    assert_eq!(app.push_all().await?, 3);
    Ok(())
}

#[tokio::test]
async fn a_push_that_finds_the_pause_with_an_empty_queue_says_when_to_ask_again() -> TestResult {
    let app = liked(1).await?;
    app.server
        .fail_next_on(Endpoint::LikeBookmark, limited(Some(HOUR.unsigned_abs())));
    let started = app.now().as_second();
    app.push().await?;
    app.sql("DELETE FROM outbox").await?;
    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, Some(Stopped::RateLimited));
    assert_eq!(pushed.next, Some(at(started + HOUR)));
    Ok(())
}

#[tokio::test]
async fn the_pause_is_over_when_its_time_is_past_and_it_need_not_be_cleared() -> TestResult {
    let app = liked(1).await?;
    app.server
        .fail_next_on(Endpoint::LikeBookmark, limited(Some(MINUTE.unsigned_abs())));
    app.push().await?;
    let paused = app.paused_until().await?;
    app.advance(61);
    assert_eq!(app.push_all().await?, 1);
    assert_eq!(app.paused_until().await?, paused);
    // A complete pull does not clear it either.
    app.act(|t, _| account::request_complete_pull(t)).await?;
    assert_eq!(app.paused_until().await?, paused);
    Ok(())
}

#[tokio::test]
async fn a_pause_further_ahead_than_the_longest_wait_is_a_clock_that_was_corrected() -> TestResult {
    let app = liked(1).await?;
    let far = app.now().as_second() + 2 * 24 * 3_600;
    app.act(move |t, _| {
        t.execute("UPDATE sync_state SET paused_until = ?1", [far])?;
        Ok(())
    })
    .await?;
    assert_eq!(app.push_all().await?, 1);
    // The next 429 writes it again.
    app.act(|t, now| like(t, ItemId(1), false, now)).await?;
    app.server.fail_next_on(
        Endpoint::UnlikeBookmark,
        limited(Some(MINUTE.unsigned_abs())),
    );
    app.push().await?;
    assert_eq!(
        app.paused_until().await?,
        Some(app.now().as_second() + MINUTE)
    );
    Ok(())
}

#[tokio::test]
async fn the_pause_belongs_to_the_account() -> TestResult {
    // Disconnecting, connecting again, and replacing the account clear it.
    for how in ["disconnect", "connect", "replace"] {
        let app = liked(1).await?;
        app.server
            .fail_next_on(Endpoint::LikeBookmark, limited(Some(HOUR.unsigned_abs())));
        app.push().await?;
        assert!(app.paused_until().await?.is_some(), "{how}");
        match how {
            "disconnect" => account::disconnect(&app.library).await?,
            "connect" => app.connect().await?,
            _ => {
                app.change_account().await?;
            }
        }
        assert_eq!(app.paused_until().await?, None, "{how}");
    }
    Ok(())
}

#[tokio::test]
async fn the_next_push_is_at_the_time_of_the_row_that_waits_the_least() -> TestResult {
    let app = liked(2).await?;
    let now = app.now().as_second();
    let (late, soon) = (now + 2 * HOUR, now + 10 * MINUTE);
    app.act(move |t, _| {
        t.execute("UPDATE outbox SET not_before = ?1 WHERE id = 1", [late])?;
        t.execute("UPDATE outbox SET not_before = ?1 WHERE id = 2", [soon])?;
        Ok(())
    })
    .await?;
    let pushed = app.push().await?;
    assert_eq!((pushed.sent, pushed.waiting), (0, 2));
    assert_eq!(pushed.next, Some(at(now + 10 * MINUTE)));
    Ok(())
}

#[tokio::test]
async fn a_stop_puts_the_rest_of_the_queue_off_as_long_as_the_row_that_waits_the_most() -> TestResult
{
    let app = App::new().await?;
    for page in 0..3 {
        app.server
            .add_bookmark(NewBookmark::url(format!("https://example.org/{page}")));
    }
    app.pull().await?;
    app.advance(60);
    let items = app.ids().await?;
    app.act(move |t, now| {
        // One request for the two tags of the first article.
        for name in ["Rust", "GTK"] {
            let tag = create_tag(t, name, now)?;
            add_tag(t, items[0], tag, now)?;
        }
        like(t, items[1], true, now)?;
        like(t, items[2], true, now)
    })
    .await?;
    // The first of the two rows has failed three times before.
    app.sql("UPDATE outbox SET attempts = 3 WHERE id = (SELECT min(id) FROM outbox WHERE action = 'add_tag')")
        .await?;
    app.server.fail_all(failing());
    app.sql("DELETE FROM outbox WHERE action = 'create_tag'")
        .await?;
    let now = app.now().as_second();
    let pushed = app.push().await?;
    assert_eq!(pushed.stopped, Some(Stopped::Failing));
    let rows = app.rows().await?;
    let last = rows.last().ok_or("no rows")?;
    // 3 failures and this one: eight minutes.
    assert_eq!(last.not_before, Some(now + 8 * MINUTE));
    Ok(())
}

#[tokio::test]
async fn a_pause_of_exactly_the_longest_wait_holds_and_one_second_more_does_not() -> TestResult {
    for (more, held) in [(0, true), (1, false)] {
        let app = liked(1).await?;
        let until = app.now().as_second() + 24 * HOUR + more;
        app.act(move |t, _| {
            t.execute("UPDATE sync_state SET paused_until = ?1", [until])?;
            Ok(())
        })
        .await?;
        let sent = app.push().await?.sent;
        assert_eq!(sent, u64::from(!held), "{more} s more");
    }
    Ok(())
}
