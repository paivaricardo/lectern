// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The dialogs and the commands of the folders, on a scripted door in front of
//! a real core in memory (the fake Instapaper is behind it): New Folder…,
//! Rename Folder…, Move Up and Move Down, Delete Folder with Undo, and the
//! drop of an article. One test for each rule.
//!
//! The dialog is presented over a window, as the app's window does when
//! `Output::Present` says so.

use std::sync::Arc;

use lectern_core::facade::undo::UndoKind;
use lectern_core::facade::FacadeError;
use lectern_core::library::types::Folder;
use lectern_core::library::LibraryError;
use relm4::adw::prelude::*;
use relm4::{adw, gtk};

use super::dialog::{CANCEL, GO};
use super::*;
use crate::contract::{AppCore, Button};
use crate::testing::display::{start_application, wait_until};
use crate::testing::fixture::{sample, Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::find_all_descendants_by_type;
use crate::testing::ComponentTester;

/// The folders screen with its dialog presented over a window, a core in
/// memory behind a scripted door, and what it said.
struct Rig {
    folders: ComponentTester<Folders>,
    window: adw::ApplicationWindow,
    notices: Notices,
    script: Arc<Script>,
    /// The real core, to look at what happened to the library and to undo.
    real: AppCore,
    /// Last, so that it drops after the screen and the core runtime stays.
    fixture: Fixture,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.folders.widget().force_close();
        self.window.destroy();
    }
}

/// With the scripted door: it spies, and a move is its own (the answer of an
/// undo entry that is not in the core).
fn rig() -> Rig {
    rig_with(Fixture::with_library(), false)
}

/// With the real core in memory: a move happens, and so does its undo.
fn rig_real() -> Rig {
    rig_with(Fixture::with_library(), true)
}

fn rig_with(fixture: Fixture, real: bool) -> Rig {
    let app = start_application();
    let (scripted, script) = fixture.scripted();
    let core = if real { fixture.core() } else { scripted };
    let (toasts, notices) = Notices::collect();
    let folders = ComponentTester::<Folders>::launch(Init {
        services: Services {
            core: core.clone(),
            toasts,
        },
    });
    let window = adw::ApplicationWindow::new(&app);
    // The actions that the menu fires, as the window installs them.
    catalog::install_window_actions(&window, |_| {});
    window.present();
    wait_until("the window", || window.is_mapped());
    crate::testing::display::wait_for_frames(&window, 2);
    let rig = Rig {
        folders,
        window,
        notices,
        script,
        real: fixture.core(),
        fixture,
    };
    // The first event reads the folders.
    wait_until("the first reading", || {
        rig.folders.process_events();
        !rig.folders.model().known.is_empty()
    });
    rig
}

impl Rig {
    fn send(&self, input: Input) {
        self.folders.send_input(input);
        self.folders.process_events();
    }

    fn act(&self, id: Id) {
        self.send(Input::Action(id));
    }

    fn target(&self, folder: &Folder) {
        self.send(Input::Target(Some(folder.id)));
    }

    /// What the screen asked the window to present, now.
    fn presented(&self) -> usize {
        self.folders.process_events();
        let mut count = 0;
        while let Some(Output::Present) = self.folders.try_recv_output() {
            count += 1;
            self.folders.widget().present(Some(&self.window));
        }
        count
    }

    /// Fires an action and waits for the dialog that it opens.
    fn open_dialog(&self, id: Id) -> adw::AlertDialog {
        self.act(id);
        wait_until("the dialog to be asked for", || self.presented() > 0);
        let alert = self.folders.widget().clone();
        wait_until("the dialog on screen", || alert.is_mapped());
        crate::testing::display::wait_for_frames(&self.window, 2);
        alert
    }

    /// Waits for the dialog to be on screen: after a refusal it comes back,
    /// which the window does when the screen asks it to present it again.
    fn wait_for_the_dialog(&self) {
        wait_until("the dialog on screen", || {
            self.presented();
            self.alert().is_mapped()
        });
    }

    fn alert(&self) -> adw::AlertDialog {
        self.folders.widget().clone()
    }

    fn type_name(&self, text: &str) {
        self.folders.model().dialog.entry().set_text(text);
        self.folders.process_events();
    }

    fn press(&self, response: &str) {
        let label = match response {
            GO => match self.folders.model().open {
                Some(Open::New) => words::create(),
                _ => words::rename(),
            },
            _ => words::cancel(),
        };
        let button = find_all_descendants_by_type::<gtk::Button>(&self.alert())
            .into_iter()
            .find(|button| button.label().is_some_and(|text| text == label))
            .unwrap_or_else(|| panic!("no button says {label:?}"));
        button.emit_clicked();
        self.folders.process_events();
    }

    fn go_enabled(&self) -> bool {
        self.alert().is_response_enabled(GO)
    }

    fn problem(&self) -> Option<String> {
        let model = self.folders.model();
        let label = find_all_descendants_by_type::<gtk::Label>(model.dialog.alert())
            .into_iter()
            .find(|label| label.has_css_class("folders-problem"))
            .expect("the line of the problem");
        label.is_visible().then(|| label.label().to_string())
    }

    fn open(&self) -> bool {
        self.folders.model().open.is_some()
    }

    fn folders_now(&self) -> Vec<Folder> {
        let core = self.real.clone();
        self.fixture
            .run(async move { core.folders().await })
            .expect("the folders")
    }

    fn titles(&self) -> Vec<String> {
        self.folders_now()
            .into_iter()
            .map(|folder| folder.title)
            .collect()
    }

