// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tests of the lists of fonts. First the lines, which are plain values;
//! then the list as a person meets it (the rows, the mark, a click, Enter, the
//! names that a screen reader hears, the text that wraps); then the actions on
//! a fake core (a choice, an import that fails, a font removed and brought
//! back, a page that is closed); last, the pictures.

use std::cell::RefCell;
use std::rc::Rc;

use lectern_core::reader::fonts::{catalog, FontEntry, FontFile, FontSource, FontStatus};
use lectern_core::reader::settings::{FontFamily, ReaderSettings, TextFont};
use relm4::adw::prelude::*;
use relm4::{adw, gtk};

use super::font_actions::{
    choose_lines, lines, manage_lines, Face, FontList, Line, Load, Machine, Mode, Pick, State,
};
use super::{fonts_page, Role};
use crate::testing::display::{press, start_application, wait_for_frames, wait_until};
use crate::testing::widget_inspection::find_all_descendants_by_type;

fn family(name: &str) -> FontFamily {
    FontFamily::new(name).expect("a family")
}

fn installed_family(name: &str) -> FontEntry {
    FontEntry {
        family: family(name),
        source: FontSource::Installed,
    }
}

/// An imported font: the core keeps the copy under the hash of its bytes and
/// the family is the name of the person's file without its extension.
fn file_family(name: &str, extension: &str, missing: bool) -> FontEntry {
    let hash: u64 = name.bytes().fold(7, |sum, byte| sum * 31 + u64::from(byte));
    FontEntry {
        family: family(name),
        source: FontSource::File {
            file: FontFile::new(&format!("{hash:064x}.{extension}")).expect("a file name"),
            path: std::path::PathBuf::from("/nowhere/font"),
            variable: false,
            status: if missing {
                FontStatus::Missing
            } else {
                FontStatus::Present
            },
        },
    }
}

/// A computer that has the families in `installed`.
fn computer(installed: &[&str]) -> Machine {
    Machine::new("Adwaita Sans", "Adwaita Mono", installed, &[])
}

fn names(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .map(|line| match line {
            Line::Caption(text) => format!("[{text}]"),
            Line::Font(face) => face.name.clone(),
        })
        .collect()
}

fn checked(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .filter_map(|line| match line {
            Line::Font(face) if face.checked => Some(face.name.clone()),
            _ => None,
        })
        .collect()
}

