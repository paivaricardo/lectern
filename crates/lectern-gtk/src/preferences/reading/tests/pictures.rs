// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the Reading page in the dialog, wide, medium and narrow,
//! light and dark, in `_build/pictures/` (ignored by git), to be put beside
//! `design/screenshots/preferences/` by whoever reviews the screen: the top of
//! the page, its end, and the end with a custom address, with a wrong one and
//! with the fonts of the owner.

use super::*;
use crate::testing::display::Look;
use crate::testing::picture::{self, SHOTS};
use crate::testing::widget_inspection::{
    find_all_descendants_by_type, find_descendant_by_css_class,
};

/// The dialog, open on the Reading page over a window.
struct Shown {
    dialog: adw::PreferencesDialog,
    window: adw::ApplicationWindow,
    _fixture: Fixture,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.dialog.force_close();
        self.window.destroy();
    }
}

/// The window is born at the size of the shot: `gtk4-broadwayd` stops on the
/// second frame of this page when the window is resized with two rows of
/// numbers on screen at 400 px (`decode_nodes`), and nothing else is wrong.
fn shown(settings: ReaderSettings, fonts: Vec<FontEntry>, size: (i32, i32)) -> Shown {
    let app = start_application();
    let fixture = Fixture::new();
    let (core, _library, reader) = fixture.scripted_reader();
    *reader.settings.lock().expect("a lock") = settings;
    reader
        .on
        .reader_fonts
        .answer_with(move |()| Ok(fonts.clone()));
    let (toasts, _notices) = Notices::collect();
    let dialog = adw::PreferencesDialog::new();
    dialog.set_content_height(700);
    attach(&dialog, &Services { core, toasts });
    let window = adw::ApplicationWindow::new(&app);
    window.set_default_size(size.0, size.1);
    window.present();
    wait_until("the window", || window.is_mapped());
    dialog.set_visible_page_name("reading");
    dialog.present(Some(&window));
    wait_until("the dialog", || dialog.is_mapped());
    let page = find_descendant_by_css_class(&dialog, "preferences-reading").expect("the page");
    wait_until("the page", || page.is_sensitive());
    wait_for_frames(&window, 2);
    settle();
    Shown {
        dialog,
        window,
        _fixture: fixture,
    }
}

impl Shown {
    fn scroll(&self, to_end: bool) {
        let scrolled = find_all_descendants_by_type::<gtk::ScrolledWindow>(&self.dialog)
            .into_iter()
            .find(|scrolled| scrolled.is_mapped() && scrolled.vadjustment().upper() > 0.0)
            .expect("a scrolled window");
        let adjustment = scrolled.vadjustment();
        adjustment.set_value(if to_end {
            adjustment.upper() - adjustment.page_size()
        } else {
            0.0
        });
        wait_for_frames(&self.window, 2);
    }
}

const ADDRESS: &str = "https://search.example.org/?q=%s";

/// Takes the six pictures of a state: a fresh dialog at each size, which
/// `prepare` brings to the state, in the two looks.
fn photograph(
    state: &str,
    settings: &ReaderSettings,
    fonts: &[FontEntry],
    prepare: impl Fn(&Shown),
) {
    for shot in SHOTS {
        let shown = shown(settings.clone(), fonts.to_vec(), (shot.width, shot.height));
        prepare(&shown);
        for look in [Look::Light, Look::Dark] {
            let picture = picture::photograph(
                &shown.window,
                shot,
                look,
                &format!("preferences-reading-{state}"),
            );
            assert!(picture.colors > 10, "{state}: the picture is blank");
        }
    }
}

#[gtk::test]
fn the_top_and_the_end_of_the_page_in_pictures() {
    let stored = ReaderSettings::default();
    let fonts = [installed("Quire Serif"), installed("Tidewater Sans")];
    photograph("top", &stored, &fonts, |_| {});
    photograph("end", &stored, &fonts, |shown| shown.scroll(true));
}

#[gtk::test]
fn a_custom_address_in_pictures() {
    let stored = ReaderSettings {
        search_engine: SearchEngine::Custom(SearchAddress::new(ADDRESS).expect("an address")),
        ..ReaderSettings::default()
    };
    let fonts = [installed("Quire Serif"), installed("Tidewater Sans")];
    photograph("custom-end", &stored, &fonts, |shown| shown.scroll(true));
    photograph("wrong-end", &stored, &fonts, |shown| {
        shown.scroll(true);
        let address = find_all_descendants_by_type::<adw::EntryRow>(&shown.dialog)
            .into_iter()
            .find(|row| row.title() == "Search Address")
            .expect("the row");
        address.set_text("https://search.example.org/?q=");
        settle();
        shown.scroll(true);
    });
}

#[gtk::test]
fn the_other_backgrounds_and_a_font_of_the_owner_in_pictures() {
    let stored = ReaderSettings {
        background: Background::Sepia,
        text_font: TextFont::Custom(family("Quire Serif")),
        layout: Layout::TwoColumns,
        justify: true,
        ..ReaderSettings::default()
    };
    let fonts = [installed("Quire Serif")];
    photograph("sepia", &stored, &fonts, |_| {});
}
