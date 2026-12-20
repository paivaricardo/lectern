// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The reader and its state (TAR-090): the pane keeps the article and the
//! layout in the state of the modules, and shows the words of the place that a
//! module sets under the title, in place of its own.

use super::tests::{open_item, Bench};
use super::*;
use crate::testing::fixture::{sample, Fixture};

#[gtk::test]
fn the_state_follows_the_article_and_the_layout_that_the_pane_is_given() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let state = bench.tester.model().state();
    assert_eq!(state.data().article, None);

    bench.open(open_item(&row));
    assert_eq!(state.data().article, Some(open_item(&row)));

    bench.tester.send_input(Input::Layout(Layout::Pages));
    bench.tester.process_events();
    assert_eq!(state.data().layout, Layout::Pages);

    // The row changed under the pane (favorited): the same article, updated.
    let liked = OpenItem {
        liked: true,
        ..open_item(&row)
    };
    bench.tester.send_input(Input::Update(liked));
    bench.tester.process_events();
    assert_eq!(state.data().article, Some(liked));

    bench.open_nothing();
    assert_eq!(state.data().article, None);
}

#[gtk::test]
fn the_words_of_the_place_take_the_subtitle_and_with_none_it_is_the_readers_own() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let state = bench.tester.model().state();

    bench.open(open_item(&row));
    bench.wait_for_the_article();
    // With no words of the place, the subtitle is what it was before the state.
    assert_eq!(
        bench.header_title(),
        (sample::PLAIN.to_owned(), "6 min read".to_owned())
    );

    state.set_place(Some("Page 2 of 6".to_owned()));
    bench.wait_for("the words of the place", |_| {
        bench.header_title().1 == "Page 2 of 6"
    });
    assert_eq!(bench.header_title().0, sample::PLAIN, "the title stays");

    state.set_place(None);
    bench.wait_for("the reader's own words", |_| {
        bench.header_title().1 == "6 min read"
    });

    // The words of an article are not the next article's, nor the quiet page's.
    state.set_place(Some("Page 3 of 6".to_owned()));
    bench.open_nothing();
    assert_eq!(state.data().place, None);
    assert_eq!(bench.header_title(), ("Lectern".to_owned(), String::new()));
}
