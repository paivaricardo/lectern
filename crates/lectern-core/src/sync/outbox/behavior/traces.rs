// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Taking back the row of a command on the place, the like or a tag: at each
//! state of the row.

use super::*;
use crate::instapaper::fake::Step;
use crate::instapaper::ApiError;
use crate::net::RequestFailure;

impl App {
    /// A move, as the facade makes it: the place it had, and the trace.
    async fn moved(&self, item: ItemId, to: Destination) -> TestResult<(Place, Trace)> {
        Ok(self
            .act(move |t, now| {
                let trace = trace(t, item, Thing::Place)?;
                let before = move_item(t, item, to, now)?;
                Ok((before, traced(t, trace)?))
            })
            .await?)
    }

    async fn liked(&self, item: ItemId, liked: bool) -> TestResult<Trace> {
        Ok(self
            .act(move |t, now| {
                let trace = trace(t, item, Thing::Like)?;
                like(t, item, liked, now)?;
                traced(t, trace)
            })
            .await?)
    }

    async fn tagged(&self, item: ItemId, name: &'static str) -> TestResult<(TagId, Trace)> {
        Ok(self
            .act(move |t, now| {
                let tag = create_tag(t, name, now)?;
                let trace = trace(t, item, Thing::Tag(tag))?;
                add_tag(t, item, tag, now)?;
                Ok((tag, traced(t, trace)?))
            })
            .await?)
    }

    async fn has_left(&self, trace: &Trace) -> TestResult<bool> {
        let trace = trace.clone();
        Ok(self.act(move |t, _| left(t, &trace)).await?)
    }

