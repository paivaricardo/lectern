// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the page of the article, to put beside the approved ones in
//! `design/screenshots/shell/` and `design/screenshots/reader/`. They go to
//! `_build/pictures/` and not into git.

use std::time::Duration;

use lectern_core::facade::row::ArticleText;
use relm4::gtk;

use super::tests::{bare_row, long_markdown, open_item, text_of, Bench};
use super::{Input, Layout};
use crate::testing::display::{run_for, wait_for_frames, Look};
use crate::testing::fixture::{sample, Fixture};
use crate::testing::picture::{self, SHOTS};

/// Takes the page at the three sizes, in both looks.
fn photograph(bench: &Bench, name: &str) {
    for shot in SHOTS {
        bench.tester.send_input(Input::Layout(if shot.width < 700 {
            Layout::Pages
        } else {
            Layout::Split
        }));
        for look in [Look::Light, Look::Dark] {
            picture::photograph(&bench.window, shot, look, name);
        }
    }
}

fn article() -> (Bench, lectern_core::facade::row::Row) {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    (Bench::new(fixture), row)
}

#[gtk::test]
fn nothing_open_in_pictures() {
    let bench = Bench::new(Fixture::with_library());
    photograph(&bench, "reader-nothing");
}

#[gtk::test]
fn the_article_in_pictures() {
    let (bench, row) = article();
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    photograph(&bench, "reader-article");
}

#[gtk::test]
fn the_article_with_a_description_in_pictures() {
    let (bench, row) = article();
    {
        let mut world = bench.script.world.lock().expect("a lock");
        let row = world
            .iter_mut()
            .find(|each| each.item.id == row.item.id)
            .expect("the article");
        row.item.description = Some(
            "Long before screens, readers built furniture to hold a text still. What the humble \
             lectern teaches about attention."
                .to_owned(),
        );
    }
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    photograph(&bench, "reader-article-description");
}

#[gtk::test]
fn the_article_read_halfway_in_pictures() {
    let (bench, row) = article();
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    bench.read_to(0.4);
    wait_for_frames(&bench.window, 2);
    photograph(&bench, "reader-article-scrolled");
}

#[gtk::test]
fn a_head_with_less_in_pictures() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::DOCUMENT);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    photograph(&bench, "reader-article-document");
    let _ = bare_row();
}

#[gtk::test]
fn the_article_not_downloaded_in_pictures() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::NOT_DOWNLOADED);
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::NotDownloaded);
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| {
        reader.content == super::Content::NotDownloaded
    });
    wait_for_frames(&bench.window, 2);
    photograph(&bench, "reader-not-downloaded");
}

#[gtk::test]
fn the_article_with_no_text_in_pictures() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::NO_TEXT_TO_SHOW);
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::Unavailable);
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| {
        reader.content == super::Content::Unavailable
    });
    wait_for_frames(&bench.window, 2);
    photograph(&bench, "reader-no-text");
}

#[gtk::test]
fn a_damaged_text_in_pictures() {
    let (bench, row) = article();
    bench.script.on.text.answer(ArticleText::Damaged);
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| {
        reader.content == super::Content::Damaged
    });
    wait_for_frames(&bench.window, 2);
    photograph(&bench, "reader-damaged");
}

#[gtk::test]
fn the_band_of_the_other_device_in_pictures() {
    let (bench, row) = article();
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    bench.read_to(0.1);
    bench.tester.send_input(Input::Touched);
    bench.set_place_in_the_world(row.item.id, 0.6);
    bench.changed(row.item.id);
    bench.wait_for("the band", |reader| reader.banner.is_some());
    run_for(Duration::from_millis(400));
    photograph(&bench, "reader-band");
}

#[gtk::test]
fn a_paywalled_text_in_pictures() {
    let (bench, row) = article();
    let mut text = text_of(&long_markdown(), None);
    text.paywalled = true;
    bench.script.on.text.answer(ArticleText::Ready(text));
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    bench.read_to(1.0);
    wait_for_frames(&bench.window, 2);
    photograph(&bench, "reader-paywalled-end");
}

/// The page that waits. Its spinner never stops, and the headless display then
/// holds a frame for seconds: taken by hand with
/// `make test TEST_ARGS='-p lectern-gtk downloading -- --ignored'`.
#[gtk::test]
#[ignore = "a spinner on the headless display takes minutes: by hand"]
fn the_page_that_downloads_in_pictures() {
    super::WAIT.set(Duration::from_millis(20));
    let (bench, row) = article();
    let _gate = bench.script.on.text.hold();
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| {
        reader.content == super::Content::Downloading
    });
    photograph(&bench, "reader-downloading");
}
