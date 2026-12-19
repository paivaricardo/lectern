// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a push must never lose: an article that is alive, a tag that the user
//! put on, a tag that they took off. Each test is a story that was found by a
//! review of the random histories, which compare the library before and after
//! every push.

use super::*;
use crate::instapaper::fake::Step;
use crate::instapaper::{ApiError, TagsApi};
use crate::net::RequestFailure;

const REDIRECTED: &str = "https://example.org/a-page?utm=1";

fn lost() -> Step {
    Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout))
}

/// The save of an address that Instapaper cleans arrived, its answer was lost,
/// and a pull brought the bookmark by the clean one: the user sees two copies.
async fn two_copies() -> TestResult<(App, ItemId, ItemId)> {
    let app = App::new().await?;
    app.server.redirect(REDIRECTED, PAGE);
    let (mine, _) = app.save(REDIRECTED).await?;
    app.server.script_on(Endpoint::SaveBookmark, [lost()]);
    app.push().await?;
    app.advance(60);
    app.pull().await?;
    let ids = app.ids().await?;
    assert_eq!(ids.len(), 2, "two copies");
    app.calls();
    Ok((app, mine, ids[1]))
}

/// What is left after everything has gone through.
async fn settle(app: &App) -> TestResult<(Vec<ItemId>, usize)> {
    app.sync().await?;
    Ok((app.ids().await?, app.server.bookmarks().len()))
}

#[tokio::test]
async fn the_copy_saved_here_is_deleted_and_the_one_the_user_liked_stays() -> TestResult {
    let (app, mine, brought) = two_copies().await?;
    app.act(move |t, now| {
        like(t, brought, true, now)?;
        delete(t, mine, now, None)
    })
    .await?;
    app.advance(60);
    app.push().await?;
    assert_eq!(settle(&app).await?, (vec![brought], 1));
    assert!(app.item(brought).await?.liked);
    assert_eq!(app.notices(), []);
    Ok(())
}

#[tokio::test]
async fn the_copy_that_the_pull_brought_is_deleted_and_the_one_saved_here_stays() -> TestResult {
    let (app, mine, brought) = two_copies().await?;
    app.act(move |t, now| delete(t, brought, now, None)).await?;
    app.advance(60);
    app.push().await?;
    assert_eq!(settle(&app).await?, (vec![mine], 1));
    Ok(())
}

#[tokio::test]
async fn a_save_never_sent_does_not_take_the_bookmark_to_the_delete_of_the_older_copy() -> TestResult
{
    let (app, old) = App::with_page().await?;
    app.server.redirect(REDIRECTED, PAGE);
    let (mine, _) = app.save(REDIRECTED).await?;
    // Two copies in To Read; the user deletes the old one, offline.
    app.act(move |t, now| delete(t, old, now, None)).await?;
    app.push_all().await?;
    assert_eq!(settle(&app).await?, (vec![mine], 1));
    Ok(())
}

#[tokio::test]
async fn the_older_copy_deleted_while_the_save_is_held_does_not_take_the_new_one() -> TestResult {
    let (app, old) = App::with_page().await?;
    app.server.redirect(REDIRECTED, PAGE);
    let (mine, _) = app.save_held(REDIRECTED, Some(10)).await?;
    app.advance(3);
    let until = app.now().as_second() + 10;
    app.act(move |t, now| delete(t, old, now, Some(at(until))))
        .await?;
    app.advance(8);
    app.push().await?;
    app.advance(5);
    app.push().await?;
    assert_eq!(settle(&app).await?, (vec![mine], 1));
    Ok(())
}

/// The save of the same page, taken back and deleted, then both undone.
#[tokio::test]
async fn two_undos_in_a_row_leave_the_article_there() -> TestResult {
    let app = App::new().await?;
    let (first, _) = app.save(PAGE).await?;
    let deleted = app.act(move |t, now| delete(t, first, now, None)).await?;
    let (_, undo) = app.save(PAGE).await?;
    app.push_all().await?;
    // Ctrl+Z, Ctrl+Z: the row of the first save comes back with its old number,
    // before the delete of the second article.
    app.act(move |t, now| undo_save(t, &undo, now)).await?;
    app.act(move |t, now| undo_delete(t, &deleted, now)).await?;
    app.push().await?;
    assert_eq!(settle(&app).await?, (vec![first], 1));
    Ok(())
}

