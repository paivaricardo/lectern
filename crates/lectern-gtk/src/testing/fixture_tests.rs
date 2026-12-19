// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Proofs of the library of `Fixture::with_library`: that it holds an article
//! in each state a row can be in, that what the core reads from it (the
//! sidebar, the folders, the choices of a move) and what the scripted door
//! serves (the rows and the lists) say the same, and that the awkward titles
//! are there.

use std::time::Duration;

use lectern_core::facade::input::Destination;
use lectern_core::facade::row::{Reading, TextState};
use lectern_core::library::types::{Residence, View};
use relm4::tokio::time::timeout;

use super::fixture::sample::{
    ARCHIVED_FAVORITE_ONLY_HERE, DOCUMENT, ESSAYS, FAVORITE_ON_THE_WAY, FINISHED_LONG_TITLE,
    GARDEN, IN_THE_WORK_FOLDER, KEPT_HERE, NOT_DOWNLOADED, NO_TEXT_TO_SHOW, ONLY_HERE_IN_A_FOLDER,
    PLAIN, UNUSED, WEB, WORK,
};
use super::fixture::Fixture;

/// What the future answers; a test of the fixture does not wait for ever.
fn answered<T>(fixture: &Fixture, future: impl std::future::Future<Output = T>) -> T {
    fixture
        .run(async { timeout(Duration::from_secs(5), future).await })
        .expect("it answered")
}

fn titles(rows: &[lectern_core::facade::row::Row]) -> Vec<&str> {
    rows.iter()
        .map(|row| row.item.title.as_deref().expect("a title"))
        .collect()
}

#[test]
fn the_library_has_an_article_in_each_state_a_row_can_be_in() {
    let fixture = Fixture::with_library();

    let favorite = fixture.row(FAVORITE_ON_THE_WAY);
    assert!(favorite.item.liked && !favorite.item.archived);
    // What was seen (45%), not the place that went to Instapaper (40%).
    assert_eq!(
        favorite.reading(),
        Reading::Started {
            progress: 0.45,
            left: std::num::NonZeroU32::new(2)
        }
    );
    assert_eq!(favorite.tags.len(), 2);

    let archived = fixture.row(NOT_DOWNLOADED);
    assert!(archived.item.archived);
    assert_eq!(archived.text, TextState::NotDownloaded);
    assert_eq!(archived.reading(), Reading::NotDownloaded);

    let finished = fixture.row(FINISHED_LONG_TITLE);
    assert!(finished.item.archived);
    assert_eq!(finished.reading(), Reading::Finished);

    let in_work = fixture.row(IN_THE_WORK_FOLDER);
    assert_eq!(in_work.folder.as_deref(), Some(WORK));
    assert_eq!(in_work.item.residence, Residence::Instapaper);
    assert_eq!(
        in_work.place(),
        Destination::Folder(fixture.folder(WORK).id)
    );

    let only_here = fixture.row(ONLY_HERE_IN_A_FOLDER);
    assert_eq!(only_here.item.residence, Residence::Local);
    assert_eq!(only_here.folder.as_deref(), Some(KEPT_HERE));
    assert_eq!(only_here.tags, [fixture.tag(GARDEN)]);

    let tagged = fixture.row(PLAIN);
    assert_eq!(tagged.tags, [fixture.tag(ESSAYS)]);
    assert!(matches!(
        tagged.reading(),
        Reading::NotStarted { minutes: Some(_) }
    ));

    let blank = fixture.row(NO_TEXT_TO_SHOW);
    assert_eq!(blank.text, TextState::Unavailable);

    let both = fixture.row(ARCHIVED_FAVORITE_ONLY_HERE);
    assert!(both.item.liked && both.item.archived);
    assert_eq!(both.item.residence, Residence::Local);

    let document = fixture.row(DOCUMENT);
    assert_eq!(document.item.url, None);
    // Newest first: the list shows them in this order.
    let rows = fixture.rows();
    assert_eq!(
        titles(&rows),
        [
            DOCUMENT,
            ARCHIVED_FAVORITE_ONLY_HERE,
            NO_TEXT_TO_SHOW,
            NOT_DOWNLOADED,
            ONLY_HERE_IN_A_FOLDER,
            IN_THE_WORK_FOLDER,
            FINISHED_LONG_TITLE,
            FAVORITE_ON_THE_WAY,
            PLAIN,
        ]
    );
}

#[test]
fn some_titles_are_long_and_some_have_an_ampersand_and_an_angle_bracket() {
    let fixture = Fixture::with_library();
    let rows = fixture.rows();
    let titles = titles(&rows);
    assert!(titles.iter().any(|title| title.chars().count() > 120));
    assert!(titles.iter().any(|title| title.contains('&')));
    assert!(titles.iter().any(|title| title.contains('<')));
    // The author is awkward too, for the line under the title.
    assert!(rows
        .iter()
        .filter_map(|row| row.item.author.as_deref())
        .any(|author| author.contains('&') || author.contains('<')));
}