fn face(lines: &[Line], name: &str) -> Face {
    lines
        .iter()
        .find_map(|line| match line {
            Line::Font(face) if face.name == name => Some(face.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no line called {name}"))
}

/// The names of the fonts that ship, as the catalog of the core has them: the
/// list never counts them.
fn shipped() -> Vec<String> {
    catalog()
        .fonts
        .iter()
        .map(|font| font.name.clone())
        .collect()
}

// --- The lines -----------------------------------------------------------------

#[test]
fn the_text_list_is_the_catalog_then_system_font_then_the_custom_ones_under_a_caption() {
    let customs = [
        installed_family("Noto Serif"),
        file_family("Vollkorn", "ttf", false),
    ];
    let list = lines(
        Role::Text,
        &ReaderSettings::default(),
        &customs,
        &computer(&["Noto Serif", "Vollkorn"]),
    );
    let mut expected = shipped();
    assert!(expected.len() >= 6, "the catalog has the fonts that ship");
    expected.extend(["System Font", "[Custom]", "Noto Serif", "Vollkorn"].map(str::to_owned));
    assert_eq!(names(&list), expected);
    assert_eq!(checked(&list), ["Literata"], "Literata is the default");
    assert_eq!(
        face(&list, "System Font").note,
        "Adwaita Sans, from your settings"
    );
    assert_eq!(face(&list, "Noto Serif").note, "From your system");
    assert_eq!(face(&list, "Vollkorn").note, "From a file");
}

#[test]
fn without_custom_fonts_there_is_no_caption() {
    let list = lines(Role::Text, &ReaderSettings::default(), &[], &computer(&[]));
    assert!(!names(&list).contains(&"[Custom]".to_owned()));
    assert_eq!(list.len(), shipped().len() + 1);
}

#[test]
fn only_a_custom_font_can_be_removed_and_each_is_drawn_in_its_own_face() {
    let customs = [
        installed_family("Noto Serif"),
        file_family("Stem", "ttf", false),
        file_family("Gone", "ttf", false),
    ];
    // The file "Stem" gave Pango the family "Zaladea": not the name of the file.
    let machine = Machine::new(
        "Adwaita Sans",
        "Adwaita Mono",
        &["Noto Serif"],
        &[("Stem", "Zaladea")],
    );
    let list = lines(Role::Text, &ReaderSettings::default(), &customs, &machine);
    for line in &list {
        if let Line::Font(face) = line {
            assert_eq!(
                face.remove.is_some(),
                ["Noto Serif", "Stem", "Gone"].contains(&face.name.as_str()),
                "{}",
                face.name
            );
        }
    }
    assert_eq!(
        face(&list, "Noto Serif").family.as_deref(),
        Some("Noto Serif")
    );
    assert_eq!(
        face(&list, "Stem").family.as_deref(),
        Some("Zaladea"),
        "the family that Pango got from the file"
    );
    assert_eq!(
        face(&list, "Gone").family,
        None,
        "a family nobody has is drawn in the interface's"
    );
    for font in &catalog().fonts {
        assert_eq!(
            face(&list, &font.name).family.as_deref(),
            Some(font.family.as_str()),
            "the family that the files carry, not the name shown"
        );
    }
    assert_eq!(
        face(&list, "System Font").family.as_deref(),
        Some("Adwaita Sans"),
        "System Font is drawn in the document font, as large as the others"
    );
}

#[test]
fn the_check_follows_the_setting_of_each_role() {
    let customs = [installed_family("Noto Serif")];
    let settings = ReaderSettings {
        text_font: TextFont::Custom(family("Noto Serif")),
        heading_font: Some(TextFont::Inter),
        code_font: Some(family("Noto Serif")),
        ..ReaderSettings::default()
    };
    let machine = computer(&["Noto Serif"]);
    let of = |role, settings: &ReaderSettings| checked(&lines(role, settings, &customs, &machine));
    assert_eq!(of(Role::Text, &settings), ["Noto Serif"]);
    assert_eq!(of(Role::Heading, &settings), ["Inter"]);
    assert_eq!(of(Role::Code, &settings), ["Noto Serif"]);
    let defaults = ReaderSettings::default();
    assert_eq!(of(Role::Heading, &defaults), ["Same as Text"]);
    assert_eq!(of(Role::Code, &defaults), ["System Monospace"]);
}

#[test]
fn the_heading_list_starts_with_same_as_text_and_the_code_list_has_no_shipped_font() {
    let customs = [installed_family("Fira Code")];
    let machine = computer(&["Fira Code"]);
    let heading = lines(
        Role::Heading,
        &ReaderSettings::default(),
        &customs,
        &machine,
    );
    assert_eq!(names(&heading)[0], "Same as Text");
    assert_eq!(heading.len(), 1 + shipped().len() + 1 + 1 + 1);
    let code = lines(Role::Code, &ReaderSettings::default(), &customs, &machine);
    assert_eq!(names(&code), ["System Monospace", "[Custom]", "Fira Code"]);
    assert_eq!(
        face(&code, "System Monospace").note,
        "Adwaita Mono, from your settings"
    );
    assert_eq!(
        face(&code, "Fira Code").pick,
        Some(Pick::Code(family("Fira Code")))
    );
}

#[test]
fn a_font_that_is_gone_says_so_first_and_keeps_its_place_and_its_check() {
    let customs = [
        file_family("Vollkorn", "ttf", true),
        installed_family("Noto Serif"),
    ];
    let settings = ReaderSettings {
        text_font: TextFont::Custom(family("Vollkorn")),
        ..ReaderSettings::default()
    };
    let list = lines(Role::Text, &settings, &customs, &computer(&["Noto Serif"]));
    let vollkorn = face(&list, "Vollkorn");
    assert!(vollkorn.warning);
    assert_eq!(vollkorn.note, "Missing file");
    assert!(vollkorn.checked, "the setting stays");
    assert!(vollkorn.remove.is_some(), "and it can still be removed");

    let list = lines(Role::Text, &settings, &customs, &computer(&[]));
    let noto = face(&list, "Noto Serif");
    assert!(noto.warning, "a family that Pango no longer has");
    assert_eq!(noto.note, "Not installed on this computer");
}

#[test]
fn preferences_lists_only_what_was_added_and_names_the_file() {
    let customs = [
        file_family("Quire Serif", "woff2", false),
        file_family("Vollkorn", "ttf", true),
        installed_family("Tidewater Sans"),
    ];
    let list = manage_lines(&customs, &computer(&["Tidewater Sans"]));
    assert_eq!(names(&list), ["Quire Serif", "Vollkorn", "Tidewater Sans"]);
    assert_eq!(
        face(&list, "Quire Serif").note,
        "From a file, Quire Serif.woff2"
    );
    assert_eq!(face(&list, "Vollkorn").note, "Missing file, Vollkorn.ttf");
    assert_eq!(
        face(&list, "Tidewater Sans").note,
        "Installed on this computer"
    );
    assert!(list
        .iter()
        .all(|line| matches!(line, Line::Font(face) if face.pick.is_none() && !face.checked)));
    assert!(manage_lines(&[], &computer(&[])).is_empty());
}

#[test]
fn no_font_is_marked_until_the_core_has_said_which_is_in_use() {
    let machine = computer(&[]);
    let waiting = State::default();
    assert_eq!(waiting.load, Load::Waiting);
    for load in [Load::Waiting, Load::Failed] {
        let state = State {
            load,
            ..waiting.clone()
        };
        let shown = choose_lines(Role::Text, &state, &machine);
        assert!(checked(&shown).is_empty(), "{load:?}");
        assert_eq!(shown.len(), shipped().len() + 1, "the fonts are there");
    }
    let ready = State {
        load: Load::Ready,
        ..waiting
    };
    assert_eq!(
        checked(&choose_lines(Role::Text, &ready, &machine)),
        ["Literata"]
    );
}

#[test]
fn only_the_text_font_that_is_gone_is_named_by_the_toast() {
    use super::font_actions::missing_font;
    let customs = [
        file_family("Vollkorn", "ttf", true),
        installed_family("Noto Serif"),
    ];
    let none_installed = |_: &str| false;
    let mut settings = ReaderSettings::default();
    assert_eq!(missing_font(&settings, &customs, &none_installed), None);
    settings.heading_font = Some(TextFont::Custom(family("Vollkorn")));
    assert_eq!(
        missing_font(&settings, &customs, &none_installed),
        None,
        "the headings follow the text font when theirs is gone"
    );
    settings.text_font = TextFont::Custom(family("Vollkorn"));
    assert_eq!(
        missing_font(&settings, &customs, &none_installed),
        Some(family("Vollkorn"))
    );
    settings.text_font = TextFont::Custom(family("Noto Serif"));
    assert_eq!(
        missing_font(&settings, &customs, &none_installed),
        Some(family("Noto Serif")),
        "a family of the computer that Pango no longer has"
    );
    assert_eq!(missing_font(&settings, &customs, &|_| true), None);
}

#[test]
fn each_thing_that_fails_has_its_own_sentence() {
    use super::font_actions::{
        add_failed, import_failed, pick_failed, remove_failed, restore_failed,
    };
    use lectern_core::facade::FacadeError;
    use lectern_core::reader::ReaderError;
    let io = FacadeError::Reader(ReaderError::Io(std::io::ErrorKind::StorageFull));
    assert_eq!(
        import_failed(&io),
        "The file could not be copied. Check the file and the room on the disk."
    );
    assert_eq!(add_failed(&io), "Lectern could not add the font.");
    assert_eq!(
        import_failed(&FacadeError::Reader(ReaderError::FontTooLarge)),
        "That font file is too large to import."
    );
    assert_eq!(
        add_failed(&FacadeError::Reader(ReaderError::FontDuplicate)),
        "That font is already in the list."
    );
    let sentences = [
        import_failed(&FacadeError::Closed),
        add_failed(&FacadeError::Closed),
        pick_failed(),
        remove_failed(),
        restore_failed(),
    ];
    let different: std::collections::HashSet<_> = sentences.iter().collect();
    assert_eq!(different.len(), sentences.len(), "{sentences:?}");
}

// --- The list as a person meets it ----------------------------------------------

/// A window with `child` in it, on screen.
fn show(child: &impl IsA<gtk::Widget>, width: i32, height: i32) -> gtk::Window {
    let application = start_application();
    let window = gtk::Window::builder()
        .application(&application)
        .default_width(width)
        .default_height(height)
        .child(child)
        .build();
    window.present();
    wait_until("the window", || window.is_mapped());
    wait_for_frames(&window, 2);
    window
}

fn rows(list: &FontList) -> Vec<gtk::ListBoxRow> {
    (0..).map_while(|at| list.view().row_at_index(at)).collect()
}

/// The name that a row shows: the label with no style class of its own.
fn title(row: &gtk::ListBoxRow) -> String {
    find_all_descendants_by_type::<gtk::Label>(row)
        .into_iter()
        .find(|label| label.css_classes().is_empty())
        .map_or_else(String::new, |label| label.text().to_string())
}

fn titles(list: &FontList) -> Vec<String> {
    rows(list).iter().map(title).collect()
}

fn row_of(list: &FontList, name: &str) -> gtk::ListBoxRow {
    rows(list)
        .into_iter()
        .find(|row| title(row) == name)
        .unwrap_or_else(|| panic!("no row called {name}"))
}

/// The rows that show the check, which is what the person sees of "in use".
fn marked(list: &FontList) -> Vec<String> {
    rows(list)
        .into_iter()
        .filter(|row| {
            find_all_descendants_by_type::<gtk::Image>(row)
                .iter()
                .any(|image| {
                    image.icon_name().as_deref() == Some("object-select-symbolic")
                        && image.opacity() > 0.5
                })
        })
        .map(|row| title(&row))
        .collect()
}

/// A click on the row, through the controller that the list has for the
/// pointer: the focus goes where the pointer is, as it does for a person.
fn click(list: &FontList, row: &gtk::ListBoxRow) {
    let bounds = row.compute_bounds(list.view()).expect("a row laid out");
    let (x, y) = (
        f64::from(bounds.x() + bounds.width() / 2.0),
        f64::from(bounds.y() + bounds.height() / 2.0),
    );
    let gesture = list
        .view()
        .observe_controllers()
        .into_iter()
        .find_map(|controller| controller.ok()?.downcast::<gtk::GestureClick>().ok())
        .expect("the list's own click");
    gesture.emit_by_name::<()>("pressed", &[&1_i32, &x, &y]);
    gesture.emit_by_name::<()>("released", &[&1_i32, &x, &y]);
}

fn customs_of(count: usize) -> Vec<FontEntry> {
    (0..count)
        .map(|number| installed_family(&format!("Family {number:03}")))
        .collect()
}

fn text_lines(customs: &[FontEntry], settings: &ReaderSettings) -> Vec<Line> {
    let names: Vec<String> = customs
        .iter()
        .map(|custom| custom.family.as_str().to_owned())
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    lines(Role::Text, settings, customs, &computer(&names))
}

#[gtk::test]
fn a_family_of_the_catalog_and_system_font_are_each_drawn_in_their_own_face_at_one_size() {
    let list = FontList::new(Mode::Choose);
    list.set_lines(text_lines(&[], &ReaderSettings::default()));
    let window = show(list.widget(), 332, 700);
    assert_eq!(titles(&list).len(), shipped().len() + 1);
    for (name, expected) in [
        ("Literata", "Literata".to_owned()),
        ("System Font", "Adwaita Sans".to_owned()),
    ] {
        let row = row_of(&list, name);
        let label = find_all_descendants_by_type::<gtk::Label>(&row)
            .into_iter()
            .find(|label| label.text() == name)
            .expect("the name");
        let attributes = label.attributes().expect("attributes on the name");
        let families: Vec<String> = attributes
            .attributes()
            .iter()
            .filter_map(|attribute| {
                attribute
                    .downcast_ref::<gtk::pango::AttrString>()
                    .map(|attribute| attribute.value().to_string())
            })
            .collect();
        assert_eq!(families, [expected], "{name}");
        let scales: Vec<f64> = attributes
            .attributes()
            .iter()
            .filter_map(|attribute| {
                attribute
                    .downcast_ref::<gtk::pango::AttrFloat>()
                    .map(gtk::pango::AttrFloat::value)
            })
            .collect();
        assert_eq!(scales, [1.2], "{name} has the size of the others");
    }
    window.destroy();
}

#[gtk::test]
fn a_name_from_a_file_is_text_and_never_markup() {
    let hostile = "<b>Bold</b> & <span foreground=\"red\">red</span>";
    let list = FontList::new(Mode::Manage);
    list.set_lines(manage_lines(&[installed_family(hostile)], &computer(&[])));
    let window = show(list.widget(), 400, 300);
    let label = find_all_descendants_by_type::<gtk::Label>(list.widget())
        .into_iter()
        .find(|label| label.text() == hostile)
        .expect("the name, as it is in the file");
    assert!(!label.uses_markup());
    let tooltip = find_all_descendants_by_type::<gtk::Button>(list.widget())
        .into_iter()
        .find_map(|button| button.tooltip_text())
        .expect("the tooltip of the button");
    assert_eq!(tooltip, format!("Remove {hostile}"));
    window.destroy();
}

/// A list on screen that calls `chosen` with what is picked.
fn picking(customs: &[FontEntry]) -> (FontList, gtk::Window, Rc<RefCell<Vec<Pick>>>) {
    let list = FontList::new(Mode::Choose);
    let chosen: Rc<RefCell<Vec<Pick>>> = Rc::default();
    list.connect_pick({
        let chosen = Rc::clone(&chosen);
        move |pick| chosen.borrow_mut().push(pick)
    });
    list.set_lines(text_lines(customs, &ReaderSettings::default()));
    let window = show(list.widget(), 332, 800);
    (list, window, chosen)
}

#[gtk::test]
fn one_click_chooses_the_row_and_the_focus_goes_with_it() {
    let (list, window, chosen) = picking(&[installed_family("Noto Serif")]);
    click(&list, &row_of(&list, "Source Serif 4"));
    click(&list, &row_of(&list, "Noto Serif"));
    assert_eq!(
        *chosen.borrow(),
        [
            Pick::Text(TextFont::SourceSerif),
            Pick::Text(TextFont::Custom(family("Noto Serif"))),
        ],
        "one click each"
    );
    assert!(row_of(&list, "Noto Serif").has_focus());
    window.destroy();
}

#[gtk::test]
fn enter_chooses_the_row_that_has_the_focus() {
    let (list, window, chosen) = picking(&[]);
    row_of(&list, "Charis").grab_focus();
    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
    wait_until("the choice", || !chosen.borrow().is_empty());
    assert_eq!(*chosen.borrow(), [Pick::Text(TextFont::Charis)]);
    window.destroy();
}

#[gtk::test]
fn the_arrows_walk_the_rows_and_the_caption_is_not_one_of_them() {
    let (list, window, _) = picking(&[installed_family("Noto Serif")]);
    row_of(&list, "System Font").grab_focus();
    press(gtk::gdk::Key::Down, gtk::gdk::ModifierType::empty());
    wait_until("the arrow", || row_of(&list, "Noto Serif").has_focus());
    assert_eq!(
        rows(&list).len(),
        shipped().len() + 2,
        "the caption \"Custom\" is the head of the first custom row, not a row"
    );
    window.destroy();
}

#[gtk::test]
fn a_choice_changes_the_rows_where_they_stand_and_the_focus_stays() {
    let customs = [installed_family("Noto Serif")];
    let (list, window, _) = picking(&customs);
    let before = rows(&list);
    let newsreader = row_of(&list, "Newsreader");
    newsreader.grab_focus();
    assert_eq!(marked(&list), ["Literata"]);

    let settings = ReaderSettings {
        text_font: TextFont::Newsreader,
        ..ReaderSettings::default()
    };
    list.set_lines(text_lines(&customs, &settings));
    assert_eq!(marked(&list), ["Newsreader"]);
    assert_eq!(before, rows(&list), "the same widgets, drawn again");
    assert!(newsreader.has_focus(), "Enter does not take the focus away");

    list.set_lines(text_lines(&customs, &ReaderSettings::default()));
    assert_eq!(marked(&list), ["Literata"]);
    assert!(newsreader.has_focus());
    window.destroy();
}

#[gtk::test]
fn the_row_that_goes_gives_the_focus_to_its_neighbour() {
    let customs = customs_of(3);
    let (list, window, _) = picking(&customs);
    row_of(&list, "Family 001").grab_focus();
    list.set_lines(text_lines(
        &[customs[0].clone(), customs[2].clone()],
        &ReaderSettings::default(),
    ));
    assert!(
        row_of(&list, "Family 002").has_focus(),
        "the one that came after it"
    );
    list.set_lines(text_lines(&customs[..1], &ReaderSettings::default()));
    assert!(
        row_of(&list, "Family 000").has_focus(),
        "the last one goes to the one before"
    );
    window.destroy();
}

#[gtk::test]
fn a_screen_reader_hears_the_name_what_it_is_and_which_one_is_chosen() {
    let customs = [file_family("Vollkorn", "ttf", true)];
    let settings = ReaderSettings {
        text_font: TextFont::Custom(family("Vollkorn")),
        ..ReaderSettings::default()
    };
    let list = FontList::new(Mode::Choose);
    list.set_lines(text_lines(&customs, &settings));
    let window = show(list.widget(), 332, 800);
    for row in rows(&list) {
        assert!(
            gtk::test_accessible_has_property(&row, gtk::AccessibleProperty::Label),
            "{}",
            title(&row)
        );
        assert!(
            gtk::test_accessible_has_property(&row, gtk::AccessibleProperty::Description),
            "{} has a line under its name",
            title(&row)
        );
        assert_eq!(
            gtk::test_accessible_has_state(&row, gtk::AccessibleState::Selected),
            title(&row) == "Vollkorn",
            "only the chosen one says so: {}",
            title(&row)
        );
    }
    let button = find_all_descendants_by_type::<gtk::Button>(&row_of(&list, "Vollkorn"))
        .into_iter()
        .next()
        .expect("the button of the custom font");
    assert!(gtk::test_accessible_has_property(
        &button,
        gtk::AccessibleProperty::Label
    ));
    window.destroy();
}

#[gtk::test]
fn only_a_row_that_chooses_something_is_activatable() {
    let customs = [installed_family("Noto Serif")];
    let choose = FontList::new(Mode::Choose);
    choose.set_lines(text_lines(&customs, &ReaderSettings::default()));
    let manage = FontList::new(Mode::Manage);
    manage.set_lines(manage_lines(&customs, &computer(&["Noto Serif"])));
    let window = show(choose.widget(), 332, 800);
    assert!(rows(&choose)
        .iter()
        .all(gtk::prelude::ListBoxRowExt::is_activatable));
    // Preferences only manages: a click there chooses nothing.
    assert!(rows(&manage).iter().all(|row| !row.is_activatable()));
    window.destroy();
}

#[gtk::test]
fn the_button_of_a_custom_font_removes_that_family_and_the_others_have_none() {
    let list = FontList::new(Mode::Choose);
    let removed: Rc<RefCell<Vec<FontFamily>>> = Rc::default();
    list.connect_remove({
        let removed = Rc::clone(&removed);
        move |family| removed.borrow_mut().push(family)
    });
    list.set_lines(text_lines(
        &[installed_family("Noto Serif")],
        &ReaderSettings::default(),
    ));
    let window = show(list.widget(), 332, 800);
    let buttons: Vec<gtk::Button> = find_all_descendants_by_type::<gtk::Button>(list.widget())
        .into_iter()
        .filter(|button| button.is_visible() && button.is_mapped())
        .collect();
    assert_eq!(buttons.len(), 1, "one custom font, one button");
    assert_eq!(
        buttons[0].tooltip_text().as_deref(),
        Some("Remove Noto Serif")
    );
    buttons[0].emit_clicked();
    assert_eq!(*removed.borrow(), [family("Noto Serif")]);
    window.destroy();
}

/// The labels of the list that show less than their text: cut, or wider than
/// the room they were given.
fn cut_labels(list: &FontList) -> Vec<String> {
    let mut cut = Vec::new();
    for label in find_all_descendants_by_type::<gtk::Label>(list.widget()) {
        if !label.is_mapped() || label.text().is_empty() {
            continue;
        }
        let layout = label.layout();
        if layout.is_ellipsized() || layout.pixel_size().0 > label.width() {
            cut.push(label.text().to_string());
        }
    }
    cut
}

#[gtk::test]
fn the_notes_are_wrapped_and_never_cut_at_332_px_and_at_200_percent() {
    let customs = [
        file_family("Vollkorn", "ttf", true),
        installed_family("Noto Serif"),
        file_family("Quire Serif", "woff2", false),
    ];
    let settings = ReaderSettings {
        text_font: TextFont::Custom(family("Vollkorn")),
        ..ReaderSettings::default()
    };
    let list = FontList::new(Mode::Choose);
    // Only Noto Serif is installed: the others are not a family of the computer.
    list.set_lines(lines(
        Role::Text,
        &settings,
        &customs,
        &computer(&["Noto Serif"]),
    ));
    let window = show(list.widget(), 332, 900);
    let toolkit = gtk::Settings::default().expect("settings");
    assert_eq!(cut_labels(&list), Vec::<String>::new());
    let dpi = toolkit.gtk_xft_dpi();
    toolkit.set_gtk_xft_dpi(192 * 1024);
    wait_for_frames(&window, 3);
    assert_eq!(
        cut_labels(&list),
        Vec::<String>::new(),
        "at 200 % of the text"
    );
    let notes: Vec<String> = find_all_descendants_by_type::<gtk::Label>(list.widget())
        .into_iter()
        .map(|label| label.text().to_string())
        .collect();
    assert!(
        notes.iter().any(|note| note == "Missing file"),
        "the first words say what is wrong: {notes:?}"
    );
    toolkit.set_gtk_xft_dpi(dpi);
    window.destroy();
}

#[gtk::test]
fn the_chosen_row_is_in_sight_when_the_list_opens() {
    let customs = customs_of(40);
    let settings = ReaderSettings {
        text_font: TextFont::Custom(family("Family 039")),
        ..ReaderSettings::default()
    };
    let list = FontList::new(Mode::Choose);
    list.set_lines(text_lines(&customs, &settings));
    let window = show(list.widget(), 332, 700);
    wait_until("the chosen row in sight", || {
        // The bounds are those of the content, before it is scrolled.
        let adjustment = list.scroller().vadjustment();
        let row = row_of(&list, "Family 039");
        row.compute_bounds(list.scroller()).is_some_and(|bounds| {
            let top = f64::from(bounds.y()) - adjustment.value();
            top >= 0.0 && top + f64::from(bounds.height()) <= adjustment.page_size()
        })
    });
    window.destroy();
}

#[gtk::test]
fn the_sizes_that_nobody_tries_an_empty_list_one_line_and_the_longest_name() {
    let list = FontList::new(Mode::Choose);
    let window = show(list.widget(), 332, 700);
    list.set_lines(Vec::new());
    assert!(list.lines().is_empty());
    assert!(rows(&list).is_empty());
    wait_for_frames(&window, 2);

    // The longest name there is: 100 characters, wrapped inside the page.
    let longest = "W".repeat(FontFamily::MAX_CHARS);
    list.set_lines(text_lines(
        &[installed_family(&longest)],
        &ReaderSettings::default(),
    ));
    wait_for_frames(&window, 2);
    let label = find_all_descendants_by_type::<gtk::Label>(list.widget())
        .into_iter()
        .find(|label| label.text() == longest.as_str())
        .expect("the long name");
    assert!(label.width() <= 332, "{} px wide", label.width());
    assert_eq!(window.width(), 332, "the window did not grow");

    // One line, then none again.
    list.set_lines(vec![Line::Caption("Custom".to_owned())]);
    wait_for_frames(&window, 2);
    list.set_lines(Vec::new());
    wait_for_frames(&window, 2);
    assert!(rows(&list).is_empty());
    window.destroy();
}

#[gtk::test]
fn a_list_that_could_not_be_read_says_so() {
    let list = FontList::new(Mode::Manage);
    let window = show(list.widget(), 400, 300);
    assert!(!list.widget().is_visible(), "an empty list is not drawn");
    list.set_problem(Some("The fonts could not be read."));
    wait_for_frames(&window, 2);
    let says = find_all_descendants_by_type::<gtk::Label>(list.widget())
        .into_iter()
        .any(|label| label.is_mapped() && label.text() == "The fonts could not be read.");
    assert!(says);
    window.destroy();
}

#[gtk::test]
fn the_page_of_each_role_has_its_title_and_the_buttons_that_the_design_gives_it() {
    start_application();
    let text = fonts_page::build(Role::Text);
    assert_eq!(text.page.title(), "Font");
    assert!(text.choose.is_some() && text.import.is_some());
    let heading = fonts_page::build(Role::Heading);
    assert_eq!(heading.page.title(), "Heading Font");
    assert!(heading.choose.is_none() && heading.import.is_none());
    let code = fonts_page::build(Role::Code);
    assert_eq!(code.page.title(), "Code Font");
    assert!(code.choose.is_some() && code.import.is_none());
    // No header and no Back button of its own: the popover puts them.
    assert!(find_all_descendants_by_type::<adw::HeaderBar>(&text.page).is_empty());
}

#[gtk::test]
fn the_file_chooser_takes_a_ttf_an_otf_and_a_woff2_in_any_case() {
    use relm4::gtk::gio;
    start_application();
    let filter = super::font_actions::font_filter();
    let matches = |name: &str| {
        let info = gio::FileInfo::new();
        info.set_display_name(name);
        info.set_name(name);
        filter.match_(&info)
    };
    for name in ["a.ttf", "b.OTF", "c.woff2", "d.TtF"] {
        assert!(matches(name), "{name}");
    }
    for name in ["notes.txt", "font.ttf.txt", "ttf"] {
        assert!(!matches(name), "{name}");
    }
}

/// A font of the SDK with its family renamed ("Zaladea") in a copy with
/// another file name: the family that Pango lists is the one in the file.
fn renamed_caladea(folder: &std::path::Path, file: &str) -> std::path::PathBuf {
    let mut bytes = std::fs::read("/usr/share/fonts/google-crosextra-caladea/Caladea-Regular.ttf")
        .expect("a font of the SDK");
    for (from, to) in [
        ("Caladea", "Zaladea"),
        ("C\0a\0l\0a\0d\0e\0a", "Z\0a\0l\0a\0d\0e\0a"),
    ] {
        let (from, to) = (from.as_bytes(), to.as_bytes());
        let mut at = 0;
        while let Some(found) = bytes[at..]
            .windows(from.len())
            .position(|part| part == from)
        {
            bytes[at + found..at + found + from.len()].copy_from_slice(to);
            at += found + from.len();
        }
    }
    let path = folder.join(file);
    std::fs::write(&path, &bytes).expect("a copy");
    path
}

#[gtk::test]
fn the_file_that_pango_takes_gives_its_family_and_is_given_once() {
    use super::font_actions::{register_file, register_folder, register_present};
    start_application();
    let folder = crate::testing::folder();
    let path = renamed_caladea(folder, "Stem.ttf");
    let mut entry = file_family("Stem", "ttf", false);
    if let FontSource::File { path: place, .. } = &mut entry.source {
        place.clone_from(&path);
    }
    let mut gone = file_family("Gone", "ttf", true);
    if let FontSource::File { path, .. } = &mut gone.source {
        *path = folder.join("Gone.ttf");
    }
    let list = [entry, gone];
    assert_eq!(
        register_present(&list),
        1,
        "the one that is gone is not given"
    );
    assert_eq!(
        register_present(&list),
        0,
        "and one that was given is not given twice"
    );
    assert!(super::font_actions::family_installed("Zaladea"));
    let shown = manage_lines(&list, &Machine::detect());
    assert_eq!(
        face(&shown, "Stem").family.as_deref(),
        Some("Zaladea"),
        "the name of the font is drawn in the font, not in the name of its file"
    );
    // A file that is not there, and a folder that is not there, add nothing.
    assert!(!register_file(&folder.join("nothing.ttf")).accepted);
    assert_eq!(register_folder(&folder.join("no such folder")), 0);
}

// --- The actions, on a fake core ----------------------------------------------------

mod actions {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use lectern_core::facade::{Event, FacadeError, ReaderDoor};
    use lectern_core::reader::fonts::RemovedFont;
    use lectern_core::reader::ReaderError;

    use super::*;
    use crate::contract::{AppCore, Button, Notice, Toasts};
    use crate::preferences::custom_fonts;
    use crate::reading::font_actions::{Dialogs, Fonts};
    use crate::testing::display::settle;
    use crate::testing::fixture::{Fixture, Notices};
    use crate::testing::scripted_reader::ReaderScript;

    /// A family that no machine has, for a font that is gone.
    const GONE: &str = "Zzyzx Not Installed Anywhere";

    /// What the dialogs answer, which the test says before it presses.
    #[derive(Default)]
    struct Chosen {
        family: Option<FontFamily>,
        file: Option<PathBuf>,
    }

    struct Rig {
        fixture: Fixture,
        core: AppCore,
        toasts: Toasts,
        notices: Notices,
        reader: Arc<ReaderScript>,
        /// What the core keeps: the list of the fonts.
        world: Arc<Mutex<Vec<FontEntry>>>,
        chosen: Rc<RefCell<Chosen>>,
        dialogs: Dialogs,
        /// The windows that hold the pages on screen.
        windows: RefCell<Vec<gtk::Window>>,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            for window in self.windows.borrow().iter() {
                window.destroy();
            }
        }
    }

    fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        mutex
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The core as the contract promises it, in the few lines that the fonts
    /// need: every change of the list says the event, removing a font in use
    /// puts the default back in the same step, and `RemovedFont` remembers it.
    #[expect(
        clippy::too_many_lines,
        reason = "the core of the contract in a few lines: one rule for each command"
    )]
    fn rig(customs: Vec<FontEntry>) -> Rig {
        start_application();
        let fixture = Fixture::new();
        let (core, _library, reader) = fixture.scripted_reader();
        let (toasts, notices) = Notices::collect();
        let world = Arc::new(Mutex::new(customs));
        let on = &reader.on;
        on.reader_fonts.answer_with({
            let world = Arc::clone(&world);
            move |()| Ok(lock(&world).clone())
        });
        on.add_installed_font.answer_with({
            let (world, reader) = (Arc::clone(&world), Arc::clone(&reader));
            move |family| {
                let mut list = lock(&world);
                if list.iter().any(|entry| &entry.family == family) {
                    return Err(FacadeError::Reader(ReaderError::FontDuplicate));
                }
                let entry = installed_family(family.as_str());
                list.push(entry.clone());
                reader.say(Event::ReaderSettingsChanged);
                Ok(entry)
            }
        });
        on.import_font.answer_with({
            let (world, reader) = (Arc::clone(&world), Arc::clone(&reader));
            move |path: &PathBuf| {
                let name = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("");
                let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if name.starts_with("huge") {
                    return Err(FacadeError::Reader(ReaderError::FontTooLarge));
                }
                if name.starts_with("full") {
                    return Err(FacadeError::Reader(ReaderError::Io(
                        std::io::ErrorKind::StorageFull,
                    )));
                }
                if !matches!(extension, "ttf" | "otf" | "woff2") {
                    return Err(FacadeError::Reader(ReaderError::Font));
                }
                let entry = file_family(name, extension, false);
                lock(&world).push(entry.clone());
                reader.say(Event::ReaderSettingsChanged);
                Ok(entry)
            }
        });
        on.remove_font.answer_with({
            let (world, reader) = (Arc::clone(&world), Arc::clone(&reader));
            move |family| {
                let mut list = lock(&world);
                let Some(position) = list.iter().position(|entry| &entry.family == family) else {
                    return Err(FacadeError::Closed);
                };
                let entry = list.remove(position);
                let mut settings = lock(&reader.settings);
                let custom = TextFont::Custom(family.clone());
                let removed = RemovedFont {
                    entry,
                    position,
                    text_font: settings.text_font == custom,
                    heading_font: settings.heading_font.as_ref() == Some(&custom),
                    code_font: settings.code_font.as_ref() == Some(family),
                };
                if removed.text_font {
                    settings.text_font = TextFont::default();
                }
                if removed.heading_font {
                    settings.heading_font = None;
                }
                if removed.code_font {
                    settings.code_font = None;
                }
                drop(settings);
                reader.say(Event::ReaderSettingsChanged);
                Ok(removed)
            }
        });
        on.restore_font.answer_with({
            let (world, reader) = (Arc::clone(&world), Arc::clone(&reader));
            move |removed: &RemovedFont| {
                let family = removed.entry.family.clone();
                let custom = TextFont::Custom(family.clone());
                let mut list = lock(&world);
                let at = removed.position.min(list.len());
                list.insert(at, removed.entry.clone());
                let mut settings = lock(&reader.settings);
                if removed.text_font {
                    settings.text_font = custom.clone();
                }
                if removed.heading_font {
                    settings.heading_font = Some(custom);
                }
                if removed.code_font {
                    settings.code_font = Some(family);
                }
                drop(settings);
                reader.say(Event::ReaderSettingsChanged);
                Ok(())
            }
        });
        let chosen: Rc<RefCell<Chosen>> = Rc::default();
        let dialogs = Dialogs {
            choose: {
                let chosen = Rc::clone(&chosen);
                Rc::new(move |_, done| {
                    if let Some(family) = chosen.borrow_mut().family.take() {
                        done(family);
                    }
                })
            },
            import: {
                let chosen = Rc::clone(&chosen);
                Rc::new(move |_, done| {
                    if let Some(file) = chosen.borrow_mut().file.take() {
                        done(file);
                    }
                })
            },
        };
        Rig {
            fixture,
            core,
            toasts,
            notices,
            reader,
            world,
            chosen,
            dialogs,
            windows: RefCell::default(),
        }
    }

    impl Rig {
        fn fonts(&self) -> Rc<Fonts> {
            Fonts::new(self.core.clone(), self.toasts.clone())
        }

        /// A page on screen with its own actions, and the first load done: a
        /// font is marked in every list once the core has said which is in use.
        fn page(&self, role: Role) -> fonts_page::Parts {
            let parts = self.page_unloaded(role);
            wait_until("the first load", || !marked(&parts.list).is_empty());
            parts
        }

        fn page_unloaded(&self, role: Role) -> fonts_page::Parts {
            let parts = fonts_page::assemble(role, self.fonts(), &self.dialogs);
            self.host(&parts.page);
            parts
        }

        fn host(&self, page: &impl IsA<gtk::Widget>) {
            self.windows.borrow_mut().push(show(page, 332, 800));
        }

        fn settings(&self) -> ReaderSettings {
            self.reader.stored()
        }

        /// What was said, as the window would show it.
        fn said(&self) -> Vec<Notice> {
            self.notices.all()
        }

        fn sentences(&self) -> Vec<String> {
            self.said().into_iter().map(|notice| notice.text).collect()
        }

        /// What the window does when an article opens: new actions, one call.
        fn warn(&self) {
            let fonts = self.fonts();
            relm4::spawn_local(async move { fonts.warn_if_missing().await });
        }

        /// Does what the button of the last notice does, as the window does.
        fn undo(&self) {
            let notice = self.said().pop().expect("a notice");
            let Some(Button::RestoreFont(removed)) = notice.button else {
                panic!("the notice has no Undo: {notice:?}");
            };
            self.fixture
                .run(self.core.restore_font(removed))
                .expect("restored");
        }
    }

    #[gtk::test]
    fn the_page_shows_what_the_core_keeps_and_the_fonts_it_lists() {
        let rig = rig(vec![
            installed_family(GONE),
            file_family("Vollkorn", "ttf", false),
        ]);
        *lock(&rig.reader.settings) = ReaderSettings {
            text_font: TextFont::Custom(family("Vollkorn")),
            ..ReaderSettings::default()
        };
        let parts = rig.page(Role::Text);
        assert_eq!(marked(&parts.list), ["Vollkorn"]);
        assert_eq!(titles(&parts.list).len(), shipped().len() + 1 + 2);
        let lines = parts.list.lines();
        assert_eq!(face(&lines, GONE).note, "Not installed on this computer");
        assert_eq!(face(&lines, "Vollkorn").note, "From a file");
    }

    #[gtk::test]
    fn nothing_is_marked_before_the_answer() {
        let rig = rig(Vec::new());
        let gate = rig.reader.on.reader_settings.hold();
        let parts = rig.page_unloaded(Role::Text);
        wait_until("the read", || gate.arrived() >= 1);
        wait_until("the rows", || !rows(&parts.list).is_empty());
        assert_eq!(
            marked(&parts.list),
            Vec::<String>::new(),
            "it does not know yet"
        );
        assert!(gate.answer(ReaderSettings {
            text_font: TextFont::Charis,
            ..ReaderSettings::default()
        }));
        wait_until("the mark", || marked(&parts.list) == ["Charis"]);
    }

    #[gtk::test]
    fn a_read_that_fails_says_so_and_marks_nothing() {
        let rig = rig(Vec::new());
        rig.reader.on.reader_settings.fail(FacadeError::Closed);
        let parts = rig.page_unloaded(Role::Text);
        wait_until("the sentence", || {
            find_all_descendants_by_type::<gtk::Label>(parts.list.widget())
                .iter()
                .any(|label| label.is_mapped() && label.text() == "The fonts could not be read.")
        });
        assert_eq!(marked(&parts.list), Vec::<String>::new());
    }

    #[gtk::test]
    fn a_click_is_one_change_to_the_core_and_the_mark_moves_with_its_answer() {
        let rig = rig(Vec::new());
        let parts = rig.page(Role::Text);
        let gate = rig.reader.on.change_reader_settings.hold();
        click(&parts.list, &row_of(&parts.list, "Newsreader"));
        wait_until("the ask", || gate.arrived() == 1);
        assert_eq!(
            marked(&parts.list),
            ["Literata"],
            "the list shows what the core says, and the core has not answered"
        );
        assert!(gate.answer(ReaderSettings {
            text_font: TextFont::Newsreader,
            ..ReaderSettings::default()
        }));
        wait_until("the mark", || marked(&parts.list) == ["Newsreader"]);
        assert_eq!(rig.reader.on.change_reader_settings.asked().len(), 1);
    }

    #[gtk::test]
    fn enter_on_a_row_chooses_it_and_the_focus_stays_where_it_was() {
        let rig = rig(Vec::new());
        let parts = rig.page(Role::Text);
        let row = row_of(&parts.list, "Newsreader");
        row.grab_focus();
        press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
        wait_until("the mark", || marked(&parts.list) == ["Newsreader"]);
        assert!(row.has_focus());
        assert_eq!(rig.settings().text_font, TextFont::Newsreader);
    }

    #[gtk::test]
    fn a_choice_that_is_refused_says_so_and_keeps_the_mark_where_it_was() {
        let rig = rig(Vec::new());
        let parts = rig.page(Role::Text);
        rig.reader
            .on
            .change_reader_settings
            .fail(FacadeError::Closed);
        click(&parts.list, &row_of(&parts.list, "Charis"));
        rig.notices.wait_for(1);
        assert_eq!(rig.sentences(), ["Lectern could not change the font."]);
        assert_eq!(marked(&parts.list), ["Literata"]);
    }

    #[gtk::test]
    fn each_page_sets_its_own_font_and_no_other() {
        let rig = rig(vec![installed_family("Fira Code")]);
        let text = rig.page(Role::Text);
        let heading = rig.page(Role::Heading);
        let code = rig.page(Role::Code);
        click(&heading.list, &row_of(&heading.list, "Inter"));
        wait_until("the heading", || {
            rig.settings().heading_font == Some(TextFont::Inter)
        });
        assert_eq!(rig.settings().text_font, TextFont::Literata);
        click(&code.list, &row_of(&code.list, "Fira Code"));
        wait_until("the code", || {
            rig.settings().code_font == Some(family("Fira Code"))
        });
        click(&text.list, &row_of(&text.list, "System Font"));
        wait_until("the text", || rig.settings().text_font == TextFont::System);
        wait_until("the marks", || {
            marked(&text.list) == ["System Font"]
                && marked(&heading.list) == ["Inter"]
                && marked(&code.list) == ["Fira Code"]
        });
    }

    #[gtk::test]
    fn system_monospace_puts_the_code_font_back_and_same_as_text_the_heading_font() {
        let rig = rig(vec![installed_family("Fira Code")]);
        *lock(&rig.reader.settings) = ReaderSettings {
            code_font: Some(family("Fira Code")),
            heading_font: Some(TextFont::Inter),
            ..ReaderSettings::default()
        };
        let code = rig.page(Role::Code);
        let heading = rig.page(Role::Heading);
        wait_until("the marks", || {
            marked(&code.list) == ["Fira Code"] && marked(&heading.list) == ["Inter"]
        });
        click(&code.list, &row_of(&code.list, "System Monospace"));
        wait_until("the code font", || rig.settings().code_font.is_none());
        click(&heading.list, &row_of(&heading.list, "Same as Text"));
        wait_until("the heading font", || rig.settings().heading_font.is_none());
        wait_until("the marks", || {
            marked(&code.list) == ["System Monospace"] && marked(&heading.list) == ["Same as Text"]
        });
    }

    #[gtk::test]
    fn a_family_of_the_computer_is_added_and_chosen_and_the_same_one_twice_says_so() {
        let rig = rig(Vec::new());
        let parts = rig.page(Role::Text);
        rig.chosen.borrow_mut().family = Some(family("Noto Serif"));
        parts.choose.as_ref().expect("a button").emit_clicked();
        wait_until("the font", || {
            rig.settings().text_font == TextFont::Custom(family("Noto Serif"))
        });
        wait_until("the mark", || marked(&parts.list) == ["Noto Serif"]);

        rig.chosen.borrow_mut().family = Some(family("Noto Serif"));
        parts.choose.as_ref().expect("a button").emit_clicked();
        rig.notices.wait_for(1);
        assert_eq!(rig.sentences(), ["That font is already in the list."]);
        assert_eq!(lock(&rig.world).len(), 1);
    }

    #[gtk::test]
    fn the_code_page_adds_a_family_for_the_code_and_has_no_import() {
        let rig = rig(Vec::new());
        let parts = rig.page(Role::Code);
        assert!(parts.import.is_none());
        rig.chosen.borrow_mut().family = Some(family("Fira Code"));
        parts.choose.as_ref().expect("a button").emit_clicked();
        wait_until("the code font", || {
            rig.settings().code_font == Some(family("Fira Code"))
        });
        assert_eq!(rig.settings().text_font, TextFont::Literata);
    }

    #[gtk::test]
    fn a_file_that_imports_is_chosen_and_each_one_that_does_not_says_why() {
        let rig = rig(Vec::new());
        let parts = rig.page(Role::Text);
        rig.chosen.borrow_mut().file = Some(crate::testing::folder().join("quire-serif.woff2"));
        parts.import.as_ref().expect("a button").emit_clicked();
        wait_until("the font", || {
            rig.settings().text_font == TextFont::Custom(family("quire-serif"))
        });
        wait_until("the mark", || marked(&parts.list) == ["quire-serif"]);

        for (file, sentence) in [
            (
                "notes.txt",
                "That file is not a font Lectern can use. Choose a TTF, OTF or WOFF2 file.",
            ),
            ("huge.ttf", "That font file is too large to import."),
            (
                "full.ttf",
                "The file could not be copied. Check the file and the room on the disk.",
            ),
        ] {
            let before = rig.said().len();
            rig.chosen.borrow_mut().file = Some(crate::testing::folder().join(file));
            parts.import.as_ref().expect("a button").emit_clicked();
            rig.notices.wait_for(before + 1);
            assert_eq!(rig.sentences().last().map(String::as_str), Some(sentence));
        }
        assert_eq!(lock(&rig.world).len(), 1, "the refused files are not in it");
        assert_eq!(
            rig.settings().text_font,
            TextFont::Custom(family("quire-serif")),
            "and the font in use did not change"
        );
        settle();
    }

    #[gtk::test]
    fn a_slow_import_does_not_undo_a_choice_made_while_it_was_coming() {
        let rig = rig(Vec::new());
        let parts = rig.page(Role::Text);
        let gate = rig.reader.on.import_font.hold();
        rig.chosen.borrow_mut().file = Some(crate::testing::folder().join("slow.ttf"));
        parts.import.as_ref().expect("a button").emit_clicked();
        wait_until("the import", || gate.arrived() == 1);
        click(&parts.list, &row_of(&parts.list, "Charis"));
        wait_until("the choice", || marked(&parts.list) == ["Charis"]);
        assert!(gate.answer(file_family("slow", "ttf", false)));
        settle();
        assert_eq!(
            rig.settings().text_font,
            TextFont::Charis,
            "the person's later choice wins"
        );
    }

    /// Presses the button of `name` in `list`.
    fn press_remove(list: &FontList, name: &str) {
        let label = format!("Remove {name}");
        let find = || {
            find_all_descendants_by_type::<gtk::Button>(list.widget())
                .into_iter()
                .find(|button| {
                    button.tooltip_text().as_deref() == Some(label.as_str()) && button.is_mapped()
                })
        };
        wait_until("the button", || find().is_some());
        find().expect("the button").emit_clicked();
    }

    #[gtk::test]
    fn removing_the_font_in_use_goes_back_to_the_default_and_undo_brings_back_both_three_times() {
        let rig = rig(vec![
            installed_family("Noto Serif"),
            installed_family("Fira Code"),
        ]);
        *lock(&rig.reader.settings) = ReaderSettings {
            text_font: TextFont::Custom(family("Noto Serif")),
            heading_font: Some(TextFont::Custom(family("Noto Serif"))),
            code_font: Some(family("Fira Code")),
            ..ReaderSettings::default()
        };
        let parts = rig.page(Role::Text);
        assert_eq!(marked(&parts.list), ["Noto Serif"]);
        let before = rig.settings();
        for round in 1..=3 {
            press_remove(&parts.list, "Noto Serif");
            rig.notices.wait_for(round);
            let notice = rig.said().pop().expect("a notice");
            assert_eq!(notice.text, "“Noto Serif” removed", "it names the font");
            wait_until("the default", || marked(&parts.list) == ["Literata"]);
            assert_eq!(rig.settings().text_font, TextFont::Literata);
            assert_eq!(rig.settings().heading_font, None);
            assert_eq!(rig.settings().code_font, Some(family("Fira Code")));
            assert!(!titles(&parts.list).contains(&"Noto Serif".to_owned()));
            rig.undo();
            wait_until("the font again", || marked(&parts.list) == ["Noto Serif"]);
            assert_eq!(rig.settings(), before, "round {round}: both come back");
        }
        assert_eq!(rig.reader.on.remove_font.times(), 3);
        assert_eq!(rig.reader.on.restore_font.times(), 3);
    }

    #[gtk::test]
    fn the_notice_of_each_removal_names_its_own_font_so_that_undo_is_never_another() {
        let rig = rig(vec![
            installed_family("Noto Serif"),
            installed_family("Fira Code"),
        ]);
        let parts = rig.page(Role::Text);
        press_remove(&parts.list, "Noto Serif");
        rig.notices.wait_for(1);
        press_remove(&parts.list, "Fira Code");
        rig.notices.wait_for(2);
        let said = rig.said();
        let named = |notice: &Notice| match &notice.button {
            Some(Button::RestoreFont(removed)) => removed.entry.family.as_str().to_owned(),
            other => panic!("no Undo: {other:?}"),
        };
        assert_eq!(
            (said[0].text.as_str(), named(&said[0]).as_str()),
            ("“Noto Serif” removed", "Noto Serif")
        );
        assert_eq!(
            (said[1].text.as_str(), named(&said[1]).as_str()),
            ("“Fira Code” removed", "Fira Code")
        );
    }

    #[gtk::test]
    fn a_removal_that_fails_says_so_in_its_own_words() {
        let rig = rig(vec![installed_family("Noto Serif")]);
        let parts = rig.page(Role::Text);
        rig.reader.on.remove_font.fail(FacadeError::Closed);
        press_remove(&parts.list, "Noto Serif");
        rig.notices.wait_for(1);
        assert_eq!(rig.sentences(), ["Lectern could not remove the font."]);
    }

    #[gtk::test]
    fn a_font_that_is_gone_is_said_once_with_a_way_to_choose_and_the_setting_stays() {
        let rig = rig(vec![file_family("Vollkorn", "ttf", true)]);
        *lock(&rig.reader.settings) = ReaderSettings {
            text_font: TextFont::Custom(family("Vollkorn")),
            ..ReaderSettings::default()
        };
        rig.warn();
        rig.notices.wait_for(1);
        let notice = rig.said().pop().expect("a notice");
        assert_eq!(notice.text, "“Vollkorn” is missing; showing Literata");
        assert_eq!(notice.button, Some(Button::ChooseFont));
        assert_eq!(
            rig.settings().text_font,
            TextFont::Custom(family("Vollkorn")),
            "the setting is not erased"
        );
    }

    #[gtk::test]
    fn the_missing_font_is_said_once_in_the_session_and_again_only_after_it_came_back() {
        let rig = rig(vec![file_family("Vollkorn", "ttf", true)]);
        *lock(&rig.reader.settings) = ReaderSettings {
            text_font: TextFont::Custom(family("Vollkorn")),
            ..ReaderSettings::default()
        };
        // Five articles opened, each with its own actions, as the window does.
        for _ in 0..5 {
            rig.warn();
            settle();
        }
        assert_eq!(rig.sentences().len(), 1, "it must not nag at each article");

        // The file comes back: nothing to say, and the memory is cleared.
        let back = |missing| *lock(&rig.world) = vec![file_family("Vollkorn", "ttf", missing)];
        back(false);
        rig.warn();
        settle();
        assert_eq!(rig.sentences().len(), 1);
        // It goes again: it may be said again, once.
        back(true);
        rig.warn();
        rig.warn();
        rig.notices.wait_for(2);
        settle();
        assert_eq!(rig.sentences().len(), 2);
    }

    #[gtk::test]
    fn each_missing_font_is_said_for_itself() {
        let rig = rig(vec![
            file_family("Vollkorn", "ttf", true),
            file_family("Quire Serif", "ttf", true),
        ]);
        for name in ["Vollkorn", "Quire Serif"] {
            *lock(&rig.reader.settings) = ReaderSettings {
                text_font: TextFont::Custom(family(name)),
                ..ReaderSettings::default()
            };
            rig.warn();
            rig.warn();
            settle();
        }
        assert_eq!(
            rig.sentences(),
            [
                "“Vollkorn” is missing; showing Literata",
                "“Quire Serif” is missing; showing Literata"
            ]
        );
    }

    #[gtk::test]
    fn the_subpage_of_preferences_adds_and_removes_but_does_not_choose() {
        let rig = rig(vec![file_family("Quire Serif", "woff2", false)]);
        let parts = custom_fonts::assemble(custom_fonts::build(), rig.fonts(), &rig.dialogs);
        rig.host(&parts.page);
        wait_until("the list", || titles(&parts.list).len() == 1);
        rig.chosen.borrow_mut().family = Some(family("Tidewater Sans"));
        parts.choose.emit_by_name::<()>("activated", &[]);
        wait_until("the second", || titles(&parts.list).len() == 2);
        assert_eq!(
            rig.settings(),
            ReaderSettings::default(),
            "it joins the list in Reading and is not chosen"
        );
        press_remove(&parts.list, "Quire Serif");
        rig.notices.wait_for(1);
        assert_eq!(rig.sentences(), ["“Quire Serif” removed"]);
        wait_until("one left", || titles(&parts.list).len() == 1);
        press_remove(&parts.list, "Tidewater Sans");
        wait_until("none left", || titles(&parts.list).is_empty());
        assert!(
            !parts.list.widget().is_visible(),
            "the empty list is not drawn"
        );
    }

    #[gtk::test]
    fn twenty_pages_opened_and_closed_leave_nothing_alive_and_one_read_for_each_event() {
        let rig = rig(vec![installed_family("Noto Serif")]);
        let keep = rig.page(Role::Text);
        let mut actions = Vec::new();
        let mut lists = Vec::new();
        for round in 0..20 {
            let fonts = rig.fonts();
            let role = [Role::Text, Role::Heading, Role::Code][round % 3];
            actions.push(Rc::downgrade(&fonts));
            let parts = fonts_page::assemble(role, fonts, &rig.dialogs);
            lists.push(Rc::downgrade(&parts.list));
            drop(parts);
        }
        settle();
        assert!(
            actions.iter().all(|fonts| fonts.upgrade().is_none()),
            "a page that is closed lets its actions go"
        );
        assert!(lists.iter().all(|list| list.upgrade().is_none()));
        let before = rig.reader.on.reader_settings.times();
        rig.reader.say(Event::ReaderSettingsChanged);
        wait_until("the read", || {
            rig.reader.on.reader_settings.times() > before
        });
        settle();
        assert_eq!(
            rig.reader.on.reader_settings.times() - before,
            1,
            "one page is open: one read"
        );
        drop(keep);
    }
}