/// Offline: a tag is renamed, another is made with the old name and put on the
/// article of the first.
#[tokio::test]
async fn a_tag_that_takes_the_old_name_of_a_renamed_one_is_not_sent_before_the_rename() -> TestResult
{
    let app = App::new().await?;
    app.server.add_bookmark(NewBookmark::url(PAGE));
    let other = "https://example.org/other";
    app.server
        .add_bookmark(NewBookmark::url(other).tagged("GTK"));
    app.pull().await?;
    app.advance(60);
    let item = app.item_of(PAGE).await?;
    app.act(move |t, now| {
        let first = tags::find_by_name(t, "GTK")?.unwrap().id;
        add_tag(t, item, first, now)?;
        rename_tag(t, first, "GTK 3", now)?;
        let second = create_tag(t, "GTK", now)?;
        add_tag(t, item, second, now)
    })
    .await?;
    let before = app.tags_of(item).await?;
    app.push_all().await?;
    app.sync().await?;
    assert_eq!(app.tags_of(item).await?, before);
    assert_eq!(app.notices(), []);
    Ok(())
}

/// The same for a save, which takes the tags of its article along.
#[tokio::test]
async fn a_save_does_not_take_a_tag_by_the_name_that_a_rename_is_to_change() -> TestResult {
    let app = App::new().await?;
    app.server
        .add_bookmark(NewBookmark::url("https://example.org/other").tagged("GTK"));
    app.pull().await?;
    app.advance(60);
    let (item, _) = app.save(PAGE).await?;
    app.act(move |t, now| {
        let first = tags::find_by_name(t, "GTK")?.unwrap().id;
        rename_tag(t, first, "GTK 3", now)?;
        let second = create_tag(t, "GTK", now)?;
        add_tag(t, item, second, now)
    })
    .await?;
    let before = app.tags_of(item).await?;
    app.push_all().await?;
    app.sync().await?;
    assert_eq!(app.tags_of(item).await?, before);
    Ok(())
}

/// Another app gives a tag the name of one that the user made, and the pull
/// joins the two: a put on and a take off are on one tag.
#[tokio::test]
async fn a_tag_put_on_and_taken_off_after_the_pull_joined_two_tags_stays_off() -> TestResult {
    let app = App::new().await?;
    app.server
        .add_bookmark(NewBookmark::url(PAGE).tagged("GTK"));
    app.pull().await?;
    app.advance(60);
    let item = app.item_of(PAGE).await?;
    let gtk = app.server.tags()[0].id;
    // Offline: a new tag, on the article.
    app.act(move |t, now| {
        let tag = tags::create(t, "Rust")?;
        add_tag(t, item, tag, now)
    })
    .await?;
    app.server.other_app().rename_tag(gtk, "Rust").await?;
    app.pull().await?;
    app.act(move |t, now| {
        let tag = tags::find_by_name(t, "Rust")?.unwrap();
        remove_tag(t, item, tag.id, now)
    })
    .await?;
    app.push_all().await?;
    app.sync().await?;
    assert_eq!(app.tags_of(item).await?, [""; 0]);
    Ok(())
}

/// The save answered with a bookmark that a pull brought as another article:
/// the screen that shows the one brought is told that it is the first.
#[tokio::test]
async fn the_article_that_a_save_takes_in_place_of_the_one_a_pull_brought_is_told() -> TestResult {
    let (app, mine, brought) = two_copies().await?;
    app.push_all().await?;
    assert_eq!(
        app.notices(),
        [Notice::Merged {
            gone: brought,
            kept: mine
        }]
    );
    assert_eq!(settle(&app).await?, (vec![mine], 1));
    Ok(())
}