#[test]
fn the_sidebar_that_the_core_reads_follows_from_the_library() {
    let fixture = Fixture::with_library();
    let core = fixture.core();

    let sidebar = answered(&fixture, core.sidebar(5, None)).expect("a sidebar");
    assert_eq!(
        (sidebar.inbox, sidebar.favorites, sidebar.archive),
        (4, 2, 3)
    );
    let folders: Vec<_> = sidebar
        .folders
        .iter()
        .map(|entry| {
            (
                entry.folder.title.as_str(),
                entry.folder.residence,
                entry.items,
            )
        })
        .collect();
    assert_eq!(
        folders,
        [
            (WORK, Residence::Instapaper, 1),
            (KEPT_HERE, Residence::Local, 1)
        ]
    );
    // The most used tag first, and a tag with no article is not in the sidebar.
    let tags: Vec<_> = sidebar
        .tags
        .iter()
        .map(|count| (count.tag.name.as_str(), count.items))
        .collect();
    assert_eq!(tags[0], (ESSAYS, 3));
    assert_eq!(sidebar.tags_total, 3);
    assert!(!tags.iter().any(|(name, _)| *name == UNUSED));
    assert!(tags.iter().any(|(name, _)| *name == WEB));

    // The tag with no article is in the list of all tags.
    let all = answered(&fixture, core.tags(String::new(), 10)).expect("the tags");
    assert!(all.iter().any(|count| count.tag.name == UNUSED));
}

#[test]
fn what_the_core_offers_for_a_move_follows_from_the_residence_of_the_article() {
    let fixture = Fixture::with_library();
    let core = fixture.core();

    // An article on Instapaper goes only into a folder that is there too.
    let on_instapaper = fixture.row(PLAIN);
    let choices = answered(&fixture, core.move_choices(on_instapaper.item.id)).expect("choices");
    let accepts: Vec<_> = choices
        .folders
        .iter()
        .map(|choice| (choice.folder.title.as_str(), choice.accepts))
        .collect();
    assert_eq!(accepts, [(WORK, true), (KEPT_HERE, false)]);

    let only_here = fixture.row(DOCUMENT);
    let choices = answered(&fixture, core.move_choices(only_here.item.id)).expect("choices");
    assert!(choices.folders.iter().all(|choice| choice.accepts));
}

#[test]
fn the_door_serves_the_lists_that_follow_from_the_library() {
    let fixture = Fixture::with_library();
    let (core, _script) = fixture.scripted();
    let list = |view| {
        answered(&fixture, core.list(view, None, 20))
            .expect("a page")
            .rows
    };

    assert_eq!(
        titles(&list(View::Inbox)),
        [DOCUMENT, NO_TEXT_TO_SHOW, FAVORITE_ON_THE_WAY, PLAIN]
    );
    assert_eq!(
        titles(&list(View::Liked)),
        [ARCHIVED_FAVORITE_ONLY_HERE, FAVORITE_ON_THE_WAY]
    );
    assert_eq!(
        titles(&list(View::Archive)),
        [
            ARCHIVED_FAVORITE_ONLY_HERE,
            NOT_DOWNLOADED,
            FINISHED_LONG_TITLE
        ]
    );
    assert_eq!(
        titles(&list(View::Folder(fixture.folder(WORK).id))),
        [IN_THE_WORK_FOLDER]
    );
    assert_eq!(
        titles(&list(View::Folder(fixture.folder(KEPT_HERE).id))),
        [ONLY_HERE_IN_A_FOLDER]
    );
    assert_eq!(
        titles(&list(View::Tag(fixture.tag(ESSAYS).id))),
        [ARCHIVED_FAVORITE_ONLY_HERE, FAVORITE_ON_THE_WAY, PLAIN]
    );
    // The counts of the sidebar are the lengths of the lists.
    let sidebar = answered(&fixture, core.sidebar(5, None)).expect("a sidebar");
    assert_eq!(
        usize::try_from(sidebar.inbox).expect("a count"),
        list(View::Inbox).len()
    );
    assert_eq!(
        usize::try_from(sidebar.archive).expect("a count"),
        list(View::Archive).len()
    );
    assert_eq!(
        usize::try_from(sidebar.favorites).expect("a count"),
        list(View::Liked).len()
    );

    // One row, by its id, is what the library has.
    let row = fixture.row(PLAIN);
    assert_eq!(answered(&fixture, core.item(row.item.id)), Ok(row));
}

#[test]
fn the_other_libraries_are_what_they_were() {
    let empty = Fixture::new();
    assert!(empty.rows().is_empty());
    let plain = Fixture::with_articles(3);
    assert_eq!(
        titles(&plain.rows()),
        ["Article 3", "Article 2", "Article 1"]
    );
    let sidebar = answered(&plain, plain.core().sidebar(5, None)).expect("a sidebar");
    assert_eq!(sidebar.inbox, 3);
}