// --- Pictures ------------------------------------------------------------------

/// The pictures of the lists, in `_build/pictures/` (ignored by git), each
/// wide, medium and narrow, light and dark, and with the text at 200 %, with
/// the fonts of the package known to Pango (`_build/fonts`, which
/// `build-aux/fetch-fonts.sh` fills) so that each name is drawn in its face.
mod pictures {
    use super::*;
    use crate::reading::font_actions::register_folder;
    use crate::testing::display::Look;
    use crate::testing::picture::{self, SHOTS};

    fn register_the_package() -> usize {
        register_folder(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_build/fonts"),
        )
    }

    fn photograph(window: &gtk::Window, stem: &str) {
        for shot in SHOTS {
            for look in [Look::Light, Look::Dark] {
                let picture = picture::photograph(window, shot, look, stem);
                assert!(picture.colors > 10, "{stem}: the picture is blank");
            }
        }
    }

    /// What a popover looks like to the page it holds: the header that the
    /// popover puts around it, 332 wide.
    fn card(parts: &fonts_page::Parts) -> gtk::Window {
        let back = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .css_classes(["flat"])
            .build();
        let header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .title_widget(&adw::WindowTitle::new(&parts.page.title(), ""))
            .build();
        header.pack_start(&back);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&parts.page));
        let card = adw::Bin::builder()
            .child(&toolbar)
            .css_classes(["card"])
            .width_request(332)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Start)
            .margin_top(24)
            .build();
        let application = start_application();
        let window = gtk::Window::builder()
            .application(&application)
            .default_width(400)
            .default_height(900)
            .child(&card)
            .build();
        window.present();
        wait_until("the window", || window.is_mapped());
        window
    }

    fn sample() -> (Vec<FontEntry>, ReaderSettings) {
        let settings = ReaderSettings {
            text_font: TextFont::Custom(family("Noto Serif")),
            ..ReaderSettings::default()
        };
        (
            vec![
                installed_family("Noto Serif"),
                file_family("Quire Serif", "woff2", false),
                file_family("Vollkorn", "ttf", true),
            ],
            settings,
        )
    }

    fn state(customs: Vec<FontEntry>, settings: ReaderSettings) -> State {
        State {
            load: Load::Ready,
            settings,
            customs,
        }
    }

    #[gtk::test]
    fn the_pages_of_the_popover_in_pictures() {
        start_application();
        register_the_package();
        let (customs, settings) = sample();
        for (role, stem) in [
            (Role::Text, "reader-settings-font"),
            (Role::Heading, "reader-settings-heading-font"),
            (Role::Code, "reader-settings-code-font"),
        ] {
            let parts = fonts_page::build(role);
            parts.list.set_lines(choose_lines(
                role,
                &state(customs.clone(), settings.clone()),
                &Machine::detect(),
            ));
            let window = card(&parts);
            wait_for_frames(&window, 2);
            photograph(&window, stem);
            window.destroy();
        }
        // The page with no custom font, as a first run has it.
        let parts = fonts_page::build(Role::Text);
        parts.list.set_lines(choose_lines(
            Role::Text,
            &state(Vec::new(), ReaderSettings::default()),
            &Machine::detect(),
        ));
        let window = card(&parts);
        photograph(&window, "reader-settings-font-first-run");
        // The same page with the text at 200 %.
        let toolkit = gtk::Settings::default().expect("settings");
        let dpi = toolkit.gtk_xft_dpi();
        toolkit.set_gtk_xft_dpi(192 * 1024);
        photograph(&window, "reader-settings-font-200");
        toolkit.set_gtk_xft_dpi(dpi);
        window.destroy();
    }

    /// The page of Custom Fonts in Preferences with a font from a file (drawn
    /// in its own face: the file is one of the package's), one of the system
    /// and one whose file is gone. One window only: the second dialog is not
    /// built before the first is gone (the signal 11 of the plan).
    #[gtk::test]
    fn the_page_of_custom_fonts_in_pictures() {
        use crate::preferences::custom_fonts;
        use crate::reading::font_actions::register_present;
        start_application();
        register_the_package();
        let file = super::renamed_caladea(crate::testing::folder(), "Quire Serif.ttf");
        let mut from_a_file = file_family("Quire Serif", "ttf", false);
        if let FontSource::File { path, .. } = &mut from_a_file.source {
            *path = file;
        }
        let customs = vec![
            from_a_file,
            installed_family("Noto Serif"),
            file_family("Vollkorn", "ttf", true),
        ];
        register_present(&customs);
        let parts = custom_fonts::build();
        parts
            .list
            .set_lines(manage_lines(&customs, &Machine::detect()));
        let view = adw::NavigationView::new();
        view.add(&parts.page);
        let application = start_application();
        let window = gtk::Window::builder()
            .application(&application)
            .default_width(480)
            .default_height(760)
            .child(&view)
            .build();
        window.present();
        wait_until("the window", || window.is_mapped());
        wait_for_frames(&window, 3);
        photograph(&window, "preferences-custom-fonts");
        // Nothing added: only the two buttons.
        parts.list.set_lines(Vec::new());
        wait_for_frames(&window, 3);
        photograph(&window, "preferences-custom-fonts-empty");
        window.destroy();
    }
}