    fn work(&self) -> Folder {
        self.fixture.folder(sample::WORK)
    }

    fn kept(&self) -> Folder {
        self.fixture.folder(sample::KEPT_HERE)
    }
}

// --- New Folder… -----------------------------------------------------------

#[gtk::test]
fn new_folder_opens_a_dialog_with_an_empty_field_and_create_insensitive() {
    let rig = rig();

    let alert = rig.open_dialog(Id::NewFolder);

    assert_eq!(alert.heading().as_deref(), Some("New Folder"));
    assert_eq!(rig.folders.model().dialog.typed(), "");
    assert!(!rig.go_enabled(), "no name, no Create");
    assert_eq!(alert.default_response().as_deref(), Some(GO));
    wait_until("the focus on the field", || {
        alert.focus().is_some_and(|focus| {
            focus.is_ancestor(rig.folders.model().dialog.entry())
                || &focus
                    == rig
                        .folders
                        .model()
                        .dialog
                        .entry()
                        .upcast_ref::<gtk::Widget>()
        })
    });
}

#[gtk::test]
fn create_is_sensitive_only_while_there_is_a_name_in_the_field() {
    let rig = rig();
    rig.open_dialog(Id::NewFolder);

    for blank in ["", "   ", "\t "] {
        rig.type_name(blank);
        assert!(!rig.go_enabled(), "{blank:?}");
    }
    rig.type_name("Long Reads");
    assert!(rig.go_enabled());
    rig.type_name("  ");
    assert!(!rig.go_enabled(), "a name that was erased is not one");
}

#[gtk::test]
fn create_asks_the_core_for_the_name_without_blanks_and_the_dialog_closes() {
    let rig = rig();
    rig.open_dialog(Id::NewFolder);

    rig.type_name("  Long Reads ");
    rig.press(GO);

    wait_until("the folder", || {
        rig.titles().contains(&"Long Reads".to_owned())
    });
    wait_until("the dialog to close", || !rig.open());
    assert_eq!(
        rig.script.on.create_folder.times(),
        1,
        "one ask, whatever the key"
    );
    assert_eq!(rig.notices.all(), [], "the sidebar shows it: no toast");
}

#[gtk::test]
fn a_new_folder_lands_at_the_end_and_changes_nothing_else_on_the_screen() {
    let rig = rig();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Later");
    rig.press(GO);
    wait_until("the folder", || rig.titles().contains(&"Later".to_owned()));
    wait_until("the dialog to close", || !rig.open());

    assert_eq!(rig.titles().last().map(String::as_str), Some("Later"));
    // No output but the one that opened the dialog: the screen that is shown
    // does not change.
    assert!(rig.folders.try_recv_output().is_none());
}

#[gtk::test]
fn a_name_that_a_folder_has_is_said_while_it_is_typed_and_the_button_waits() {
    let rig = rig();
    rig.open_dialog(Id::NewFolder);

    rig.type_name("work");

    assert_eq!(rig.problem().as_deref(), Some(words::exists().as_str()));
    assert_eq!(words::exists(), "A folder with that name already exists.");
    assert!(!rig.go_enabled(), "nothing to press");
    assert!(rig.alert().is_mapped(), "and nothing blinks");
    rig.send(Input::Go);
    assert_eq!(rig.script.on.create_folder.times(), 0, "nothing is asked");

    // Any other name takes the sentence away and the button is back.
    rig.type_name("Works");
    assert_eq!(rig.problem(), None);
    assert!(rig.go_enabled());
    rig.type_name("  WORK ");
    assert_eq!(rig.problem().as_deref(), Some(words::exists().as_str()));
    assert!(!rig.go_enabled());
}

#[gtk::test]
fn a_name_that_the_screen_does_not_know_is_taken_is_the_cores_to_refuse_and_the_dialog_stays_with_the_text(
) {
    let rig = rig();
    rig.script
        .on
        .create_folder
        .fail(FacadeError::Library(LibraryError::Duplicate));
    rig.open_dialog(Id::NewFolder);

    let left = std::rc::Rc::new(std::cell::Cell::new(0));
    rig.alert().connect_unmap({
        let left = std::rc::Rc::clone(&left);
        move |_| left.set(left.get() + 1)
    });
    rig.alert().connect_closed({
        let left = std::rc::Rc::clone(&left);
        move |_| left.set(left.get() + 1)
    });

    rig.type_name("Fresh");
    assert!(rig.go_enabled(), "the screen knows nothing against it");
    rig.press(GO);

    wait_until("the sentence", || rig.problem().is_some());
    assert_eq!(left.get(), 0, "it never left the screen");
    assert_eq!(rig.presented(), 0, "nor was presented again");
    assert_eq!(rig.problem().as_deref(), Some(words::exists().as_str()));
    assert!(rig.open(), "the dialog is not given up");
    assert!(rig.alert().is_mapped());
    assert_eq!(rig.folders.model().dialog.typed(), "Fresh", "with the text");
    assert!(rig.go_enabled(), "so that it is fixed and tried again");
}

#[gtk::test]
fn a_folder_made_elsewhere_while_the_name_is_typed_is_heard_and_one_that_goes_frees_it() {
    let rig = rig();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Fresh");
    assert!(rig.go_enabled());

    let (core, name) = (
        rig.real.clone(),
        lectern_core::facade::input::Name::new("fresh").expect("a name"),
    );
    let made = rig
        .fixture
        .run(async move { core.create_folder(name).await })
        .expect("made");
    wait_until("the sentence", || rig.problem().is_some());
    assert!(!rig.go_enabled());

    let core = rig.real.clone();
    rig.fixture
        .run(async move { core.delete_folder(made.id).await })
        .expect("deleted");
    wait_until("the sentence to go", || rig.problem().is_none());
    assert!(rig.go_enabled());
}

