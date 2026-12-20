// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Reading page on the scripted door of the reader: each row writes its
//! own setting and no other, the rows follow what the popover stores, a change
//! that is on its way is not taken back under the finger, and a refusal puts
//! the row back.
//!
//! The settings are the script's, and a change runs on what the script holds,
//! as the core does: `on.change_reader_settings.asked()` lists what each
//! change made of it.

use std::sync::Arc;

use lectern_core::facade::FacadeError;
use lectern_core::reader::engine::{SearchAddress, SearchEngine};
use lectern_core::reader::fonts::{FontEntry, FontSource};

use super::*;
use crate::testing::display::{
    press, settle, start_application, type_char, wait_for_frames, wait_until,
};
use crate::testing::fixture::{Fixture, Notices};
use crate::testing::scripted_reader::ReaderScript;
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_label_containing_text,
};
use crate::testing::ComponentTester;

mod pictures;

fn family(name: &str) -> FontFamily {
    FontFamily::new(name).expect("a family")
}

fn installed(name: &str) -> FontEntry {
    FontEntry {
        family: family(name),
        source: FontSource::Installed,
    }
}

/// The page, in a window, over a scripted core.
struct Rig {
    page: ComponentTester<Reading>,
    window: adw::ApplicationWindow,
    reader: Arc<ReaderScript>,
    notices: Notices,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

fn rig() -> Rig {
    rig_with(ReaderSettings::default(), Vec::new())
}

fn rig_with(settings: ReaderSettings, fonts: Vec<FontEntry>) -> Rig {
    rig_scripted(settings, |reader| {
        // Every time the page asks, not only the first.
        reader
            .on
            .reader_fonts
            .answer_with(move |()| Ok(fonts.clone()));
    })
}

fn rig_scripted(settings: ReaderSettings, script: impl FnOnce(&Arc<ReaderScript>)) -> Rig {
    let app = start_application();
    let fixture = Fixture::new();
    let (core, _library, reader) = fixture.scripted_reader();
    *reader.settings.lock().expect("a lock") = settings;
    script(&reader);
    let (toasts, notices) = Notices::collect();
    let page = ComponentTester::<Reading>::launch_keeping(
        Init {
            services: Services { core, toasts },
        },
        fixture,
    );
    let window = adw::ApplicationWindow::new(&app);
    window.set_default_size(640, 900);
    window.set_content(Some(page.widget()));
    window.present();
    wait_until("the window", || window.is_mapped());
    wait_for_frames(&window, 2);
    let rig = Rig {
        page,
        window,
        reader,
        notices,
    };
    rig.settle();
    rig
}

impl Rig {
    fn settle(&self) {
        self.page.process_events();
        settle();
    }

    /// The page has read what is stored and shows it.
    fn loaded(&self) -> bool {
        self.page.widget().is_sensitive()
    }

    fn model(&self) -> std::cell::Ref<'_, Reading> {
        self.page.model()
    }

    fn stored(&self) -> ReaderSettings {
        self.reader.stored()
    }

    /// Waits for the core to have stored `expected`.
    fn wait_stored(&self, expected: &ReaderSettings) {
        wait_until(&format!("the change to be stored: {expected:?}"), || {
            self.stored() == *expected
        });
        self.settle();
    }

    /// Does what the person does, and checks that the core was asked for one
    /// change, which made of the defaults what `expect` says and nothing more.
    fn changes(
        &self,
        what: &str,
        act: impl FnOnce(&Rig),
        expect: impl FnOnce(&mut ReaderSettings),
    ) {
        let before = self.stored();
        let asked = self.reader.on.change_reader_settings.times();
        act(self);
        let mut expected = before;
        expect(&mut expected);
        self.wait_stored(&expected);
        assert_eq!(
            self.reader.on.change_reader_settings.times(),
            asked + 1,
            "{what}: one change"
        );
        assert_eq!(
            self.reader.on.change_reader_settings.last_asked(),
            Some(expected),
            "{what}"
        );
    }

    fn spin_to(row: &adw::SpinRow, scale: &Scale, number: f64) {
        #[expect(clippy::cast_precision_loss, reason = "a count of a dozen")]
        row.set_value(scale.index_of(number).expect("on the scale") as f64);
    }

