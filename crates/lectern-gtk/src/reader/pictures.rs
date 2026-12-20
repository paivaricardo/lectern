// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the page of the article, to put beside the approved ones in
//! `design/screenshots/reader/`. They go to `_build/pictures/` and not into git.
//! The page is the real WebKit with the real shell, on the real core with a
//! library in memory.

use lectern_core::facade::answer::Saved;
use lectern_core::facade::input::Document;
use lectern_core::reader::settings::Background;
use lectern_core::reader::style::Theme;
use relm4::gtk;

use super::tests::{open_id, Bench};
use super::Input;
use crate::contract::Layout;
use crate::testing::display::{run_for, wait_for_frames, wait_until, Look};
use crate::testing::fixture::Fixture;
use crate::testing::picture::{self, NARROW, WIDE};

/// An article with headings, a formula, code, a table, footnotes and a picture:
/// the one that the page of the core is proved on.
const SPECIMEN: &str = include_str!("../../../lectern-core/src/reader/fixtures/page/article-en.md");

/// The reader on a library that holds the specimen, and the article open.
fn specimen() -> Bench {
    let fixture = Fixture::new();
    let core = fixture.core();
    let document = Document::new("specimen.md", SPECIMEN.as_bytes()).expect("a document");
    let Ok(Saved::New { item, .. }) = fixture.run(core.upload(document)) else {
        panic!("the document was not saved");
    };
    let bench = Bench::over_real(fixture);
    bench.open(open_id(item));
    let waited = std::time::Instant::now();
    while waited.elapsed() < std::time::Duration::from_secs(15)
        && bench.tester.model().place().is_none()
    {
        crate::testing::display::run_for(std::time::Duration::from_millis(100));
        bench.tester.process_events();
    }
    bench.wait_for_the_article();
    bench
}

/// Changes the background and waits for the page to be given the new style.
fn background(bench: &Bench, background: Background) {
    let core = bench.tester.model().services.core.clone();
    bench
        .fixture
        .run(lectern_core::facade::ReaderDoor::change_reader_settings(
            &core,
            Box::new(move |settings| settings.background = background),
        ))
        .expect("the settings");
    wait_until("the page to have the new background", || {
        bench.tester.process_events();
        bench
            .tester
            .model()
            .style_attrs()
            .is_some_and(|attrs| attrs.background == background)
    });
}

/// Takes the page at the wide and the narrow sizes, in both looks.
fn photograph(bench: &Bench, name: &str) {
    photograph_in(bench, name, &[WIDE, NARROW]);
}

fn photograph_in(bench: &Bench, name: &str, shots: &[picture::Shot]) {
    for &shot in shots {
        bench.tester.send_input(Input::Layout(if shot.width < 700 {
            Layout::Pages
        } else {
            Layout::Split
        }));
        for look in [Look::Light, Look::Dark] {
            look.apply();
            let dark = look == Look::Dark;
            // A background that the person chose does not follow the system.
            wait_until("the page to follow the colours of the system", || {
                bench.tester.process_events();
                bench.tester.model().style_attrs().is_some_and(|attrs| {
                    attrs.background != Background::System || (attrs.theme == Theme::Dark) == dark
                })
            });
            // The page repaints after the sheet is applied: a few frames.
            wait_for_frames(&bench.window, 12);
            picture::photograph(&bench.window, shot, look, name);
        }
    }
}

/// Takes the page where the person has read down to `place`: the part with the
/// table and the picture.
fn lower(bench: &Bench, place: f64, name: &str) {
    use crate::webview::bridge::PageLink;
    use lectern_core::reader::protocol::{Command, Goto};
    bench.tester.model().view_handle().send(Command::Goto {
        to: Goto::Place(place),
    });
    wait_until("the page to be where it was sent", || {
        bench.tester.process_events();
        bench
            .tester
            .model()
            .place()
            .is_some_and(|now| (now - place).abs() < 0.08)
    });
    run_for(std::time::Duration::from_millis(600));
    photograph_in(bench, name, &[WIDE]);
}

#[gtk::test]
fn the_specimen_in_pictures() {
    let bench = specimen();
    photograph(&bench, "reader-specimen");
}

#[gtk::test]
fn the_lower_part_of_the_specimen_in_pictures() {
    let bench = specimen();
    lower(&bench, 0.6, "reader-specimen-lower");
}

#[gtk::test]
fn the_specimen_on_sepia_in_pictures() {
    let bench = specimen();
    background(&bench, Background::Sepia);
    photograph(&bench, "reader-specimen-sepia");
}

#[gtk::test]
fn the_specimen_on_dark_and_black_in_pictures() {
    let bench = specimen();
    background(&bench, Background::Dark);
    photograph(&bench, "reader-specimen-darkbg");
}
