// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The proofs of the pages of text: each of the six rows at both ends of its
//! range, the accessible name of its buttons, the two switches, Reset to
//! Defaults for its eight settings and no others, and the Advanced page. The core is the fake one of
//! `testing::scripted_reader`.

use std::time::Duration;

use lectern_core::reader::settings::{
    Background, ColumnWidth, FontFamily, LetterSpacing, LineHeight, Margins, ParagraphSpacing,
    ReaderSettings, TextFont, TextSize, WordSpacing,
};
use relm4::gtk::glib;
use relm4::{adw, gtk};

use adw::prelude::*;

use super::*;
use crate::reading::popover::tests::Scene;
use crate::testing::display::{run_for, wait_until};
use crate::testing::widget_inspection::{find_all_descendants_by_type, find_label_with_text};

/// The page of Text Layout in the scene's own popover, pushed as a person does.
fn text_page(scene: &Scene) -> adw::NavigationPage {
    scene.open();
    Scene::row(&scene.popover, "Text Layout").emit_clicked();
    wait_until("the page", || scene.pages() == 2);
    scene.view().visible_page().expect("a page")
}

fn the_value_of(page: &adw::NavigationPage, row: &str) -> String {
    let row = row_of(page, row);
    let labels = find_all_descendants_by_type::<gtk::Label>(&row);
    labels
        .iter()
        .find(|label| label.has_css_class("reading-value"))
        .expect("a value")
        .label()
        .to_string()
}

fn row_of(page: &adw::NavigationPage, name: &str) -> gtk::Box {
    let rows: Vec<gtk::Box> = find_all_descendants_by_type::<gtk::Box>(page)
        .into_iter()
        .filter(|row| row.has_css_class("reading-spin"))
        .filter(|row| find_label_with_text(row, name).is_some())
        .collect();
    assert_eq!(rows.len(), 1, "one row is called {name}");
    rows.into_iter().next().expect("a row")
}

/// One row: its name, the settings with it at its lowest and at its highest,
/// what each says, and what the value of the setting is.
struct Row {
    name: &'static str,
    lowest: fn(&mut ReaderSettings),
    highest: fn(&mut ReaderSettings),
    get: fn(&ReaderSettings) -> f64,
    low: &'static str,
    high: &'static str,
}

fn rows() -> Vec<Row> {
    vec![
        Row {
            name: "Line Height",
            lowest: |s| s.line_height = LineHeight::new(LineHeight::lowest()).expect("lowest"),
            highest: |s| s.line_height = LineHeight::new(LineHeight::highest()).expect("highest"),
            get: |s| s.line_height.get(),
            low: "1.2",
            high: "2.2",
        },
        Row {
            name: "Paragraph Spacing",
            lowest: |s| s.paragraph_spacing = ParagraphSpacing::new(0.0).expect("lowest"),
            highest: |s| s.paragraph_spacing = ParagraphSpacing::new(2.0).expect("highest"),
            get: |s| s.paragraph_spacing.get(),
            low: "Indent",
            high: "2.0",
        },
        Row {
            name: "Word Spacing",
            lowest: |s| s.word_spacing = WordSpacing::new(-10.0).expect("lowest"),
            highest: |s| s.word_spacing = WordSpacing::new(50.0).expect("highest"),
            get: |s| s.word_spacing.get(),
            low: "\u{2212}10%",
            high: "+50%",
        },
        Row {
            name: "Letter Spacing",
            lowest: |s| s.letter_spacing = LetterSpacing::new(-2.0).expect("lowest"),
            highest: |s| s.letter_spacing = LetterSpacing::new(10.0).expect("highest"),
            get: |s| s.letter_spacing.get(),
            low: "\u{2212}2%",
            high: "+10%",
        },
        Row {
            name: "Column Width",
            lowest: |s| s.column_width = ColumnWidth::new(45.0).expect("lowest"),
            highest: |s| s.column_width = ColumnWidth::new(90.0).expect("highest"),
            get: |s| s.column_width.get(),
            low: "45 characters",
            high: "90 characters",
        },
        Row {
            name: "Margins",
            lowest: |s| s.margins = Margins::new(12.0).expect("lowest"),
            highest: |s| s.margins = Margins::new(72.0).expect("highest"),
            get: |s| s.margins.get(),
            low: "12 px",
            high: "72 px",
        },
    ]
}

/// Two numbers of the settings are the same: they are steps of a grid, so a
/// hair of difference is none.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn settings_with(edit: fn(&mut ReaderSettings)) -> ReaderSettings {
    let mut settings = ReaderSettings::default();
    edit(&mut settings);
    settings
}