    fn texts(&self) -> Vec<String> {
        let model = self.model();
        let rows = &model.rows;
        [
            &rows.size.row,
            &rows.text.line_height.row,
            &rows.text.paragraph_spacing.row,
            &rows.text.word_spacing.row,
            &rows.text.letter_spacing.row,
            &rows.text.column_width.row,
            &rows.text.margins.row,
        ]
        .iter()
        .map(|row| row.text().to_string())
        .collect()
    }
}

#[gtk::test]
fn the_page_shows_the_defaults_with_the_names_and_the_order_of_the_design() {
    let rig = rig();

    assert!(rig.loaded());
    assert_eq!(
        rig.texts(),
        [
            "100%",
            "1.6",
            "1.0",
            "Normal",
            "Normal",
            "65 characters",
            "24 px"
        ]
    );
    let model = rig.model();
    let rows = &model.rows;
    assert_eq!(rows.size.row.title(), "Size");
    assert!(rows
        .backgrounds
        .iter()
        .all(|(background, button)| button.is_active() == (*background == Background::System)));
    assert_eq!(rows.layout.active_name().as_deref(), Some("scrolled"));
    assert!(!rows.text.justify.is_active());
    assert!(rows.text.hyphenate.is_active());
    assert_eq!(
        rows.font
            .row
            .selected_item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string().to_string()),
        Some("Literata".to_owned())
    );
    assert_eq!(
        rows.heading_font
            .row
            .selected_item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string().to_string()),
        Some("Same as Text".to_owned())
    );
    assert_eq!(
        rows.code_font
            .row
            .selected_item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string().to_string()),
        Some("System Monospace".to_owned())
    );
    assert_eq!(rows.custom_fonts.subtitle().as_deref(), Some("None added"));
    assert!(rig.reader.on.change_reader_settings.asked().is_empty());
}

#[gtk::test]
fn the_page_shows_what_is_stored() {
    let stored = ReaderSettings {
        size: TextSize::new(150).expect("a size"),
        line_height: LineHeight::new(2.0).expect("a number"),
        paragraph_spacing: ParagraphSpacing::new(0.0).expect("a number"),
        word_spacing: WordSpacing::new(-10.0).expect("a number"),
        letter_spacing: LetterSpacing::new(5.0).expect("a number"),
        column_width: ColumnWidth::new(90.0).expect("a number"),
        margins: Margins::new(72.0).expect("a number"),
        justify: true,
        hyphenate: false,
        layout: Layout::TwoColumns,
        background: Background::Sepia,
        text_font: TextFont::Inter,
        heading_font: Some(TextFont::Charis),
        code_font: Some(family("Fira Code")),
        search_engine: SearchEngine::Google,
    };
    let rig = rig_with(stored, vec![installed("Fira Code")]);

    assert_eq!(
        rig.texts(),
        [
            "150%",
            "2.0",
            "Indent",
            "\u{2212}10%",
            "+5%",
            "90 characters",
            "72 px"
        ]
    );
    let model = rig.model();
    let rows = &model.rows;
    assert!(rows
        .backgrounds
        .iter()
        .all(|(background, button)| button.is_active() == (*background == Background::Sepia)));
    assert_eq!(rows.layout.active_name().as_deref(), Some("two"));
    assert!(rows.text.justify.is_active());
    assert!(!rows.text.hyphenate.is_active());
    let name = |row: &adw::ComboRow| {
        row.selected_item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string().to_string())
    };
    assert_eq!(name(&rows.font.row).as_deref(), Some("Inter"));
    assert_eq!(name(&rows.heading_font.row).as_deref(), Some("Charis"));
    assert_eq!(name(&rows.code_font.row).as_deref(), Some("Fira Code"));
    assert_eq!(rows.custom_fonts.subtitle().as_deref(), Some("Fira Code"));
    assert_eq!(model.web_search.model().stored, SearchEngine::Google);
}

// --- Each row writes its own setting --------------------------------------

#[gtk::test]
fn each_swatch_writes_the_background_and_nothing_else() {
    let rig = rig();
    for background in [
        Background::Light,
        Background::Sepia,
        Background::Dark,
        Background::Black,
        Background::System,
    ] {
        rig.changes(
            &format!("{background:?}"),
            |rig| {
                let model = rig.model();
                let (_, button) = model
                    .rows
                    .backgrounds
                    .iter()
                    .find(|(each, _)| *each == background)
                    .expect("a swatch");
                button.set_active(true);
            },
            |settings| settings.background = background,
        );
    }
}

