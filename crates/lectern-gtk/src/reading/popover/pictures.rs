// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the popover, in `_build/pictures/` (never committed): each
//! page, light and dark, in a wide window and in a narrow one, to be looked at
//! next to `design/screenshots/reader/reader-settings-*.png`.

use lectern_core::reader::settings::{Background, ReaderSettings, TextFont, TextSize};
use relm4::{adw, gtk};

use adw::prelude::*;

use super::tests::Scene;
use crate::testing::display::{resize, wait_for_frames, wait_until, Look};
use crate::testing::picture::{self, NARROW, WIDE};

#[gtk::test]
fn the_pages_of_the_popover_in_pictures() {
    let stored = ReaderSettings {
        background: Background::Sepia,
        text_font: TextFont::Literata,
        size: TextSize::new(110).expect("a size"),
        ..ReaderSettings::default()
    };
    let scene = Scene::shipped(stored);
    scene.until(|settings| settings.background == Background::Sepia);
    for shot in [WIDE, NARROW] {
        resize(&scene.window, shot.width, shot.height);
        for look in [Look::Light, Look::Dark] {
            look.apply();
            wait_for_frames(&scene.window, 2);
            scene.open();
            wait_for_frames(&scene.popover, 4);
            let name = |page: &str| format!("reading-popover-{page}-{}-{}", shot.name, look.name());
            picture::save(&scene.popover, &name("main"));

            crate::reading::popover::tests::Scene::row(&scene.popover, "Text Layout")
                .emit_clicked();
            wait_until("the page", || scene.pages() == 2);
            wait_for_frames(&scene.popover, 4);
            picture::save(&scene.popover, &name("text-layout"));
            scene.popover.popdown();
            wait_until("closed", || !scene.popover.is_visible());

            scene.open();
            crate::reading::popover::tests::Scene::row(&scene.popover, "Advanced").emit_clicked();
            wait_until("the page", || scene.pages() == 2);
            wait_for_frames(&scene.popover, 4);
            picture::save(&scene.popover, &name("advanced"));
            scene.popover.popdown();
            wait_until("closed", || !scene.popover.is_visible());
        }
    }

    // Right to left: the arrows, the back button and the values change sides.
    resize(&scene.window, WIDE.width, WIDE.height);
    Look::Light.apply();
    gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    scene.open();
    wait_for_frames(&scene.popover, 4);
    picture::save(&scene.popover, "reading-popover-main-wide-light-rtl");
    Scene::row(&scene.popover, "Text Layout").emit_clicked();
    wait_until("the page", || scene.pages() == 2);
    wait_for_frames(&scene.popover, 4);
    picture::save(&scene.popover, "reading-popover-text-layout-wide-light-rtl");
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

/// The sizes that nobody tries: the text of the whole interface at 200 % and a
/// window of 360. No label is cut with an ellipsis.
#[gtk::test]
fn the_pages_of_the_popover_with_text_at_200_percent_in_a_window_of_360() {
    let settings = gtk::Settings::default().expect("the settings of the display");
    let before = settings.gtk_xft_dpi();
    // 96 dpi is 100 %: Pango reads the resolution in 1024ths.
    settings.set_gtk_xft_dpi(2 * 96 * 1024);
    let stored = ReaderSettings {
        size: TextSize::new(200).expect("a size"),
        ..ReaderSettings::default()
    };
    let scene = Scene::with(stored);
    scene.until(|settings| settings.size.percent() == 200);
    resize(&scene.window, 360, 640);
    wait_for_frames(&scene.window, 4);

    let cut = |scene: &Scene| -> Vec<String> {
        crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::Label>(
            &scene.popover,
        )
        .iter()
        .filter(|label| label.is_mapped() && label.layout().is_ellipsized())
        .map(|label| label.label().to_string())
        .collect()
    };
    for page in ["main", "Text Layout", "Advanced"] {
        scene.open();
        if page != "main" {
            Scene::row(&scene.popover, page).emit_clicked();
            wait_until("the page", || scene.pages() == 2);
        }
        wait_for_frames(&scene.popover, 4);
        let name = page.to_lowercase().replace(' ', "-");
        picture::save(
            &scene.popover,
            &format!("reading-popover-{name}-360-text-200"),
        );
        // The popover is a surface of its own: with text at 200 % it asks for
        // what the words need, and may be wider than the window. It is never
        // cut to fit.
        eprintln!("{page}: the popover is {} wide", scene.popover.width());
        assert_eq!(
            cut(&scene),
            Vec::<String>::new(),
            "{page}: labels cut by an ellipsis"
        );
        scene.popover.popdown();
        wait_until("closed", || !scene.popover.is_visible());
    }
    settings.set_gtk_xft_dpi(before);
}