    /// The rows of the queue, each with its id and what it says.
    async fn queue_rows(&self) -> TestResult<Vec<String>> {
        Ok(self
            .act(|t, _| {
                let mut rows = t.prepare(
                    "SELECT json_array(id, item_id, action, data, attempts, not_before, sent_at)
                     FROM outbox ORDER BY id",
                )?;
                let rows = rows.query_map([], |row| row.get(0))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .await?)
    }

    async fn untraced(&self, trace: &Trace) -> TestResult<bool> {
        let trace = trace.clone();
        Ok(self.act(move |t, _| untrace(t, &trace)).await?)
    }
}

#[tokio::test]
async fn a_move_taken_back_before_it_leaves_leaves_no_row_and_sends_nothing() -> TestResult {
    let (app, item) = App::with_page().await?;
    let (before, trace) = app.moved(item, Destination::Archive).await?;
    assert_eq!(app.queue().await?, ["move"]);
    assert!(app.untraced(&trace).await?);
    app.act(move |t, _| items::set_place(t, item, before))
        .await?;
    assert_eq!(app.queue().await?, Vec::<String>::new());
    app.push_all().await?;
    assert_eq!(app.endpoints(), []);
    Ok(())
}

#[tokio::test]
async fn a_row_that_took_the_place_of_another_gives_it_back_when_it_is_taken() -> TestResult {
    let (app, item) = App::with_page().await?;
    let first = app.liked(item, true).await?;
    let second = app.liked(item, false).await?;
    assert_eq!(app.queue().await?, ["like"]);
    assert!(app.untraced(&second).await?);
    // What the first asked for is in the queue, and goes.
    assert_eq!(app.queue().await?, ["like"]);
    app.act(move |t, _| items::set_liked(t, item, true)).await?;
    app.push_all().await?;
    assert_eq!(app.endpoints(), [Endpoint::LikeBookmark]);
    assert!(app.bookmark(PAGE).is_some_and(|bookmark| bookmark.liked));
    // And that one, taken back too, leaves nothing.
    assert!(!app.untraced(&first).await?, "its row was sent");
    Ok(())
}

#[tokio::test]
async fn a_row_that_was_sent_or_answered_is_not_taken_back() -> TestResult {
    let (app, item) = App::with_page().await?;
    let (_, trace) = app.moved(item, Destination::Archive).await?;
    // The request left, and its answer is not known.
    app.sql("UPDATE outbox SET sent_at = 1").await?;
    assert!(!app.untraced(&trace).await?);
    assert_eq!(app.queue().await?, ["move"], "the row stays as it is");

    // Answered: the row is gone.
    app.push_all().await?;
    assert_eq!(app.queue().await?, Vec::<String>::new());
    assert!(!app.untraced(&trace).await?);
    Ok(())
}

#[tokio::test]
async fn a_row_taken_back_after_a_pull_asks_for_a_complete_one_and_not_before() -> TestResult {
    let (app, item) = App::with_page().await?;
    let (_, trace) = app.moved(item, Destination::Archive).await?;
    assert!(app.untraced(&trace).await?);
    assert!(
        !app.pulls_all().await?,
        "no pull since: nothing was passed over"
    );

    let (_, trace) = app.moved(item, Destination::Archive).await?;
    app.advance(5);
    // The pull passes over the bookmark, whose row waits.
    app.pull().await?;
    assert!(!app.pulls_all().await?);
    assert!(app.untraced(&trace).await?);
    assert!(app.pulls_all().await?);
    Ok(())
}

#[tokio::test]
async fn a_tag_taken_back_before_it_leaves_leaves_no_row() -> TestResult {
    let (app, item) = App::with_page().await?;
    let (tag, trace) = app.tagged(item, "Rust").await?;
    assert_eq!(app.queue().await?, ["create_tag", "add_tag"]);
    assert!(app.untraced(&trace).await?);
    app.act(move |t, _| tags::remove_from_item(t, item, tag))
        .await?;
    // The tag was made by the same command here, and is the caller's to take.
    assert_eq!(app.queue().await?, ["create_tag"]);
    Ok(())
}

#[tokio::test]
async fn the_rows_that_a_command_that_queued_nothing_replaced_come_back() -> TestResult {
    let app = App::new().await?;
    // An article whose save never left: what takes back a change adds no row.
    let (item, _) = app.save("https://example.org/not-sent").await?;
    app.act(move |t, now| like(t, item, true, now)).await?;
    let before = app.queue().await?;
    assert!(before.contains(&"like".to_owned()));
    let trace = app.liked(item, false).await?;
    assert!(!app.queue().await?.contains(&"like".to_owned()));
    // A pull ends meanwhile: it passes over no bookmark that this command
    // changed, since it queued no row, and a complete one is not asked for.
    app.advance(5);
    app.pull().await?;
    assert!(app.untraced(&trace).await?);
    assert_eq!(app.queue().await?, before);
    assert!(!app.pulls_all().await?);
    Ok(())
}

#[tokio::test]
async fn the_row_of_another_tag_is_not_the_row_of_the_command() -> TestResult {
    let app = App::new().await?;
    // An article whose save never left: taking a tag off adds no row.
    let (item, _) = app.save("https://example.org/not-sent").await?;
    app.tagged(item, "Rust").await?;
    let (gtk, _) = app.tagged(item, "GTK").await?;
    // The row of the other tag was tried: if it were taken for the command's,
    // the command would count as sent.
    app.sql(
        "UPDATE outbox SET attempts = 1
         WHERE id = (SELECT min(id) FROM outbox WHERE action = 'add_tag')",
    )
    .await?;
    let before = app.queue_rows().await?;
    let trace = app
        .act(move |t, now| {
            let trace = trace(t, item, Thing::Tag(gtk))?;
            remove_tag(t, item, gtk, now)?;
            traced(t, trace)
        })
        .await?;
    assert!(app.untraced(&trace).await?);
    assert_eq!(app.queue_rows().await?, before);
    Ok(())
}

#[tokio::test]
async fn the_row_of_a_like_is_not_the_row_of_a_move() -> TestResult {
    let app = App::new().await?;
    // An article whose save never left: taking a move back adds no row.
    let (item, _) = app.save("https://example.org/not-sent").await?;
    app.act(move |t, now| like(t, item, true, now)).await?;
    app.moved(item, Destination::Archive).await?;
    // The like was tried: if it were taken for the command's row, the command
    // would count as sent.
    app.sql("UPDATE outbox SET attempts = 1 WHERE action = 'like'")
        .await?;
    let before = app.queue_rows().await?;
    let (_, trace) = app.moved(item, Destination::Inbox).await?;
    assert!(app.untraced(&trace).await?);
    assert_eq!(app.queue_rows().await?, before);
    Ok(())
}

#[tokio::test]
async fn a_row_that_the_save_without_an_answer_may_carry_is_not_taken_back() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save("https://example.org/in-flight").await?;
    // The save left, with the tags and the place of the rows that follow it, and
    // its answer was lost.
    app.sql("UPDATE outbox SET sent_at = 1").await?;
    let (_, trace) = app.tagged(item, "Rust").await?;
    let before = app.queue().await?;
    assert!(!app.untraced(&trace).await?);
    assert_eq!(app.queue().await?, before, "the row stays");

    // One that the save did not leave behind it is taken back: nothing was sent.
    let (other, _) = app.save("https://example.org/not-sent").await?;
    let (_, trace) = app.moved(other, Destination::Archive).await?;
    assert!(app.untraced(&trace).await?);
    Ok(())
}

#[tokio::test]
async fn a_row_that_was_tried_is_not_taken_back_for_its_answer_may_be_lost() -> TestResult {
    let (app, item) = App::with_page().await?;
    let (_, trace) = app.moved(item, Destination::Archive).await?;
    assert!(!app.has_left(&trace).await?);
    // A move has no mark of what was sent: a try that failed is all there is.
    app.sql("UPDATE outbox SET attempts = 1").await?;
    assert!(app.has_left(&trace).await?);
    assert!(!app.untraced(&trace).await?);
    assert_eq!(app.queue().await?, ["move"]);
    Ok(())
}

#[tokio::test]
async fn a_row_that_the_save_answered_since_may_have_been_carried_by_it() -> TestResult {
    let app = App::new().await?;
    let (item, _) = app.save("https://example.org/to-be-answered").await?;
    let (_, trace) = app.tagged(item, "Rust").await?;
    assert!(!app.has_left(&trace).await?, "nothing went");
    // The save went with the tag and a pull met it: the article has its bookmark,
    // and the row of the command is there still.
    app.sql("DELETE FROM outbox WHERE action = 'save'").await?;
    app.sql("UPDATE items SET remote_id = 5").await?;
    assert!(app.has_left(&trace).await?);
    assert!(!app.untraced(&trace).await?);
    assert!(app.queue().await?.contains(&"add_tag".to_owned()));

    // A command made once the article had its bookmark is not carried by that
    // save.
    let (_, trace) = app.moved(item, Destination::Archive).await?;
    assert!(!app.has_left(&trace).await?);
    assert!(app.untraced(&trace).await?);
    Ok(())
}

#[tokio::test]
async fn the_rows_that_a_row_took_the_place_of_come_back_with_their_ids() -> TestResult {
    let (app, item) = App::with_page().await?;
    app.liked(item, true).await?;
    app.moved(item, Destination::Archive).await?;
    let before = app.queue_rows().await?;
    assert_eq!(before.len(), 2);
    let second = app.liked(item, false).await?;
    let third = app.moved(item, Destination::Inbox).await?.1;
    assert_ne!(app.queue_rows().await?, before);
    assert!(app.untraced(&third).await?);
    assert!(app.untraced(&second).await?);
    assert_eq!(
        app.queue_rows().await?,
        before,
        "the very rows, with their ids"
    );
    Ok(())
}

#[tokio::test]
async fn the_tags_that_go_in_one_request_are_marked_and_unmarked_together() -> TestResult {
    let (app, item) = App::with_page().await?;
    let (_, first) = app.tagged(item, "Rust").await?;
    let (_, second) = app.tagged(item, "GTK").await?;
    // It surely did not arrive: both can be taken back.
    app.server.script_on(
        Endpoint::TagBookmark,
        [Step::Fail(ApiError::Network(RequestFailure::Dns))],
    );
    assert_eq!(app.push().await?.stopped, Some(Stopped::Offline));
    assert!(!app.has_left(&first).await? && !app.has_left(&second).await?);
    // The push is cut with the request of both in the air: neither can.
    assert!(app.cut_push(Endpoint::TagBookmark).await?);
    assert!(app.has_left(&first).await? && app.has_left(&second).await?);
    Ok(())
}