#[gtk::test]
fn each_swatch_has_a_name_for_the_eye_and_for_the_screen_reader() {
    let rig = rig();
    let model = rig.model();
    let names: Vec<String> = model
        .rows
        .backgrounds
        .iter()
        .map(|(_, button)| button.tooltip_text().expect("a tooltip").to_string())
        .collect();
    assert_eq!(
        names,
        [
            "System Background",
            "Light Background",
            "Sepia Background",
            "Dark Background",
            "Black Background"
        ]
    );
    for (_, button) in &model.rows.backgrounds {
        assert!(gtk::test_accessible_has_property(
            button,
            gtk::AccessibleProperty::Label
        ));
        assert!(button.is_focusable());
    }
}

#[gtk::test]
fn size_writes_the_size() {
    let rig = rig();
    rig.changes(
        "size",
        |rig| {
            let row = rig.model().rows.size.row.clone();
            Rig::spin_to(&row, &Scale::size(), 135.0);
        },
        |settings| settings.size = TextSize::new(135).expect("a size"),
    );
}

#[gtk::test]
fn each_number_writes_its_own_setting() {
    let rig = rig();
    let model_row = |pick: fn(&Reading) -> adw::SpinRow| pick(&rig.model());
    rig.changes(
        "line height",
        |_| {
            let row = model_row(|m| m.rows.text.line_height.row.clone());
            Rig::spin_to(&row, &Scale::line_height(), 2.2);
        },
        |s| s.line_height = LineHeight::new(2.2).expect("a number"),
    );
    rig.changes(
        "paragraph spacing",
        |_| {
            let row = model_row(|m| m.rows.text.paragraph_spacing.row.clone());
            Rig::spin_to(&row, &Scale::paragraph_spacing(), 0.0);
        },
        |s| s.paragraph_spacing = ParagraphSpacing::new(0.0).expect("a number"),
    );
    rig.changes(
        "word spacing",
        |_| {
            let row = model_row(|m| m.rows.text.word_spacing.row.clone());
            Rig::spin_to(&row, &Scale::word_spacing(), 50.0);
        },
        |s| s.word_spacing = WordSpacing::new(50.0).expect("a number"),
    );
    rig.changes(
        "letter spacing",
        |_| {
            let row = model_row(|m| m.rows.text.letter_spacing.row.clone());
            Rig::spin_to(&row, &Scale::letter_spacing(), -2.0);
        },
        |s| s.letter_spacing = LetterSpacing::new(-2.0).expect("a number"),
    );
    rig.changes(
        "column width",
        |_| {
            let row = model_row(|m| m.rows.text.column_width.row.clone());
            Rig::spin_to(&row, &Scale::column_width(), 45.0);
        },
        |s| s.column_width = ColumnWidth::new(45.0).expect("a number"),
    );
    rig.changes(
        "margins",
        |_| {
            let row = model_row(|m| m.rows.text.margins.row.clone());
            Rig::spin_to(&row, &Scale::margins(), 60.0);
        },
        |s| s.margins = Margins::new(60.0).expect("a number"),
    );
}

#[gtk::test]
fn a_number_that_is_typed_takes_the_nearest_value_and_is_written() {
    let rig = rig();
    rig.changes(
        "typed",
        |rig| {
            let row = rig.model().rows.text.word_spacing.row.clone();
            row.set_text("+22%");
            row.update();
        },
        |s| s.word_spacing = WordSpacing::new(20.0).expect("a number"),
    );
    assert_eq!(rig.texts()[3], "+20%", "the row says what it took");
}

#[gtk::test]
fn the_buttons_of_a_number_say_what_they_do() {
    let rig = rig();
    let model = rig.model();
    let mut names = Vec::new();
    let mut stack = vec![model.rows.text.margins.row.clone().upcast::<gtk::Widget>()];
    while let Some(widget) = stack.pop() {
        if let Some(tip) = widget.tooltip_text() {
            names.push(tip.to_string());
        }
        let mut child = widget.first_child();
        while let Some(each) = child {
            stack.push(each.clone());
            child = each.next_sibling();
        }
    }
    names.sort();
    assert_eq!(names, ["Decrease Margins", "Increase Margins"]);
}