#[gtk::test]
fn each_row_goes_off_at_each_end_of_its_range_and_steps_by_the_step_of_the_design() {
    for row in rows() {
        // At the lowest: nothing below, and one step up.
        let scene = Scene::with(settings_with(row.lowest));
        scene.until(|settings| same((row.get)(settings), (row.get)(&settings_with(row.lowest))));
        let page = text_page(&scene);
        assert_eq!(the_value_of(&page, row.name), row.low, "{}", row.name);
        let decrease = Scene::button_in(&page, &format!("Decrease {}", row.name));
        let increase = Scene::button_in(&page, &format!("Increase {}", row.name));
        assert!(!decrease.is_sensitive(), "{} at its lowest", row.name);
        assert!(increase.is_sensitive(), "{} at its lowest", row.name);
        let before = (row.get)(&scene.live.settings());
        increase.emit_clicked();
        scene.until(|settings| (row.get)(settings) > before);
        let step = (row.get)(&scene.live.settings()) - before;
        assert!(step > 0.0 && step <= 25.0, "{}: a step of {step}", row.name);
        assert!(decrease.is_sensitive(), "{} is off the lowest", row.name);
        // The core was asked for the next value and no other setting moved.
        let asked = scene.asked();
        let made = asked.last().expect("a change");
        assert_eq!((row.get)(made), before + step, "{}", row.name);
        assert_eq!(made.size, TextSize::default());
        assert_eq!(made.background, Background::System);

        // At the highest: nothing above, and one step down.
        scene.reader.store(settings_with(row.highest));
        scene.until(|settings| same((row.get)(settings), (row.get)(&settings_with(row.highest))));
        assert_eq!(the_value_of(&page, row.name), row.high, "{}", row.name);
        assert!(!increase.is_sensitive(), "{} at its highest", row.name);
        assert!(decrease.is_sensitive(), "{} at its highest", row.name);
        let top = (row.get)(&scene.live.settings());
        decrease.emit_clicked();
        scene.until(|settings| (row.get)(settings) < top);
        assert!(increase.is_sensitive(), "{} is off the highest", row.name);
    }
}

#[gtk::test]
fn the_buttons_have_the_name_of_their_row_for_a_screen_reader() {
    let scene = Scene::new();
    let page = text_page(&scene);
    for row in rows() {
        for verb in ["Decrease", "Increase"] {
            let name = format!("{verb} {}", row.name);
            let button = Scene::button_in(&page, &name);
            assert_eq!(button.tooltip_text().as_deref(), Some(name.as_str()));
            assert!(button.has_css_class("circular"));
        }
    }
}

#[gtk::test]
fn a_button_that_is_held_repeats_until_it_is_let_go_or_the_range_ends() {
    let scene = Scene::new();
    let page = text_page(&scene);
    let increase = Scene::button_in(&page, "Increase Margins");
    let gesture = increase
        .observe_controllers()
        .into_iter()
        .find_map(|controller| controller.ok()?.downcast::<gtk::GestureClick>().ok())
        .expect("the press");
    gesture.emit_by_name::<()>("pressed", &[&1_i32, &0.0_f64, &0.0_f64]);
    // The time of a double click ends while the button is held: it is not the
    // end of the hold.
    gesture.emit_by_name::<()>("stopped", &[]);
    scene.until(|settings| settings.margins.get() > 24.0);
    // Held, it goes on to the end of the range, and there it stops by itself.
    scene.until(|settings| same(settings.margins.get(), 72.0));
    wait_until("the button to go off", || !increase.is_sensitive());
    gesture.emit_by_name::<()>("released", &[&1_i32, &0.0_f64, &0.0_f64]);
    assert!(same(scene.live.settings().margins.get(), 72.0));

    // Let go early: it does not go on.
    let decrease = Scene::button_in(&page, "Decrease Margins");
    let gesture = decrease
        .observe_controllers()
        .into_iter()
        .find_map(|controller| controller.ok()?.downcast::<gtk::GestureClick>().ok())
        .expect("the press");
    gesture.emit_by_name::<()>("pressed", &[&1_i32, &0.0_f64, &0.0_f64]);
    gesture.emit_by_name::<()>("released", &[&1_i32, &0.0_f64, &0.0_f64]);
    scene.until(|settings| same(settings.margins.get(), 60.0));
    let (context, end) = (
        glib::MainContext::default(),
        std::time::Instant::now() + FIRST_REPEAT + REPEAT * 3,
    );
    while std::time::Instant::now() < end {
        context.iteration(false);
    }
    run_for(Duration::from_millis(10));
    assert_eq!(
        scene.live.settings().margins.get(),
        60.0,
        "one press is one step"
    );
}