#[gtk::test]
fn a_name_that_the_core_refuses_is_said_in_its_words_and_typing_takes_the_sentence_away() {
    let rig = rig();
    rig.script.on.create_folder.fail(FacadeError::Offline);
    rig.open_dialog(Id::NewFolder);

    rig.type_name("Someday");
    rig.press(GO);
    wait_until("the sentence", || rig.problem().is_some());
    rig.wait_for_the_dialog();
    assert_eq!(
        rig.problem().as_deref(),
        Some(sentences::sentence(&FacadeError::Offline).as_str())
    );

    // A new try: the sentence is about the text that was, and goes.
    rig.type_name("Someday 2");
    assert_eq!(rig.problem(), None);
    rig.press(GO);
    wait_until("the folder", || {
        rig.titles().contains(&"Someday 2".to_owned())
    });
    wait_until("the dialog to close", || !rig.open());
}

#[gtk::test]
fn while_the_core_is_asked_a_second_press_asks_nothing_and_a_refusal_is_said_in_the_dialog() {
    let rig = rig();
    let gate = rig.script.on.create_folder.hold();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Slow");

    rig.press(GO);
    wait_until("the ask", || gate.arrived() == 1);
    crate::testing::display::run_for(std::time::Duration::from_millis(80));
    assert!(rig.alert().is_mapped(), "it stays while the core answers");
    rig.send(Input::Go);
    rig.folders.process_events();
    assert_eq!(gate.arrived(), 1, "asked once");
    assert!(rig.open(), "what was typed is not given up");
    assert!(
        !rig.go_enabled(),
        "nothing to press while the core is asked"
    );

    gate.fail(FacadeError::Offline);
    wait_until("the sentence", || rig.problem().is_some());
    rig.wait_for_the_dialog();
    assert_eq!(rig.folders.model().dialog.typed(), "Slow");
}

#[gtk::test]
fn the_folder_that_is_being_made_is_not_said_to_exist_before_the_answer() {
    let rig = rig();
    let gate = rig.script.on.create_folder.hold();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Slow");
    rig.press(GO);
    wait_until("the ask", || gate.arrived() == 1);

    // The core made it, and the event of the folders comes before the answer.
    let core = rig.real.clone();
    let name = lectern_core::facade::input::Name::new("Slow").expect("a name");
    let made = rig
        .fixture
        .run(async move { core.create_folder(name).await })
        .expect("made");
    wait_until("the screen to know the folder", || {
        rig.folders.process_events();
        rig.folders.model().known.iter().any(|f| f.title == "Slow")
    });

    assert_eq!(rig.problem(), None);
    gate.answer(made);
    wait_until("the dialog to close", || !rig.open());
}

#[gtk::test]
fn enter_right_after_the_letter_that_makes_the_name_taken_does_not_close_the_dialog() {
    let rig = rig();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Wor");
    assert!(rig.go_enabled());

    // Create is pressed before the screen has read the last letter.
    rig.folders.model().dialog.entry().set_text("Work");
    rig.press(GO);
    crate::testing::display::run_for(std::time::Duration::from_millis(80));

    assert!(rig.open() && rig.alert().is_mapped(), "with the text");
    assert_eq!(rig.problem().as_deref(), Some(words::exists().as_str()));
    assert_eq!(rig.script.on.create_folder.times(), 0);
    // And Cancel is still Cancel.
    rig.press(CANCEL);
    wait_until("the dialog to go", || !rig.alert().is_mapped());
}

#[gtk::test]
fn the_answer_of_another_question_does_not_close_the_dialog() {
    let rig = rig();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Typed");
    // Two tickets of another counter: one of them is not the screen's.
    let other = crate::core::latest::Latest::default();
    other.ask();
    let old = other.ask();

    rig.send(Input::Made(old, Ok(())));

    assert!(rig.open(), "an answer that nobody waits for closes nothing");
    assert_eq!(rig.folders.model().dialog.typed(), "Typed");
}

#[gtk::test]
fn a_reading_of_the_folders_that_is_old_is_not_taken() {
    let rig = rig();
    let known = rig.folders.model().known.len();
    // The reading of the first event is the screen's ticket 1 or later.
    rig.send(Input::Core(lectern_core::facade::Event::Folders));
    rig.send(Input::Core(lectern_core::facade::Event::Folders));
    let other = crate::core::latest::Latest::default();
    let old = other.ask();

    rig.send(Input::Listed(old, Ok(Private(Vec::new()))));

    assert_eq!(rig.folders.model().known.len(), known);
}

#[gtk::test]
fn rename_with_the_name_the_folder_has_asks_nothing() {
    let rig = rig();
    rig.target(&rig.kept());
    rig.open_dialog(Id::RenameFolder);

    rig.send(Input::Go);
    crate::testing::display::run_for(std::time::Duration::from_millis(80));

    assert_eq!(rig.script.on.rename_folder.times(), 0);
    assert!(rig.open());
}