#[gtk::test]
fn the_layout_writes_the_layout() {
    let rig = rig();
    for (name, layout) in [
        ("paged", Layout::Paged),
        ("two", Layout::TwoColumns),
        ("scrolled", Layout::Scrolled),
    ] {
        rig.changes(
            name,
            |rig| rig.model().rows.layout.set_active_name(Some(name)),
            |s| s.layout = layout,
        );
    }
}

#[gtk::test]
fn the_switches_write_justify_and_hyphenate() {
    let rig = rig();
    rig.changes(
        "justify",
        |rig| rig.model().rows.text.justify.set_active(true),
        |s| s.justify = true,
    );
    rig.changes(
        "hyphenate",
        |rig| rig.model().rows.text.hyphenate.set_active(false),
        |s| s.hyphenate = false,
    );
}

#[gtk::test]
fn the_font_combos_write_the_font_the_heading_and_the_code_font() {
    let rig = rig_with(ReaderSettings::default(), vec![installed("Fira Code")]);
    // Font: the third is Newsreader.
    rig.changes(
        "font",
        |rig| rig.model().rows.font.row.set_selected(2),
        |s| s.text_font = TextFont::Newsreader,
    );
    // Heading Font: "Same as Text", then the fonts of Font: the second is Literata.
    rig.changes(
        "heading",
        |rig| rig.model().rows.heading_font.row.set_selected(4),
        |s| s.heading_font = Some(TextFont::Charis),
    );
    rig.changes(
        "heading back",
        |rig| rig.model().rows.heading_font.row.set_selected(0),
        |s| s.heading_font = None,
    );
    // Code Font: System Monospace, then the custom ones.
    rig.changes(
        "code",
        |rig| rig.model().rows.code_font.row.set_selected(1),
        |s| s.code_font = Some(family("Fira Code")),
    );
    rig.changes(
        "code back",
        |rig| rig.model().rows.code_font.row.set_selected(0),
        |s| s.code_font = None,
    );
}

#[gtk::test]
fn the_font_that_the_owner_added_is_offered_in_the_font_and_heading_combos() {
    let rig = rig_with(ReaderSettings::default(), vec![installed("Quire Serif")]);
    rig.changes(
        "custom font",
        |rig| {
            // The embedded ones, System Font, then Quire Serif.
            let at = u32::try_from(TextFont::EMBEDDED.len() + 1).expect("a few");
            rig.model().rows.font.row.set_selected(at);
        },
        |s| s.text_font = TextFont::Custom(family("Quire Serif")),
    );
    assert_eq!(
        rig.model().rows.custom_fonts.subtitle().as_deref(),
        Some("Quire Serif")
    );
}

#[gtk::test]
fn the_search_engine_is_written_by_the_group_of_web_search() {
    let rig = rig();
    rig.changes(
        "engine",
        |rig| rig.model().web_search.emit(web_search::Input::Picked(3)),
        |s| s.search_engine = SearchEngine::Google,
    );
    let address = "https://search.example.org/?q=%s";
    rig.changes(
        "custom",
        |rig| {
            let model = rig.model();
            model.web_search.emit(web_search::Input::Picked(5));
            let row = model.web_search.model().address.clone();
            drop(model);
            rig.settle();
            row.set_text(address);
            rig.settle();
            rig.model().web_search.emit(web_search::Input::Apply);
        },
        |s| {
            s.search_engine =
                SearchEngine::Custom(SearchAddress::new(address).expect("an address"));
        },
    );
}

// --- The note under Hyphenate ----------------------------------------------

#[gtk::test]
fn hyphenate_says_that_it_needs_the_dictionary_of_the_language() {
    let rig = rig();

    let note = rig
        .model()
        .rows
        .text
        .hyphenate
        .subtitle()
        .expect("a note")
        .to_string();
    assert_eq!(
        note,
        "Breaks long words at the end of a line, when the dictionary of the language is installed."
    );
    // It is on screen, under the title of the row.
    assert!(find_label_containing_text(rig.page.widget(), "dictionary of the language").is_some());
}

// --- What the popover does while the window is open --------------------------