/// A tag of the article is renamed, and put on it again after the rename (as an
/// undo does): the tag does not exist on Instapaper yet, so its rename waits for
/// the row that makes it, and that row does not wait for the rename.
#[tokio::test]
async fn a_new_tag_put_on_again_after_its_rename_does_not_wait_for_the_rename() -> TestResult {
    let (app, item) = App::with_page().await?;
    let tag = app
        .act(move |t, now| {
            let tag = tags::create(t, "Rust")?;
            add_tag(t, item, tag, now)?;
            rename_tag(t, tag, "GTK1", now)?;
            remove_tag(t, item, tag, now)?;
            add_tag(t, item, tag, now)?;
            Ok(tag)
        })
        .await?;
    assert_eq!(app.queue().await?, ["rename_tag", "add_tag"]);
    app.push_all().await?;
    app.sync().await?;
    assert_eq!(app.tags_of(item).await?, ["GTK1"]);
    assert_eq!(app.queue().await?, [""; 0]);
    let renamed = app.act(move |t, _| tags::get(t, tag)).await?;
    assert_eq!(renamed.name, "GTK1");
    Ok(())
}

/// A tag is renamed, a new one takes its old name, and the first is renamed
/// again: the rename that stays is the first, so it goes before the new tag.
#[tokio::test]
async fn a_rename_that_is_queued_again_stays_before_the_tag_that_takes_the_old_name() -> TestResult
{
    let app = App::new().await?;
    app.server.add_bookmark(NewBookmark::url(PAGE));
    let other = "https://example.org/other";
    app.server
        .add_bookmark(NewBookmark::url(other).tagged("GTK"));
    app.pull().await?;
    app.advance(60);
    let item = app.item_of(PAGE).await?;
    app.act(move |t, now| {
        let first = tags::find_by_name(t, "GTK")?.unwrap().id;
        rename_tag(t, first, "GTK1", now)?;
        let second = create_tag(t, "GTK", now)?;
        add_tag(t, item, second, now)?;
        rename_tag(t, first, "Letters2", now)?;
        Ok(())
    })
    .await?;
    assert_eq!(
        app.queue().await?,
        ["rename_tag", "create_tag", "add_tag"],
        "one rename, the first"
    );
    app.push_all().await?;
    app.sync().await?;
    assert_eq!(app.tags_of(item).await?, ["GTK"]);
    let there = app.item_of(other).await?;
    assert_eq!(app.tags_of(there).await?, ["Letters2"]);
    Ok(())
}

/// A pull that is not a whole one does not meet the saves: the article that it
/// brought is there for the user, so a push that meets it later does not delete
/// it.
#[tokio::test]
async fn the_article_that_a_pull_brought_and_did_not_meet_is_not_deleted_by_the_push() -> TestResult
{
    let app = App::new().await?;
    app.server
        .add_bookmark(NewBookmark::url("https://example.org/other"));
    app.pull().await?;
    app.advance(60);
    let (item, _) = app.save(PAGE).await?;
    app.server.script_on(Endpoint::SaveBookmark, [lost()]);
    app.push().await?;
    app.act(move |t, now| delete(t, item, now, None)).await?;
    app.advance(60);
    app.pull_without_meeting().await?;
    let brought = app.ids().await?;
    assert_eq!(brought.len(), 2);
    app.advance(60);
    app.push().await?;
    assert_eq!(app.ids().await?, brought);
    assert_eq!(app.queue().await?, [""; 0]);
    assert_eq!(app.server.bookmarks().len(), 2);
    Ok(())
}

/// A wrong list of the server took a folder out of the library, and the user made
/// it again by its title before the next pull: the push links it to the folder of
/// the account, which has articles, and asks for a complete pull to put them in.
#[tokio::test]
async fn a_folder_that_a_wrong_list_took_away_and_is_made_again_brings_its_articles_back(
) -> TestResult {
    let app = App::new().await?;
    app.server
        .add_bookmark(NewBookmark::url(PAGE).in_folder("Work"));
    app.pull().await?;
    app.advance(60);
    let item = app.ids().await?[0];
    assert!(app.item(item).await?.folder_id.is_some());
    // The list lacked the folder: it is gone here, and its article is not in one.
    app.sql("DELETE FROM folders").await?;
    assert_eq!(app.item(item).await?.folder_id, None);

    app.act(|t, now| create_folder(t, "Work", now)).await?;
    app.push().await?;
    assert!(app.pulls_all().await?);
    app.advance(60);
    app.sync().await?;
    assert!(app.item(item).await?.folder_id.is_some());
    Ok(())
}