#[gtk::test]
fn cancel_while_the_core_is_asked_closes_the_dialog_and_the_answer_is_nobodys() {
    let rig = rig();
    let gate = rig.script.on.create_folder.hold();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Slow");
    rig.press(GO);
    wait_until("the ask", || gate.arrived() == 1);

    rig.press(CANCEL);

    wait_until("the dialog to close", || !rig.open());
    wait_until("the dialog to go", || !rig.alert().is_mapped());
    // What the core answers later is nobody's: the dialog is not brought back
    // and nothing is said.
    gate.fail(FacadeError::Offline);
    crate::testing::display::run_for(std::time::Duration::from_millis(120));
    assert_eq!(rig.presented(), 0);
    assert!(!rig.alert().is_mapped());
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn a_dialog_that_is_closed_from_outside_is_forgotten() {
    // Its window going away, or anything else that closes it without this
    // screen: nothing stays open in the model.
    let rig = rig();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Typed");
    assert!(rig.open());

    rig.alert().force_close();

    wait_until("the dialog to be forgotten", || {
        rig.folders.process_events();
        !rig.open()
    });
}

#[gtk::test]
fn a_dialog_cancelled_after_a_refusal_leaves_nothing_for_the_next_one() {
    let rig = rig();
    let gate = rig.script.on.create_folder.hold();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Gone");
    rig.press(GO);
    wait_until("the ask", || gate.arrived() == 1);

    gate.fail(FacadeError::Offline);
    wait_until("the sentence", || rig.problem().is_some());
    assert_eq!(
        rig.problem().as_deref(),
        Some(sentences::sentence(&FacadeError::Offline).as_str())
    );

    // Now it is cancelled: nothing of it is left for the next one.
    rig.press(CANCEL);
    wait_until("the dialog to close", || !rig.open());
    rig.open_dialog(Id::NewFolder);
    assert_eq!(rig.problem(), None);
    assert_eq!(rig.folders.model().dialog.typed(), "");
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn cancel_closes_the_dialog_and_asks_nothing() {
    let rig = rig();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Never");
    rig.press(CANCEL);
    wait_until("the dialog to close", || !rig.open());
    wait_until("the dialog to go", || !rig.alert().is_mapped());
    assert_eq!(rig.script.on.create_folder.times(), 0);
}

#[gtk::test]
fn typed_keys_and_a_real_enter_create_the_folder_and_enter_on_a_blank_name_asks_nothing() {
    let rig = rig();
    let alert = rig.open_dialog(Id::NewFolder);
    wait_until("the keyboard in the dialog", || alert.focus().is_some());
    crate::testing::display::wait_for_frames(&rig.window, 3);

    // Blank: Enter does not reach the core.
    crate::testing::display::press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
    assert_eq!(rig.script.on.create_folder.times(), 0);

    for typed in "Maps".chars() {
        crate::testing::display::type_char(typed);
    }
    crate::testing::display::press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());

    wait_until("the ask", || rig.script.on.create_folder.times() == 1);
    wait_until("the dialog to close", || !rig.open());
    assert!(rig.titles().contains(&"Maps".to_owned()));
}

#[gtk::test]
fn escape_closes_the_dialog_and_asks_nothing() {
    // Esc is the close response.
    let rig = rig();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Never");
    let alert = rig.alert();
    wait_until("the focus in the dialog", || alert.focus().is_some());
    crate::testing::display::press(gtk::gdk::Key::Escape, gtk::gdk::ModifierType::empty());
    wait_until("the dialog to close", || !rig.open());
    wait_until("the dialog to go", || !rig.alert().is_mapped());
    assert_eq!(rig.script.on.create_folder.times(), 0);
}

#[gtk::test]
fn the_dialog_opens_again_after_it_closed_with_nothing_of_the_last_time() {
    let rig = rig();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("First");
    rig.press(CANCEL);
    wait_until("the dialog to close", || !rig.open());

    let alert = rig.open_dialog(Id::NewFolder);

    assert_eq!(rig.folders.model().dialog.typed(), "");
    assert!(!rig.go_enabled());
    assert!(alert.is_mapped());
}

#[gtk::test]
fn the_keys_of_the_window_do_not_open_a_second_dialog() {
    let rig = rig();
    rig.open_dialog(Id::NewFolder);
    rig.type_name("Typed");

    rig.act(Id::NewFolder);

    assert_eq!(rig.presented(), 0, "one dialog at a time");
    assert_eq!(
        rig.folders.model().dialog.typed(),
        "Typed",
        "and its text stays"
    );
}

// --- Rename Folder… ---------------------------------------------------------

#[gtk::test]
fn rename_opens_with_the_name_the_folder_has_selected_and_rename_insensitive() {
    let rig = rig();
    rig.target(&rig.kept());

    let alert = rig.open_dialog(Id::RenameFolder);

    assert_eq!(alert.heading().as_deref(), Some("Rename Folder"));
    let model = rig.folders.model();
    assert_eq!(model.dialog.typed(), "Kept here");
    assert_eq!(
        model.dialog.entry().selection_bounds(),
        Some((0, 9)),
        "typing replaces it"
    );
    drop(model);
    assert!(!rig.go_enabled(), "the same name is not a change");
    assert_eq!(rig.alert().response_label(GO).as_str(), "Rename");
}

#[gtk::test]
fn rename_is_sensitive_for_a_name_that_differs_and_not_for_the_same_one_or_a_blank() {
    let rig = rig();
    rig.target(&rig.kept());
    rig.open_dialog(Id::RenameFolder);

    rig.type_name("Kept here");
    assert!(!rig.go_enabled());
    rig.type_name("  Kept here  ");
    assert!(!rig.go_enabled(), "with blanks around it, still the same");
    rig.type_name("   ");
    assert!(!rig.go_enabled());
    rig.type_name("kept here");
    assert!(rig.go_enabled(), "another case is a change");
}

#[gtk::test]
fn rename_asks_the_core_for_this_folder_and_the_new_name_and_closes() {
    let rig = rig();
    let kept = rig.kept();
    rig.target(&kept);
    rig.open_dialog(Id::RenameFolder);

    rig.type_name(" Garden notes ");
    rig.press(GO);

    wait_until("the new name", || {
        rig.titles().contains(&"Garden notes".to_owned())
    });
    wait_until("the dialog to close", || !rig.open());
    let asked = rig.script.on.rename_folder.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].0, kept.id);
    assert_eq!(asked[0].1.as_str(), "Garden notes");
    assert_eq!(rig.notices.all(), [], "the sidebar shows it: no toast");
}