#[gtk::test]
fn the_rows_follow_what_the_popover_stores() {
    let rig = rig();
    let mut changed = rig.stored();
    changed.size = TextSize::new(175).expect("a size");
    changed.layout = Layout::Paged;
    changed.background = Background::Black;
    changed.justify = true;
    changed.margins = Margins::new(12.0).expect("a number");
    changed.search_engine = SearchEngine::Bing;
    changed.heading_font = Some(TextFont::Inter);

    rig.reader.store(changed);

    wait_until("the rows", || rig.texts()[0] == "175%");
    rig.settle();
    let model = rig.model();
    let rows = &model.rows;
    assert_eq!(rig.texts()[6], "12 px");
    assert_eq!(rows.layout.active_name().as_deref(), Some("paged"));
    assert!(rows.text.justify.is_active());
    assert!(rows
        .backgrounds
        .iter()
        .all(|(background, button)| button.is_active() == (*background == Background::Black)));
    assert_eq!(model.web_search.model().stored, SearchEngine::Bing);
    let inter = TextFont::EMBEDDED
        .iter()
        .position(|font| *font == TextFont::Inter)
        .expect("Inter is embedded");
    assert_eq!(
        rows.heading_font.row.selected() as usize,
        inter + 1,
        "Same as Text, then the fonts in the order of the catalog"
    );
    assert!(
        rig.reader.on.change_reader_settings.asked().is_empty(),
        "showing what is stored writes nothing"
    );
}

#[gtk::test]
fn a_font_that_the_owner_adds_while_the_window_is_open_comes_into_the_combos() {
    let rig = rig();
    let without = TextFont::EMBEDDED.len() + 1;
    assert_eq!(rig.model().rows.font.values.borrow().len(), without);

    rig.reader
        .on
        .reader_fonts
        .answer_with(|()| Ok(vec![installed("Quire Serif")]));
    rig.reader
        .say(lectern_core::facade::Event::ReaderSettingsChanged);

    let without = TextFont::EMBEDDED.len() + 1;
    wait_until("the font", || {
        rig.model().rows.font.values.borrow().len() == without + 1
    });
    assert_eq!(
        rig.model().rows.custom_fonts.subtitle().as_deref(),
        Some("Quire Serif")
    );
}

#[gtk::test]
fn two_quick_presses_are_two_steps_and_no_row_jumps_back_between_them() {
    let rig = rig();
    let gate = rig.reader.on.change_reader_settings.hold();
    let row = rig.model().rows.size.row.clone();
    let scale = Scale::size();

    // 100% to 110%, then to 120%, before the core answers either.
    Rig::spin_to(&row, &scale, 110.0);
    Rig::spin_to(&row, &scale, 120.0);
    rig.settle();
    wait_until("both asked", || {
        rig.reader.on.change_reader_settings.times() == 2
    });
    assert_eq!(rig.texts()[0], "120%");

    // The popover stores the first step meanwhile: the row stays where the
    // finger put it.
    let mut first = rig.stored();
    first.size = TextSize::new(110).expect("a size");
    rig.reader.store(first.clone());
    rig.settle();
    assert_eq!(rig.texts()[0], "120%", "no jump back");

    let mut last = first.clone();
    last.size = TextSize::new(120).expect("a size");
    assert!(gate.answer(first));
    assert!(gate.answer(last.clone()));
    wait_until("the answers", || rig.model().in_flight == 0);
    rig.settle();
    assert_eq!(rig.texts()[0], "120%");
    assert_eq!(rig.model().stored, last);
}

#[gtk::test]
fn a_refused_change_puts_the_row_back_and_says_so() {
    let rig = rig();
    rig.reader
        .on
        .change_reader_settings
        .fail(FacadeError::Closed);

    rig.model().rows.text.justify.set_active(true);

    rig.notices.wait_for(1);
    wait_until("the row back", || {
        !rig.model().rows.text.justify.is_active()
    });
    assert!(!rig.stored().justify, "nothing was stored");
    assert!(rig.page.widget().is_sensitive());
}

#[gtk::test]
fn a_page_that_cannot_read_the_settings_stays_off_and_says_so() {
    let rig = rig_scripted(ReaderSettings::default(), |reader| {
        reader
            .on
            .reader_settings
            .answer_with(|()| Err(FacadeError::Closed));
    });

    rig.notices.wait_for(1);
    assert!(!rig.loaded(), "no row to change what is not known");
    // The next event reads again, and the page comes alive.
    rig.reader.on.reader_settings.unscript();
    rig.reader
        .say(lectern_core::facade::Event::ReaderSettingsChanged);
    wait_until("the page", || rig.loaded());
}