#[tokio::test]
async fn a_folder_made_again_that_has_no_articles_asks_for_no_complete_pull() -> TestResult {
    let app = App::new().await?;
    app.server.add_folder("Work");
    app.pull().await?;
    app.advance(60);
    app.sql("DELETE FROM folders").await?;
    app.act(|t, now| create_folder(t, "Work", now)).await?;
    app.push().await?;
    assert!(!app.pulls_all().await?);
    assert_eq!(app.act(|t, _| Ok(folders::list(t)?.len())).await?, 1);
    Ok(())
}

/// Two new tags, each renamed and then put on again, each rename older than the
/// put on of the other tag: neither may wait for the other, or none goes.
#[tokio::test]
async fn two_new_tags_renamed_and_put_on_again_do_not_wait_for_each_other_for_ever() -> TestResult {
    let app = App::new().await?;
    app.server.add_bookmark(NewBookmark::url(PAGE));
    app.server
        .add_bookmark(NewBookmark::url("https://example.org/other"));
    app.pull().await?;
    app.advance(60);
    let items = app.ids().await?;
    let ids = items.clone();
    app.act(move |t, now| {
        let one = tags::create(t, "One")?;
        let two = tags::create(t, "Two")?;
        add_tag(t, ids[0], one, now)?;
        add_tag(t, ids[1], two, now)?;
        rename_tag(t, one, "Uno", now)?;
        rename_tag(t, two, "Dos", now)?;
        remove_tag(t, ids[0], one, now)?;
        add_tag(t, ids[0], one, now)?;
        remove_tag(t, ids[1], two, now)?;
        add_tag(t, ids[1], two, now)
    })
    .await?;
    let before = app.tags_of(items[0]).await?;
    app.push_all().await?;
    app.advance(60);
    app.push_all().await?;
    assert_eq!(app.queue().await?, [""; 0]);
    app.sync().await?;
    assert_eq!(app.tags_of(items[0]).await?, before);
    assert_eq!(before, ["Uno"]);
    Ok(())
}

/// The rename of a tag fails, and a tag that takes its old name is put on an
/// article: it waits for the rename, and is not sent as an empty request.
#[tokio::test]
async fn a_tag_by_the_old_name_of_a_rename_that_failed_waits_for_it() -> TestResult {
    let app = App::new().await?;
    app.server.add_bookmark(NewBookmark::url(PAGE));
    app.server
        .add_bookmark(NewBookmark::url("https://example.org/other").tagged("GTK"));
    app.pull().await?;
    app.advance(60);
    let item = app.item_of(PAGE).await?;
    app.act(move |t, now| {
        let first = tags::find_by_name(t, "GTK")?
            .ok_or(LibraryError::NotFound)?
            .id;
        rename_tag(t, first, "GTK 3", now)?;
        let second = tags::create(t, "GTK")?;
        add_tag(t, item, second, now)
    })
    .await?;
    app.server.script_on(
        Endpoint::RenameTag,
        [Step::Fail(ApiError::Server {
            status: 503,
            retry_after: None,
        })],
    );
    app.push().await?;
    assert_eq!(app.queue().await?, ["rename_tag", "add_tag"]);
    app.advance(DAY_SECONDS);
    app.push_all().await?;
    assert_eq!(app.queue().await?, [""; 0]);
    app.sync().await?;
    assert_eq!(app.tags_of(item).await?, ["GTK"]);
    Ok(())
}

const DAY_SECONDS: u64 = 24 * 3_600;

/// A tag of one article is renamed to "Gnome", and to "Rust" while `held` is on
/// its way for the first rename, whose own answer is `answer`.
async fn renamed_twice(answer: Option<Step>, held: Endpoint) -> TestResult {
    let app = App::new().await?;
    app.server
        .add_bookmark(NewBookmark::url(PAGE).tagged("GTK"));
    app.pull().await?;
    app.advance(60);
    let item = app.item_of(PAGE).await?;
    let tag = app.act(|t, _| tags::find_by_name(t, "GTK")).await?;
    let tag = tag.ok_or("the tag of the bookmark")?.id;
    app.act(move |t, now| rename_tag(t, tag, "Gnome", now))
        .await?;
    app.server.script_on(Endpoint::RenameTag, answer);
    let mut held = app.server.hold_next(held);
    let (pushed, renamed) = tokio::join!(app.push(), async {
        arrived(&mut held).await;
        let renamed = app.act(move |t, now| rename_tag(t, tag, "Rust", now)).await;
        held.release();
        renamed
    });
    assert!(renamed?);
    pushed?;
    // The same push sends the second name, and nothing is told.
    assert_eq!(app.queue().await?, [""; 0]);
    let there = app.server.other_app().list_tags().await?;
    assert_eq!(
        there.iter().map(|tag| &tag.name).collect::<Vec<_>>(),
        ["Rust"]
    );
    app.sync().await?;
    assert_eq!(app.tags_of(item).await?, ["Rust"]);
    assert_eq!(app.notices(), []);
    Ok(())
}