#[gtk::test]
fn the_switches_write_justify_and_hyphenate() {
    let scene = Scene::new();
    let page = text_page(&scene);
    let switches = find_all_descendants_by_type::<gtk::Switch>(&page);
    assert_eq!(switches.len(), 2);
    let (justify, hyphenate) = (&switches[0], &switches[1]);
    assert!(
        !justify.is_active() && hyphenate.is_active(),
        "off and on by default"
    );
    justify.set_active(true);
    scene.until(|settings| settings.justify);
    assert!(scene.asked().last().expect("a change").justify);
    hyphenate.set_active(false);
    scene.until(|settings| !settings.hyphenate);
    let made = scene.asked();
    assert!(!made.last().expect("a change").hyphenate);
    assert!(made.last().expect("a change").justify, "and Justify stays");
}

#[gtk::test]
fn reset_to_defaults_puts_back_the_eight_settings_of_the_page_and_no_other() {
    let scene = Scene::with(with_everything_changed());
    scene.until(|settings| settings.size == TextSize::new(150).expect("a size"));
    let page = text_page(&scene);
    Scene::row(&page, "Reset to Defaults").emit_clicked();
    scene.until(|settings| settings.justify == ReaderSettings::default().justify);

    let kept = scene.asked().pop().expect("a change");
    let mut expected = with_everything_changed();
    expected.reset_text_layout();
    assert_eq!(kept, expected);
    let defaults = ReaderSettings::default();
    assert_eq!(
        (
            kept.line_height,
            kept.paragraph_spacing,
            kept.word_spacing,
            kept.letter_spacing
        ),
        (
            defaults.line_height,
            defaults.paragraph_spacing,
            defaults.word_spacing,
            defaults.letter_spacing
        )
    );
    assert_eq!(
        (
            kept.column_width,
            kept.margins,
            kept.justify,
            kept.hyphenate
        ),
        (
            defaults.column_width,
            defaults.margins,
            defaults.justify,
            defaults.hyphenate
        )
    );
    // What is not of this page stays as it was.
    assert_eq!(kept.size, TextSize::new(150).expect("a size"));
    assert_eq!(kept.background, Background::Sepia);
    assert_eq!(kept.text_font, TextFont::Inter);
    assert_eq!(kept.layout, lectern_core::reader::settings::Layout::Paged);
}

fn with_everything_changed() -> ReaderSettings {
    ReaderSettings {
        size: TextSize::new(150).expect("a size"),
        background: Background::Sepia,
        text_font: TextFont::Inter,
        layout: lectern_core::reader::settings::Layout::Paged,
        line_height: LineHeight::new(2.0).expect("a height"),
        paragraph_spacing: ParagraphSpacing::new(0.0).expect("a spacing"),
        word_spacing: WordSpacing::new(20.0).expect("a spacing"),
        letter_spacing: LetterSpacing::new(3.0).expect("a spacing"),
        column_width: ColumnWidth::new(80.0).expect("a width"),
        margins: Margins::new(48.0).expect("a margin"),
        justify: true,
        hyphenate: false,
        ..ReaderSettings::default()
    }
}

#[gtk::test]
fn advanced_says_the_fonts_of_the_headings_and_of_the_code() {
    let scene = Scene::new();
    scene.open();
    Scene::row(&scene.popover, "Advanced").emit_clicked();
    wait_until("the page", || scene.pages() == 2);
    let page = scene.view().visible_page().expect("a page");
    assert_eq!(page.title(), "Advanced");
    let heading = Scene::row(&page, "Heading Font");
    let code = Scene::row(&page, "Code Font");
    assert!(find_label_with_text(&heading, "Same as Text").is_some());
    let monospace = find_label_with_text(&code, "System Monospace").expect("the name");
    // System Monospace is the monospace font of the system, drawn in its face.
    let family = relm4::gtk::pango::FontDescription::from_string(
        &adw::StyleManager::default().monospace_font_name(),
    )
    .family()
    .expect("a family in the monospace font of the system");
    let face = monospace.attributes().map(|list| list.to_string());
    assert!(
        face.as_deref()
            .is_some_and(|face| face.contains(family.as_str())),
        "System Monospace is drawn in {family}: {face:?}"
    );

    scene.reader.store(ReaderSettings {
        heading_font: Some(TextFont::Inter),
        code_font: FontFamily::new("Fira Code"),
        ..ReaderSettings::default()
    });
    wait_until("the fonts", || {
        find_label_with_text(&heading, "Inter").is_some()
            && find_label_with_text(&code, "Fira Code").is_some()
    });
}

#[gtk::test]
fn advanced_opens_the_page_of_each_font_and_preferences() {
    let scene = Scene::new();
    scene.open();
    Scene::row(&scene.popover, "Advanced").emit_clicked();
    wait_until("the page", || scene.pages() == 2);
    let page = scene.view().visible_page().expect("a page");
    Scene::row(&page, "Heading Font").emit_clicked();
    wait_until("the page of the headings", || scene.pages() == 3);
    Scene::button_in(&scene.view().visible_page().expect("a page"), "Back").emit_clicked();
    wait_until("Advanced", || scene.pages() == 2);
    Scene::row(&page, "Code Font").emit_clicked();
    wait_until("the page of the code", || scene.pages() == 3);
    Scene::button_in(&scene.view().visible_page().expect("a page"), "Back").emit_clicked();
    wait_until("Advanced", || scene.pages() == 2);

    Scene::row(&page, "Preferences").emit_clicked();
    wait_until("the popover to close", || !scene.popover.is_visible());
    assert_eq!(*scene.activated.borrow(), ["preferences"]);
}