// --- The subpage -------------------------------------------------------------

#[gtk::test]
fn custom_fonts_opens_its_subpage_in_the_dialog() {
    let app = start_application();
    let fixture = Fixture::new();
    let (core, _library, _reader) = fixture.scripted_reader();
    let (toasts, _notices) = Notices::collect();
    let dialog = adw::PreferencesDialog::new();
    attach(&dialog, &Services { core, toasts });
    let window = adw::ApplicationWindow::new(&app);
    window.present();
    wait_until("the window", || window.is_mapped());
    dialog.present(Some(&window));
    wait_until("the dialog", || dialog.is_mapped());
    let page = crate::testing::widget_inspection::find_descendant_by_css_class(
        &dialog,
        "preferences-reading",
    )
    .expect("the page");
    wait_until("the page", || page.is_sensitive());
    let row =
        crate::testing::widget_inspection::find_all_descendants_by_type::<adw::ActionRow>(&page)
            .into_iter()
            .find(|row| row.title() == "Custom Fonts")
            .expect("the row");

    ActionRowExt::activate(&row);
    settle();

    assert!(dialog.pop_subpage(), "the subpage is open");
    dialog.force_close();
    window.destroy();
}

impl Rig {
    /// Does what a person does in a number: goes to the row, replaces its text
    /// by `typed` and leaves with Tab.
    fn types_and_leaves(&self, row: &adw::SpinRow, typed: &str) {
        row.grab_focus();
        settle();
        press(gtk::gdk::Key::a, gtk::gdk::ModifierType::CONTROL_MASK);
        if typed.is_empty() {
            press(gtk::gdk::Key::BackSpace, gtk::gdk::ModifierType::empty());
        }
        for character in typed.chars() {
            type_char(character);
        }
        press(gtk::gdk::Key::Tab, gtk::gdk::ModifierType::empty());
        self.settle();
    }
}

#[gtk::test]
fn a_number_that_is_erased_or_is_a_word_leaves_the_setting_as_it_is() {
    let rig = rig();
    let before = rig.stored();
    let asked = rig.reader.on.change_reader_settings.times();
    let rows = {
        let model = rig.model();
        [
            (model.rows.size.row.clone(), "100%"),
            (model.rows.text.line_height.row.clone(), "1.6"),
            (model.rows.text.margins.row.clone(), "24 px"),
        ]
    };
    for (row, shown) in rows {
        for typed in ["", "big"] {
            rig.types_and_leaves(&row, typed);
            assert_eq!(row.text(), shown, "{} after {typed:?} and Tab", row.title());
        }
    }
    assert_eq!(rig.stored(), before, "nothing was saved");
    assert_eq!(
        rig.reader.on.change_reader_settings.times(),
        asked,
        "and nothing was asked"
    );
}

#[gtk::test]
fn the_value_that_a_screen_reader_says_is_on_the_spin_button_of_the_row() {
    let rig = rig();
    let row = rig.model().rows.text.word_spacing.row.clone();
    let button = spin_button_of(&row).expect("a spin button in the row");
    Rig::spin_to(&row, &Scale::word_spacing(), 20.0);
    rig.settle();
    assert!(
        gtk::test_accessible_has_property(&button, gtk::AccessibleProperty::ValueText),
        "the spin button says the number"
    );
    assert!(
        !gtk::test_accessible_has_property(
            row.upcast_ref::<gtk::Widget>(),
            gtk::AccessibleProperty::ValueText
        ),
        "and the row, which is no spin button, says none"
    );
}

#[gtk::test]
fn the_names_of_the_custom_fonts_are_text_and_stay_in_one_line() {
    let mut fonts = vec![installed("Bang & Olufsen"), installed("A <Mono>")];
    fonts.extend((0..400).map(|at| installed(&format!("Family Number {at}"))));
    let rig = rig_with(ReaderSettings::default(), fonts);
    rig.settle();
    let row = rig.model().rows.custom_fonts.clone();

    let subtitle =
        crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::Label>(&row)
            .into_iter()
            .find(|label| label.text().contains("Bang"))
            .expect("the subtitle says the names, whatever is in them");
    assert!(
        subtitle.text().starts_with("Bang & Olufsen, A <Mono>, "),
        "the names as they are: {:?}",
        subtitle.text()
    );
    assert!(
        row.height() < 100,
        "four hundred fonts are one line of the row, not {} px",
        row.height()
    );
}