#[tokio::test]
async fn a_tag_renamed_again_while_its_rename_is_on_its_way_gets_the_last_name() -> TestResult {
    renamed_twice(None, Endpoint::RenameTag).await
}

#[tokio::test]
async fn a_tag_renamed_again_while_an_unreadable_answer_comes_gets_the_last_name() -> TestResult {
    let unreadable = Step::LoseAnswer(ApiError::InvalidResponse);
    renamed_twice(Some(unreadable), Endpoint::RenameTag).await
}

/// The name that was refused is not the one that the tag has now, which was
/// never sent.
#[tokio::test]
async fn a_tag_renamed_again_after_its_rename_was_refused_gets_the_last_name() -> TestResult {
    let message = String::new();
    let refused = Step::Fail(ApiError::BadRequest { message });
    renamed_twice(Some(refused), Endpoint::ListTags).await
}

/// A pull writes its pages one by one, and meets the saves at its end: until
/// then the user sees the article that they saved and the one that the page
/// brought, and can like this one and delete the other.
async fn both_on_screen() -> TestResult<(App, ItemId, ItemId)> {
    let app = App::new().await?;
    let (mine, _) = app.save(PAGE).await?;
    app.server.script_on(Endpoint::SaveBookmark, [lost()]);
    app.push().await?;
    app.advance(60);
    app.pull_without_meeting().await?;
    let ids = app.ids().await?;
    assert_eq!(ids.len(), 2, "two copies");
    Ok((app, mine, ids[1]))
}

#[tokio::test]
async fn the_copy_that_the_user_liked_before_the_pull_ended_is_not_deleted_with_the_other(
) -> TestResult {
    let (app, mine, brought) = both_on_screen().await?;
    app.act(move |t, now| {
        like(t, brought, true, now)?;
        delete(t, mine, now, None)
    })
    .await?;
    // The end of the pull.
    assert_eq!(app.act(|t, _| after_pull(t)).await?, []);
    assert_eq!(app.queue().await?, ["like"]);
    assert!(app.pulls_all().await?);
    assert_eq!(settle(&app).await?, (vec![brought], 1));
    assert!(app.item(brought).await?.liked);
    Ok(())
}

/// Another article with the address that has no bookmark says nothing of the
/// save, so the bookmark that it may have made is deleted as ever.
#[tokio::test]
async fn a_copy_that_is_only_here_does_not_keep_the_bookmark_of_the_one_deleted() -> TestResult {
    let app = App::new().await?;
    let (mine, _) = app.save(PAGE).await?;
    app.server.script_on(Endpoint::SaveBookmark, [lost()]);
    app.push().await?;
    let here = app
        .act(move |t, now| {
            let mut here = NewItem::new(Origin::Url, Residence::Local, now);
            here.url = Some(PAGE.to_owned());
            let (here, _) = items::upsert(t, &here)?;
            delete(t, mine, now, None)?;
            Ok(here)
        })
        .await?;
    assert_eq!(app.queue().await?, ["save", "delete"]);
    app.advance(60);
    assert_eq!(settle(&app).await?, (vec![here], 0));
    Ok(())
}

/// The undo of that delete: the two are one again, as with no delete at all.
#[tokio::test]
async fn the_undo_of_a_delete_before_the_pull_ended_leaves_one_article() -> TestResult {
    let (app, mine, _) = both_on_screen().await?;
    let deleted = app.act(move |t, now| delete(t, mine, now, None)).await?;
    let back = app.act(move |t, now| undo_delete(t, &deleted, now)).await?;
    assert!(matches!(back, Restored::Back { item, .. } if item == mine));
    app.act(|t, _| after_pull(t)).await?;
    assert_eq!(settle(&app).await?, (vec![mine], 1));
    Ok(())
}
