// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A week offline: a thousand actions wait, and one push sends them: how many
//! requests it makes, and how long each transaction takes.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::*;
use crate::instapaper::ApiError;
use crate::net::RequestFailure;

/// The bookmarks that the account had before the week.
const OLD: usize = 400;

/// The most that a transaction of the push may take, with the request to the
/// fake that follows it. In the debug build, with the library in memory, the
/// longest took 9 ms, the median 0.2 ms, and the whole push 0.4 s for 800
/// requests; the first third, with the longest queue, took 6 times the last,
/// so a transaction costs what the queue has left, and no more. This limit is
/// for a machine that has other work.
const LONGEST: Duration = Duration::from_secs(1);

/// A week with no network: an action every ten minutes, and a push after every
/// hundred, which stops at once.
struct Week<'a> {
    app: &'a App,
    actions: usize,
}

impl Week<'_> {
    async fn act(
        &mut self,
        change: impl FnOnce(&mut Transaction<'_>, Timestamp) -> Result<(), LibraryError>
            + Send
            + 'static,
    ) -> TestResult {
        self.app.act(change).await?;
        self.done().await
    }

    async fn save(&mut self, url: &str) -> TestResult<ItemId> {
        let (item, _) = self.app.save(url).await?;
        self.done().await?;
        Ok(item)
    }

    async fn done(&mut self) -> TestResult {
        self.actions += 1;
        self.app.advance(604);
        if self.actions.is_multiple_of(100) {
            let pushed = self.app.push().await?;
            assert_eq!(pushed.stopped, Some(Stopped::Offline));
            assert_eq!(pushed.sent, 0);
        }
        Ok(())
    }
}

#[tokio::test]
async fn a_thousand_actions_after_a_week_offline_go_in_one_push_of_short_transactions() -> TestResult
{
    let app = App::new().await?;
    let mut items = Vec::new();
    for number in 0..OLD {
        let url = format!("https://example.org/old/{number}");
        app.server.add_bookmark(NewBookmark::url(&url));
    }
    app.pull().await?;
    app.advance(60);
    for number in 0..OLD {
        items.push(
            app.item_of(&format!("https://example.org/old/{number}"))
                .await?,
        );
    }

    app.server.fail_all(ApiError::Network(RequestFailure::Dns));
    let mut week = Week {
        app: &app,
        actions: 0,
    };
    let tag = app.act(|t, now| create_tag(t, "Rust", now)).await?;
    week.done().await?;
    // A hundred pages with a tag and a place: three actions, one request.
    for number in 0..100 {
        let item = week
            .save(&format!("https://example.org/new/{number}"))
            .await?;
        week.act(move |t, now| add_tag(t, item, tag, now)).await?;
        week.act(move |t, now| move_item(t, item, Destination::Archive, now).map(drop))
            .await?;
    }
    // A hundred and fifty articles of the account to the Archive, with the tag.
    for item in items[..150].iter().copied() {
        week.act(move |t, now| move_item(t, item, Destination::Archive, now).map(drop))
            .await?;
        week.act(move |t, now| add_tag(t, item, tag, now)).await?;
    }
    // A hundred and fifty liked, all but one read to the middle.
    for item in items[150..300].iter().copied() {
        week.act(move |t, now| like(t, item, true, now)).await?;
    }
    for item in items[150..299].iter().copied() {
        let progress = Progress {
            percentage: 0.5,
            timestamp: app.now(),
        };
        week.act(move |t, now| record_progress(t, item, progress, now))
            .await?;
    }
    // The last hundred deleted.
    for item in items[300..].iter().copied() {
        week.act(move |t, now| delete(t, item, now, None).map(drop))
            .await?;
    }
    assert_eq!(week.actions, 1_000);
    assert_eq!(app.rows().await?.len(), 1_000);

    // Nothing of the week counts as an attempt, or waits.
    let untouched = |row: &Row| (row.attempts, row.not_before, row.sent_at) == (0, None, None);
    assert!(app.rows().await?.iter().all(untouched));
    assert_eq!(app.notices(), []);
    app.calls();

    // The network is back, and a push sends all, each transaction short.
    app.server.end_outage();
    let marks = Mutex::new(Vec::new());
    let account = app.server.user().id;
    let pushed = push(
        &app.library,
        &app.server,
        account,
        || {
            marks.lock().unwrap().push(Instant::now());
            app.now()
        },
        |_| {},
    )
    .await?;
    let mut marks = marks.into_inner()?;
    marks.push(Instant::now());
    let turns: Vec<Duration> = marks.windows(2).map(|pair| pair[1] - pair[0]).collect();

    assert_eq!(pushed.stopped, None);
    assert_eq!(pushed.waiting, 0);
    // All the actions arrive, but those that a save carries (its tag and its
    // place) do not make a request of their own.
    assert_eq!(pushed.sent, 1_000);
    assert_eq!(app.calls().len(), 800);
    assert_eq!(
        turns.len(),
        801,
        "a transaction for each request, and one more"
    );
    let longest = turns.iter().max().copied().unwrap_or_default();
    assert!(longest < LONGEST, "{longest:?}");
    assert_eq!(app.rows().await?, []);
    // The pull of the tests reads one page, and a week's changes are more.
    app.assert_same().await
}