/// The marks of the list that a combo opens: which of them are seen.
fn marks_of(row: &adw::ComboRow) -> Vec<bool> {
    ActionRowExt::activate(row);
    settle();
    wait_until("the list", || {
        !find_all_descendants_by_css_class(row, "selected-mark").is_empty()
    });
    find_all_descendants_by_css_class(row, "selected-mark")
        .into_iter()
        .map(|mark| mark.opacity() > 0.5)
        .collect()
}

#[gtk::test]
fn the_list_of_fonts_marks_the_one_that_is_present() {
    let rig = rig_with(ReaderSettings::default(), vec![installed("Quire Serif")]);
    let combo = rig.model().rows.font.row.clone();
    let marks = marks_of(&combo);
    assert!(
        marks.len() > TextFont::EMBEDDED.len(),
        "the list is on screen: {marks:?}"
    );
    assert_eq!(
        marks.iter().filter(|seen| **seen).count(),
        1,
        "one mark: {marks:?}"
    );
    assert!(
        marks[0],
        "Literata, the present one, is the marked: {marks:?}"
    );
}

#[gtk::test]
fn the_layout_toggles_are_icons_that_say_their_name_to_the_eye_and_to_a_screen_reader() {
    let rig = rig();
    let group = rig.model().rows.layout.clone();
    let mut buttons = Vec::new();
    let mut stack = vec![group.upcast_ref::<gtk::Widget>().clone()];
    while let Some(widget) = stack.pop() {
        if let Some(button) = widget.downcast_ref::<gtk::ToggleButton>() {
            buttons.push(button.clone());
        }
        let mut child = widget.first_child();
        while let Some(each) = child {
            stack.push(each.clone());
            child = each.next_sibling();
        }
    }
    let mut names: Vec<String> = buttons
        .iter()
        .map(|button| button.tooltip_text().expect("a tooltip").to_string())
        .collect();
    names.sort();
    assert_eq!(names, ["Paged", "Scrolled", "Two Columns"]);
    for button in &buttons {
        assert!(gtk::test_accessible_has_property(
            button,
            gtk::AccessibleProperty::Label
        ));
    }
}

/// What is cut on the page: the labels that end in an ellipsis, except the
/// subtitle of Custom Fonts, which is one line by design.
fn cut_labels(rig: &Rig) -> Vec<String> {
    crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::Label>(rig.page.widget())
        .into_iter()
        .filter(|label| label.is_mapped() && label.layout().is_ellipsized())
        .filter(|label| !label.has_css_class("subtitle"))
        .map(|label| label.text().to_string())
        .collect()
}

/// The lines of the title of a row.
fn lines_of(rig: &Rig, title: &str) -> i32 {
    crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::Label>(rig.page.widget())
        .into_iter()
        .find(|label| label.text() == title && label.is_mapped())
        .map_or_else(
            || panic!("a title {title}"),
            |label| label.layout().line_count(),
        )
}

#[gtk::test]
fn a_window_of_360_px_cuts_nothing_and_keeps_the_titles_in_one_line() {
    let rig = rig();
    crate::testing::display::resize(&rig.window, 360, 900);
    wait_for_frames(&rig.window, 2);
    rig.settle();
    assert_eq!(cut_labels(&rig), Vec::<String>::new(), "nothing is cut");
    assert_eq!(lines_of(&rig, "Background"), 1, "Background is one line");
    assert_eq!(lines_of(&rig, "Layout"), 1, "Layout is one line");
}

#[gtk::test]
fn a_text_of_200_percent_cuts_nothing_in_a_window_of_640_px() {
    let rig = rig();
    let settings = gtk::Settings::default().expect("settings");
    let dpi = settings.gtk_xft_dpi();
    let base = if dpi > 0 { dpi } else { 96 * 1024 };
    settings.set_gtk_xft_dpi(base * 2);
    crate::testing::display::resize(&rig.window, 640, 900);
    wait_for_frames(&rig.window, 3);
    rig.settle();
    let cut = cut_labels(&rig);
    settings.set_gtk_xft_dpi(dpi);
    assert_eq!(cut, Vec::<String>::new(), "nothing is cut at 200 %");
}