#[gtk::test]
fn a_rename_to_the_name_of_another_folder_is_said_at_once_and_to_its_own_in_another_case_is_free() {
    let rig = rig();
    rig.target(&rig.kept());
    rig.open_dialog(Id::RenameFolder);

    rig.type_name("WORK");
    assert_eq!(rig.problem().as_deref(), Some(words::exists().as_str()));
    assert!(!rig.go_enabled());
    assert!(rig.open());

    // The folder's own name in other letters is a change, not a repeat.
    rig.type_name("kept HERE");
    assert_eq!(rig.problem(), None);
    assert!(rig.go_enabled());
}

#[gtk::test]
fn a_folder_on_instapaper_cannot_be_renamed_and_the_core_says_so_in_the_dialog() {
    // The menu does not offer it; a key or an old menu that does is answered.
    let rig = rig();
    rig.target(&rig.work());
    rig.open_dialog(Id::RenameFolder);

    rig.type_name("Job");
    rig.press(GO);

    wait_until("the sentence", || rig.problem().is_some());
    assert_eq!(
        rig.problem().as_deref(),
        Some(sentences::sentence(&FacadeError::Library(LibraryError::RemoteFolder)).as_str())
    );
    assert_eq!(rig.titles(), ["Work", "Kept here"]);
}

#[gtk::test]
fn rename_with_no_menu_open_has_no_folder_and_does_nothing() {
    let rig = rig();

    rig.act(Id::RenameFolder);
    crate::testing::display::run_for(std::time::Duration::from_millis(80));

    assert_eq!(rig.presented(), 0);
    assert!(!rig.open());
}

#[gtk::test]
fn the_dialog_that_renames_closes_when_the_folder_is_gone() {
    let rig = rig();
    let kept = rig.kept();
    rig.target(&kept);
    rig.open_dialog(Id::RenameFolder);
    rig.type_name("Half typed");

    // Deleted somewhere else: the core says so with an event.
    let core = rig.real.clone();
    rig.fixture
        .run(async move { core.delete_folder(kept.id).await })
        .expect("deleted");

    wait_until("the dialog to close", || !rig.open());
}

#[gtk::test]
fn a_folder_renamed_elsewhere_changes_what_the_same_name_is() {
    let rig = rig();
    let kept = rig.kept();
    rig.target(&kept);
    rig.open_dialog(Id::RenameFolder);
    rig.type_name("My own text");

    let core = rig.real.clone();
    let name = lectern_core::facade::input::Name::new("From the phone").expect("a name");
    rig.fixture
        .run(async move { core.rename_folder(kept.id, name).await })
        .expect("renamed");
    wait_until("the new name to be known", || {
        rig.folders.process_events();
        rig.folders.model().current_name() == Some("From the phone")
    });

    // What was typed stays, and "the same name" is the new one.
    assert_eq!(rig.folders.model().dialog.typed(), "My own text");
    assert!(rig.go_enabled());
    rig.type_name("From the phone");
    assert!(!rig.go_enabled());
    rig.type_name("Kept here");
    assert!(rig.go_enabled(), "the old name is a change now");
}

// --- Delete Folder -----------------------------------------------------------

#[gtk::test]
fn delete_acts_at_once_without_a_question_and_the_toast_names_the_folder_with_undo() {
    let rig = rig();
    let work = rig.work();
    rig.target(&work);

    rig.act(Id::DeleteFolder);

    rig.notices.wait_for(1);
    assert_eq!(rig.titles(), ["Kept here"]);
    let notice = rig.notices.all().remove(0);
    assert_eq!(notice.text, "Folder Work deleted");
    let Some(Button::Undo(undo)) = notice.button else {
        panic!("the toast has an Undo");
    };
    assert!(rig.real.can_undo(undo));
    assert_eq!(rig.presented(), 0, "no dialog");
}

#[gtk::test]
fn undo_brings_the_folder_and_its_articles_back_and_they_went_to_inbox_meanwhile() {
    let rig = rig();
    let work = rig.work();
    let item = rig.fixture.row(sample::IN_THE_WORK_FOLDER).item.id;
    rig.target(&work);

    rig.act(Id::DeleteFolder);
    rig.notices.wait_for(1);
    let place = |rig: &Rig| {
        let core = rig.real.clone();
        rig.fixture
            .run(async move { core.move_choices(item).await })
            .expect("the choices")
            .current
    };
    assert_eq!(place(&rig), Destination::Inbox, "as on Instapaper");

    let Some(Button::Undo(undo)) = rig.notices.all()[0].button.clone() else {
        panic!("the toast has an Undo");
    };
    let core = rig.real.clone();
    rig.fixture
        .run(async move { core.undo(undo).await })
        .expect("undone");

    assert_eq!(rig.titles(), ["Work", "Kept here"]);
    assert_eq!(place(&rig), Destination::Folder(work.id));
}