#[test]
fn the_values_are_written_as_the_design_has_them() {
    assert_eq!(paragraph_spacing(1.0), "1.0");
    assert_eq!(paragraph_spacing(1.25), "1.25");
    assert_eq!(paragraph_spacing(0.5), "0.5");
    assert_eq!(paragraph_spacing(0.0), "Indent");
    assert_eq!(signed_percent(0.0), "Normal");
    assert_eq!(signed_percent(5.0), "+5%");
    assert_eq!(signed_percent(-10.0), "\u{2212}10%");
    assert_eq!(characters(65.0), "65 characters");
    assert_eq!(pixels(24.0), "24 px");
}

#[gtk::test]
fn a_page_that_is_visited_a_hundred_times_leaves_nothing_alive() {
    let scene = Scene::new();
    let first = scene.live.listeners();
    let mut pages = Vec::new();
    for name in ["Text Layout", "Advanced"] {
        for _ in 0..50 {
            scene.open();
            Scene::row(&scene.popover, name).emit_clicked();
            wait_until("the page", || scene.pages() == 2);
            pages.push(scene.view().visible_page().expect("a page").downgrade());
            Scene::button_in(&scene.view().visible_page().expect("a page"), "Back").emit_clicked();
            wait_until("the main page", || scene.pages() == 1);
        }
    }
    wait_until("the pages to be gone", || {
        pages.iter().all(|page| page.upgrade().is_none())
    });
    // The next change takes the listeners of the pages that are gone away.
    scene.button("Larger Text").emit_clicked();
    scene.until(|settings| settings.size.percent() == 110);
    assert_eq!(
        scene.live.listeners(),
        first,
        "a hundred visits and no listener of a page that is gone"
    );
}

#[gtk::test]
fn a_screen_reader_is_told_the_value_with_each_button_of_a_row() {
    let scene = Scene::new();
    scene.open();
    Scene::row(&scene.popover, "Text Layout").emit_clicked();
    wait_until("the page", || scene.pages() == 2);
    let page = scene.view().visible_page().expect("a page");
    let button = Scene::button_in(&page, "Increase Line Height");
    assert!(gtk::test_accessible_has_property(
        &button,
        gtk::AccessibleProperty::Description
    ));
    button.emit_clicked();
    scene.until(|settings| settings.line_height.get() > 1.6);
    assert!(
        find_label_with_text(&page, "1.7").is_some(),
        "the new value is shown, and is what the buttons carry"
    );
}

#[gtk::test]
fn esc_still_answers_when_a_button_of_a_row_goes_off_at_the_limit_with_the_focus_in_it() {
    let scene = Scene::with(ReaderSettings {
        margins: Margins::new(60.0).expect("a margin"),
        ..ReaderSettings::default()
    });
    scene.until(|settings| same(settings.margins.get(), 60.0));
    let page = text_page(&scene);
    let increase = Scene::button_in(&page, "Increase Margins");
    increase.grab_focus();
    increase.emit_clicked();
    scene.until(|settings| same(settings.margins.get(), 72.0));
    wait_until("the button to go off", || !increase.is_sensitive());
    crate::testing::display::press(
        relm4::gtk::gdk::Key::Escape,
        relm4::gtk::gdk::ModifierType::empty(),
    );
    wait_until("the main page", || scene.pages() == 1);
}

#[gtk::test]
fn a_key_that_is_held_at_the_limit_of_a_row_does_not_take_the_value_to_the_other_end() {
    let scene = Scene::with(ReaderSettings {
        margins: Margins::new(48.0).expect("a margin"),
        ..ReaderSettings::default()
    });
    scene.until(|settings| same(settings.margins.get(), 48.0));
    let page = text_page(&scene);
    let increase = Scene::button_in(&page, "Increase Margins");
    increase.grab_focus();
    for _ in 0..8 {
        crate::testing::display::press(
            relm4::gtk::gdk::Key::space,
            relm4::gtk::gdk::ModifierType::empty(),
        );
        crate::testing::display::wait_for_frames(&scene.window, 1);
    }
    scene.until(|settings| same(settings.margins.get(), 72.0));
    crate::testing::display::wait_for_frames(&scene.window, 3);
    assert!(
        same(scene.live.settings().margins.get(), 72.0),
        "it stops at 72 px, with the key still down: {}",
        scene.live.settings().margins.get()
    );
}
