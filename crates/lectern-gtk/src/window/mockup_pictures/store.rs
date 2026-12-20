// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! TAR-078: the pictures of the app for the store page and the README, of the
//! whole window on the made-up library of the mockup, at twice the size so
//! that the text is drawn sharp. They go to `_build/screenshots/`; the ones
//! that are kept are copied from there to `data/resources/screenshots/` once,
//! after the manager has seen them.
//!
//! Made on request:
//! `make test TEST_ARGS='-p lectern-gtk store_ -- --ignored'`.

use super::*;

const SCALE: f32 = 2.0;

fn folder() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_build/screenshots")
}

impl Scene {
    /// Takes the window as it is, in `look`, as `_build/screenshots/<name>.png`.
    fn store(&self, name: &str, look: Look) {
        look.apply();
        wait_for_frames(&self.window, 3);
        self.quiet();
        let picture = picture::save_scaled(&self.window, name, SCALE, &folder());
        assert!(picture.colors > 5, "{name}: a blank picture");
    }
}

#[gtk::test]
#[ignore = "a picture on request"]
fn store_inbox() {
    let scene = Scene::new();
    scene.reading();
    scene.store("inbox", Look::Light);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn store_dark() {
    let scene = Scene::on(Fixture::with_mockup_library(), in_sync(), |_, _| {
        View::Liked
    });
    scene.wait_for_the_list();
    scene.open_article("The Small Web Is Having a Moment");
    scene.wait_for_the_article();
    // The article is half read: the reader resumes there, and the picture
    // wants its top.
    scene.scroll_article(0.0);
    scene.store("dark", Look::Dark);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn store_search() {
    let scene = Scene::new();
    scene.reading();
    scene
        .shell
        .send_input(Msg::Action(crate::actions::catalog::Id::Search));
    scene.quiet();
    let entry = find_all_descendants_by_type::<gtk::SearchEntry>(&scene.window)
        .into_iter()
        .find(gtk::prelude::WidgetExt::is_mapped)
        .expect("the search entry");
    entry.set_text("carvalho");
    entry.set_position(-1);
    run_for(Duration::from_millis(1500));
    scene.quiet();
    scene.store("search", Look::Light);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn store_narrow() {
    let scene = Scene::new();
    scene.reading();
    scene.at(NARROW);
    scene.shell.send_input(Msg::ShowPage(Page::List));
    scene.quiet();
    scene.store("narrow-list", Look::Light);
    scene.shell.send_input(Msg::ShowPage(Page::Reader));
    scene.quiet();
    scene.store("narrow-reader", Look::Light);
}