#[gtk::test]
fn deleting_a_folder_that_is_already_gone_asks_nothing() {
    let rig = rig();
    let work = rig.work();
    rig.target(&work);
    let core = rig.real.clone();
    rig.fixture
        .run(async move { core.delete_folder(work.id).await })
        .expect("deleted");

    rig.act(Id::DeleteFolder);
    crate::testing::display::run_for(std::time::Duration::from_millis(80));

    assert_eq!(rig.script.on.delete_folder.times(), 0);
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn a_delete_that_fails_is_a_toast_with_the_sentence_and_no_undo() {
    let rig = rig();
    rig.script.on.delete_folder.fail(FacadeError::Closed);
    rig.target(&rig.work());

    rig.act(Id::DeleteFolder);

    rig.notices.wait_for(1);
    assert_eq!(
        rig.notices.all(),
        [Notice::plain(sentences::sentence(&FacadeError::Closed))]
    );
    assert_eq!(rig.titles(), ["Work", "Kept here"]);
}

// --- Move Up and Move Down ---------------------------------------------------

#[gtk::test]
fn move_up_puts_the_folder_before_its_neighbor_and_says_nothing() {
    let rig = rig();
    let (work, kept) = (rig.work(), rig.kept());
    rig.target(&kept);

    rig.act(Id::MoveUp);

    wait_until("the new order", || rig.titles() == ["Kept here", "Work"]);
    assert_eq!(
        rig.script.on.reorder_folders.asked(),
        [vec![kept.id, work.id]]
    );
    assert_eq!(
        rig.notices.all(),
        [],
        "no toast: the other item is the way back"
    );
}

#[gtk::test]
fn move_down_puts_the_folder_after_its_neighbor() {
    let rig = rig();
    let (work, kept) = (rig.work(), rig.kept());
    rig.target(&work);

    rig.act(Id::MoveDown);

    wait_until("the new order", || rig.titles() == ["Kept here", "Work"]);
    assert_eq!(
        rig.script.on.reorder_folders.asked(),
        [vec![kept.id, work.id]]
    );
}

#[gtk::test]
fn at_an_end_the_folder_cannot_go_further_and_nothing_is_asked() {
    let rig = rig();
    rig.target(&rig.work());
    rig.act(Id::MoveUp);
    rig.target(&rig.kept());
    rig.act(Id::MoveDown);
    crate::testing::display::run_for(std::time::Duration::from_millis(80));

    assert_eq!(rig.script.on.reorder_folders.times(), 0);
    assert_eq!(rig.titles(), ["Work", "Kept here"]);
}

#[gtk::test]
fn the_item_of_the_menu_is_insensitive_at_its_end() {
    let rig = rig();
    let enabled = |name: &str| {
        rig.window
            .lookup_action(name)
            .expect("the action is the window's")
            .is_enabled()
    };

    rig.target(&rig.work());
    assert!(!enabled("move-up"), "the first cannot go up");
    assert!(enabled("move-down"));

    rig.target(&rig.kept());
    assert!(enabled("move-up"));
    assert!(!enabled("move-down"), "the last cannot go down");
}

#[gtk::test]
fn a_folder_that_comes_new_gives_the_last_one_its_room_to_go_down() {
    let rig = rig();
    let kept = rig.kept();
    rig.target(&kept);
    assert!(!rig
        .window
        .lookup_action("move-down")
        .expect("it")
        .is_enabled());

    let core = rig.real.clone();
    let name = lectern_core::facade::input::Name::new("Later").expect("a name");
    rig.fixture
        .run(async move { core.create_folder(name).await })
        .expect("made");

    wait_until("the room", || {
        rig.folders.process_events();
        rig.window
            .lookup_action("move-down")
            .expect("it")
            .is_enabled()
    });
}

#[gtk::test]
fn a_move_is_in_the_undo_list_all_the_same() {
    let rig = rig_real();
    rig.target(&rig.kept());
    rig.act(Id::MoveUp);
    // The order is written before the entry of the undo list is made: the
    // titles say that the write is in, and the list says the rest.
    wait_until("the new order", || rig.titles() == ["Kept here", "Work"]);
    let core = rig.real.clone();
    wait_until("the move in the undo list", || {
        core.last_undo() == Some(UndoKind::ReorderFolders)
    });
    rig.fixture
        .run(async move { core.undo_last().await })
        .expect("undone");

    assert_eq!(rig.titles(), ["Work", "Kept here"]);
}

// --- The drop of an article ------------------------------------------------

fn item(rig: &Rig, title: &str) -> ItemId {
    rig.fixture.row(title).item.id
}

fn place_of(rig: &Rig, item: ItemId) -> Destination {
    let core = rig.real.clone();
    rig.fixture
        .run(async move { core.move_choices(item).await })
        .expect("the choices")
        .current
}

#[gtk::test]
fn dropping_an_article_on_a_folder_moves_it_and_the_toast_says_where_with_undo() {
    let rig = rig_real();
    let (plain, work) = (item(&rig, sample::PLAIN), rig.work());

    rig.send(Input::Drop {
        item: plain,
        to: Destination::Folder(work.id),
    });

    rig.notices.wait_for(1);
    let notice = rig.notices.all().remove(0);
    assert_eq!(notice.text, "Article moved to Work");
    let Some(Button::Undo(undo)) = notice.button else {
        panic!("the toast has an Undo");
    };
    assert!(rig.real.can_undo(undo));
    assert_eq!(place_of(&rig, plain), Destination::Folder(work.id));
}

#[gtk::test]
fn dropping_on_inbox_or_the_archive_says_so_in_the_words_of_the_table() {
    let rig = rig_real();
    let in_work = item(&rig, sample::IN_THE_WORK_FOLDER);
    let plain = item(&rig, sample::PLAIN);

    rig.send(Input::Drop {
        item: in_work,
        to: Destination::Inbox,
    });
    rig.notices.wait_for(1);
    rig.send(Input::Drop {
        item: plain,
        to: Destination::Archive,
    });
    rig.notices.wait_for(2);

    let said: Vec<String> = rig.notices.all().into_iter().map(|n| n.text).collect();
    assert_eq!(said, ["Article moved to Inbox", "Article archived"]);
    assert_eq!(place_of(&rig, in_work), Destination::Inbox);
    assert_eq!(place_of(&rig, plain), Destination::Archive);
}

#[gtk::test]
fn dropping_where_the_article_already_is_changes_nothing_and_says_nothing() {
    // The core answers `None` for the same place: nothing changed, so there is
    // nothing to undo and nothing to say.
    let rig = rig();
    rig.script.on.move_to.answer(None);
    let in_work = item(&rig, sample::IN_THE_WORK_FOLDER);

    rig.send(Input::Drop {
        item: in_work,
        to: Destination::Folder(rig.work().id),
    });
    wait_until("the ask", || rig.script.on.move_to.times() == 1);
    crate::testing::display::run_for(std::time::Duration::from_millis(80));

    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn the_real_core_does_not_move_an_article_to_the_place_it_is_in() {
    let rig = rig_real();
    let in_work = item(&rig, sample::IN_THE_WORK_FOLDER);

    rig.send(Input::Drop {
        item: in_work,
        to: Destination::Folder(rig.work().id),
    });
    crate::testing::display::run_for(std::time::Duration::from_millis(100));

    assert_eq!(rig.notices.all(), []);
    assert_eq!(rig.real.last_undo(), None, "no entry of Undo was made");
}

#[gtk::test]
fn a_folder_that_cannot_take_the_article_refuses_the_drop_in_the_sentence_of_the_core() {
    // An article on Instapaper does not go into a folder that is only in
    // Lectern. The sidebar refuses it before (`Accepting`); the core, after.
    let rig = rig_real();
    let plain = item(&rig, sample::PLAIN);

    rig.send(Input::Drop {
        item: plain,
        to: Destination::Folder(rig.kept().id),
    });

    rig.notices.wait_for(1);
    assert_eq!(
        rig.notices.all(),
        [Notice::plain(sentences::sentence(&FacadeError::Library(
            LibraryError::LocalFolder
        )))]
    );
    assert_eq!(place_of(&rig, plain), Destination::Inbox, "it did not move");
}

#[gtk::test]
fn an_article_only_in_lectern_goes_into_a_folder_that_is_only_in_lectern() {
    let rig = rig_real();
    let document = item(&rig, sample::DOCUMENT);

    rig.send(Input::Drop {
        item: document,
        to: Destination::Folder(rig.kept().id),
    });

    rig.notices.wait_for(1);
    assert_eq!(rig.notices.all()[0].text, "Article moved to Kept here");
}

#[gtk::test]
fn a_drop_names_the_folder_as_it_is_called_when_the_article_lands() {
    let rig = rig_real();
    let kept = rig.kept();
    let document = item(&rig, sample::DOCUMENT);
    let core = rig.real.clone();
    let name = lectern_core::facade::input::Name::new("Renamed in the meantime").expect("a name");
    rig.fixture
        .run(async move { core.rename_folder(kept.id, name).await })
        .expect("renamed");

    rig.send(Input::Drop {
        item: document,
        to: Destination::Folder(kept.id),
    });

    rig.notices.wait_for(1);
    assert_eq!(
        rig.notices.all()[0].text,
        "Article moved to Renamed in the meantime"
    );
}

// --- Names from outside --------------------------------------------------------

/// Names as awkward as a name can be: markup, a placeholder, quotes, emoji,
/// Arabic, a long one, and one that is nothing but a word with spaces inside.
fn awkward_names() -> Vec<String> {
    vec![
        "<b>Bold</b> & <i>more</i>".to_owned(),
        "{} %s %1$s ${HOME}".to_owned(),
        "He said \"no\", she said ‘yes’".to_owned(),
        "Café 🌍🚀 — résumé".to_owned(),
        "مقالات للقراءة لاحقا".to_owned(),
        "a name that goes on and on ".repeat(12).trim().to_owned(),
    ]
}

#[gtk::test]
fn a_name_goes_through_the_dialog_the_core_and_the_toasts_as_the_text_it_is() {
    let rig = rig();
    for (number, name) in awkward_names().into_iter().enumerate() {
        rig.open_dialog(Id::NewFolder);
        rig.type_name(&name);
        assert!(rig.go_enabled(), "{name}");
        rig.press(GO);
        wait_until("the folder", || rig.titles().contains(&name));
        wait_until("the dialog to close", || !rig.open());

        let made = rig
            .folders_now()
            .into_iter()
            .find(|folder| folder.title == name)
            .expect("the folder is called what was typed");
        rig.target(&made);
        rig.act(Id::DeleteFolder);
        rig.notices.wait_for(number + 1);
        assert_eq!(
            rig.notices.all()[number].text,
            format!("Folder {name} deleted"),
            "the name is in the toast as it is"
        );
    }
}

#[gtk::test]
fn the_messages_never_show_a_name_when_they_are_printed() {
    let secret = lectern_core::library::types::Folder {
        id: FolderId(1),
        residence: lectern_core::library::types::Residence::Local,
        remote_id: None,
        title: "SECRET-NAME-OF-A-FOLDER".to_owned(),
        position: 1,
    };
    let messages = [
        format!(
            "{:?}",
            Input::Read(Next::Delete(FolderId(1)), Ok(Private(vec![secret.clone()])))
        ),
        format!(
            "{:?}",
            Input::Listed(Latest::default().ask(), Ok(Private(vec![secret])))
        ),
        format!(
            "{:?}",
            Input::Deleted(
                Private("SECRET-NAME-OF-A-FOLDER".to_owned()),
                Err(FacadeError::Closed)
            )
        ),
        format!(
            "{:?}",
            Input::Dropped(
                Private(Some("SECRET-NAME-OF-A-FOLDER".to_owned())),
                Destination::Inbox,
                Ok(None)
            )
        ),
    ];
    for message in messages {
        assert!(!message.contains("SECRET"), "{message}");
    }
}

/// Whether `code` has `word` as a word of its own (`log::` is not `catalog::`).
fn mentions(code: &str, word: &str) -> bool {
    code.match_indices(word).any(|(at, _)| {
        code[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !(before.is_alphanumeric() || before == '_'))
    })
}

#[test]
fn the_screen_writes_nothing_to_a_log() {
    // The names of folders come from outside and never go to a log: no
    // `tracing`, `log`, `print` or `dbg` anywhere in this folder, tests aside.
    let sources = [
        include_str!("mod.rs"),
        include_str!("dialog.rs"),
        include_str!("popover.rs"),
        include_str!("choices.rs"),
        include_str!("accepting.rs"),
        include_str!("naming.rs"),
        include_str!("order.rs"),
        include_str!("words.rs"),
    ];
    for source in sources {
        let code = source
            .split("#[cfg(test)]\nmod tests {")
            .next()
            .unwrap_or(source);
        for forbidden in [
            "tracing::",
            "log::",
            "println!",
            "eprintln!",
            "dbg!",
            "glib::g_",
            "g_warning",
        ] {
            assert!(!mentions(code, forbidden), "{forbidden}");
        }
    }
}

// --- The drag that dims ------------------------------------------------------

/// What the screen answered about a drag, since the last time.
fn accepting_said(rig: &Rig) -> Vec<Option<Accepting>> {
    rig.folders.process_events();
    let mut said = Vec::new();
    while let Some(output) = rig.folders.try_recv_output() {
        if let Output::Accepting(accepting) = output {
            said.push(accepting);
        }
    }
    said
}

fn choices_of(rig: &Rig, title: &str) -> lectern_core::facade::row::MoveChoices {
    let core = rig.real.clone();
    let item = rig.fixture.row(title).item.id;
    rig.fixture
        .run(async move { core.move_choices(item).await })
        .expect("the choices")
}

#[gtk::test]
fn a_drag_is_answered_with_who_takes_the_article_and_its_end_with_none() {
    let rig = rig_real();
    let item = rig.fixture.row(sample::PLAIN).item.id;

    rig.send(Input::Dragging(Some(item)));

    let mut said = Vec::new();
    wait_until("the answer", || {
        said.extend(accepting_said(&rig));
        !said.is_empty()
    });
    let Some(Some(accepting)) = said.first() else {
        panic!("who takes it: {said:?}");
    };
    assert!(accepting.takes(Destination::Folder(rig.work().id)));
    assert!(accepting.refuses(Destination::Folder(rig.kept().id)));

    rig.send(Input::Dragging(None));
    assert_eq!(accepting_said(&rig), [None]);
}

#[gtk::test]
fn an_answer_that_comes_after_the_drag_ended_is_not_sent() {
    let rig = rig();
    let item = rig.fixture.row(sample::PLAIN).item.id;
    let gate = rig.script.on.move_choices.hold();
    rig.send(Input::Dragging(Some(item)));
    wait_until("the question", || gate.arrived() == 1);

    rig.send(Input::Dragging(None));
    assert_eq!(accepting_said(&rig), [None], "the end is said at once");
    gate.answer(choices_of(&rig, sample::PLAIN));
    crate::testing::display::run_for(std::time::Duration::from_millis(120));

    assert_eq!(
        accepting_said(&rig),
        [],
        "nothing is dimmed for a drag that is over"
    );
}

#[gtk::test]
fn until_the_answer_comes_nothing_is_said_and_a_question_that_fails_dims_nothing() {
    let rig = rig();
    let item = rig.fixture.row(sample::PLAIN).item.id;
    let gate = rig.script.on.move_choices.hold();

    rig.send(Input::Dragging(Some(item)));
    wait_until("the question", || gate.arrived() == 1);
    assert_eq!(accepting_said(&rig), [], "no answer yet");

    gate.fail(FacadeError::Offline);
    crate::testing::display::run_for(std::time::Duration::from_millis(120));
    assert_eq!(accepting_said(&rig), [], "a failure dims nothing");
    assert_eq!(rig.notices.all(), [], "and says nothing: the drop will");
}
