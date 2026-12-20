// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The folders with the real neighbours: the whole window, with the sidebar of
//! TAR-066 and the list of TAR-067 on screen and the real core in memory
//! behind them. Only what needs them is here; the rest is proved on the screen
//! alone (`tests.rs`, `popover/tests.rs`).

use std::rc::Rc;

use lectern_core::facade::input::Destination;
use relm4::adw::prelude::*;
use relm4::{adw, gtk};

use crate::actions::catalog::Id;
use crate::contract::{Area, ItemId, INBOX};
use crate::testing::display::{press, start_application, type_char, wait_for_frames, wait_until};
use crate::testing::fixture::{sample, Fixture};
use crate::testing::widget_inspection::{find_all_descendants_by_type, find_descendant_by_type};
use crate::testing::ComponentTester;
use crate::window::{Init, Msg, Window};

/// The window over the library of `fixture`, on the real core.
struct Shell {
    tester: ComponentTester<Window>,
    window: adw::ApplicationWindow,
    /// The library, to look at what happened to it and to change it from
    /// outside, as another window or the sync would.
    fixture: Rc<Fixture>,
}

fn open(fixture: Fixture, wanted: &str) -> Shell {
    start_application();
    let core = fixture.core();
    let fixture = Rc::new(fixture);
    let tester = ComponentTester::<Window>::launch_keeping(
        Init {
            area: Area::ToRead,
            view: INBOX,
            core,
            settings: None,
        },
        Rc::clone(&fixture),
    );
    let window = tester.widget().clone();
    window.present();
    wait_until("the window", || window.is_mapped());
    crate::testing::display::resize(&window, 1400, 900);
    let shell = Shell {
        tester,
        window,
        fixture,
    };
    wait_until("the sidebar", || shell.titles().iter().any(|t| t == wanted));
    shell
}

fn library() -> Shell {
    open(Fixture::with_library(), sample::KEPT_HERE)
}

impl Shell {
    fn sidebar(&self) -> adw::Sidebar {
        find_descendant_by_type(&self.window).expect("the sidebar")
    }

    /// The rows of the sidebar, in order.
    fn titles(&self) -> Vec<String> {
        let sidebar = self.sidebar();
        (0..)
            .map_while(|at| sidebar.item(at))
            .map(|item| item.title().unwrap_or_default().to_string())
            .collect()
    }

    fn index_of(&self, title: &str) -> u32 {
        self.titles()
            .iter()
            .position(|row| row == title)
            .and_then(|at| u32::try_from(at).ok())
            .unwrap_or_else(|| panic!("no row {title:?} in {:?}", self.titles()))
    }

    /// Who has the keyboard in the window.
    fn keyboard(&self) -> Option<gtk::Widget> {
        GtkWindowExt::focus(&self.window)
    }

    /// The row of the section on screen.
    fn selected(&self) -> Option<String> {
        self.sidebar()
            .selected_item()
            .and_then(|item| item.title())
            .map(|title| title.to_string())
    }

    /// The order of the folders as the sidebar shows it.
    fn folders(&self) -> Vec<String> {
        self.titles()
            .into_iter()
            .filter(|title| {
                ![
                    "Inbox",
                    "Favorites",
                    "Archive",
                    "New Folder…",
                    "Show All Tags",
                    sample::ESSAYS,
                    sample::WEB,
                    sample::GARDEN,
                    sample::UNUSED,
                ]
                .contains(&title.as_str())
            })
            .collect()
    }

    fn act(&self, id: Id) {
        self.tester.send_input(Msg::Action(id));
        self.tester.process_events();
    }

    /// Opens the menu of a row, as a long press does, and closes it again:
    /// the window has been told which folder the actions are for.
    fn menu_of(&self, title: &str) -> Vec<String> {
        let labels = self.open_menu_of(title);
        if let Some(popover) = find_descendant_by_type::<gtk::PopoverMenu>(&self.sidebar()) {
            popover.popdown();
        }
        wait_for_frames(&self.window, 1);
        labels
    }

    /// Opens the menu of a row, as a long press does, and leaves it open.
    fn open_menu_of(&self, title: &str) -> Vec<String> {
        let row = find_all_descendants_by_type::<gtk::ListBoxRow>(&self.window)
            .into_iter()
            .find(|row| {
                find_all_descendants_by_type::<gtk::Label>(row)
                    .iter()
                    .any(|label| label.text() == title)
            })
            .expect("the row");
        let press = row
            .observe_controllers()
            .iter::<gtk::glib::Object>()
            .filter_map(Result::ok)
            .find_map(|controller| controller.downcast::<gtk::GestureLongPress>().ok())
            .expect("a long press");
        press.emit_by_name::<()>("pressed", &[&10.0_f64, &10.0_f64]);
        wait_for_frames(&self.window, 2);
        let popover = find_descendant_by_type::<gtk::PopoverMenu>(&self.sidebar());
        let labels = popover.as_ref().map_or_default(|popover| {
            find_all_descendants_by_type::<gtk::Label>(popover)
                .iter()
                .map(|label| label.text().to_string())
                .collect()
        });
        labels
    }

    /// Chooses a row of the sidebar, as a click does.
    fn choose(&self, title: &str) {
        let at = self.index_of(title);
        self.sidebar().set_selected(at);
        self.sidebar().emit_by_name::<()>("activated", &[&at]);
        wait_until("the list of it", || self.named(title) >= 2);
    }

    /// How many labels say `text`, on screen.
    fn named(&self, text: &str) -> usize {
        find_all_descendants_by_type::<gtk::Label>(&self.window)
            .iter()
            .filter(|label| label.text() == text)
            .count()
    }

    fn dialog(&self) -> adw::AlertDialog {
        wait_until("the dialog", || {
            self.tester.process_events();
            self.window
                .visible_dialog()
                .is_some_and(|dialog| dialog.is::<adw::AlertDialog>())
        });
        self.window
            .visible_dialog()
            .and_downcast::<adw::AlertDialog>()
            .expect("an alert dialog")
    }

    /// Types in the dialog and presses the button that says `button`.
    fn answer(&self, dialog: &adw::AlertDialog, name: &str, button: &str) {
        wait_for_frames(&self.window, 2);
        let entry = find_all_descendants_by_type::<gtk::Text>(dialog)
            .into_iter()
            .next()
            .expect("the name field");
        entry.set_text(name);
        self.tester.process_events();
        find_all_descendants_by_type::<gtk::Button>(dialog)
            .into_iter()
            .find(|candidate| candidate.label().is_some_and(|label| label == button))
            .unwrap_or_else(|| panic!("no button says {button:?}"))
            .emit_clicked();
        self.tester.process_events();
    }

    /// The words of every toast on screen: one that is leaving can still be
    /// there when the next one comes.
    fn toasts(&self) -> Vec<String> {
        find_all_descendants_by_type::<gtk::Label>(&self.window)
            .iter()
            .filter(|label| label.is_mapped() && label.css_classes().iter().any(|c| c == "heading"))
            .map(|label| label.text().to_string())
            .collect()
    }

    /// Waits for a toast that says `text`.
    fn wait_for_toast(&self, text: &str) {
        wait_until(text, || self.toasts().iter().any(|toast| toast == text));
    }

    fn undo_button(&self) -> bool {
        find_all_descendants_by_type::<gtk::Button>(&self.window)
            .iter()
            .any(|button| button.is_mapped() && button.label().is_some_and(|l| l == "Undo"))
    }

    fn enabled(&self, name: &str) -> bool {
        self.window
            .lookup_action(name)
            .is_some_and(|action| action.is_enabled())
    }
}

#[gtk::test]
fn the_menu_of_a_folder_has_what_the_screen_answers_and_nothing_it_does_not() {
    let shell = library();

    let local = shell.menu_of(sample::KEPT_HERE);
    let remote = shell.menu_of(sample::WORK);

    for label in ["Rename Folder…", "Delete Folder"] {
        assert!(local.contains(&label.to_owned()), "{local:?}");
    }
    assert!(remote.contains(&"Delete Folder".to_owned()), "{remote:?}");
    assert!(!remote.contains(&"Rename Folder…".to_owned()), "{remote:?}");
}

#[gtk::test]
fn the_menu_of_a_folder_offers_move_up_and_move_down() {
    let shell = library();

    for title in [sample::KEPT_HERE, sample::WORK] {
        let menu = shell.menu_of(title);
        assert!(menu.contains(&"Move Up".to_owned()), "{title}: {menu:?}");
        assert!(menu.contains(&"Move Down".to_owned()), "{title}: {menu:?}");
    }
}

#[gtk::test]
fn the_row_new_folder_of_an_empty_section_opens_the_dialog_and_the_folder_arrives() {
    let shell = open(Fixture::new(), "New Folder…");
    let at = shell.index_of("New Folder…");

    shell.sidebar().emit_by_name::<()>("activated", &[&at]);
    let dialog = shell.dialog();
    shell.answer(&dialog, "  Reading list ", "Create");

    wait_until("the folder in the sidebar", || {
        shell.titles().iter().any(|title| title == "Reading list")
    });
    // The section on screen does not change: the folder is for later.
    assert_eq!(shell.selected().as_deref(), Some("Inbox"));
    wait_until("the dialog to go", || {
        shell.window.visible_dialog().is_none()
    });
}

#[gtk::test]
fn the_shortcut_of_new_folder_opens_the_same_dialog() {
    let shell = library();

    shell.act(Id::NewFolder);

    let dialog = shell.dialog();
    assert_eq!(dialog.heading().as_deref(), Some("New Folder"));
    shell.answer(&dialog, "", "Cancel");
    wait_until("the dialog to go", || {
        shell.window.visible_dialog().is_none()
    });
}

#[gtk::test]
fn renaming_a_folder_that_is_on_screen_changes_its_row_and_the_header_of_the_list() {
    let shell = library();
    shell.choose(sample::KEPT_HERE);
    shell.menu_of(sample::KEPT_HERE);

    shell.act(Id::RenameFolder);
    let dialog = shell.dialog();
    assert_eq!(dialog.heading().as_deref(), Some("Rename Folder"));
    shell.answer(&dialog, "Garden notes", "Rename");

    wait_until("the new name on the row", || {
        shell.folders() == [sample::WORK, "Garden notes"]
    });
    wait_until("the new name on the list", || {
        shell.named("Garden notes") >= 2
    });
    assert_eq!(shell.named(sample::KEPT_HERE), 0);
    assert_eq!(shell.folders(), [sample::WORK, "Garden notes"]);
}

#[gtk::test]
fn deleting_the_folder_that_is_on_screen_goes_to_inbox_and_undo_brings_it_back() {
    let shell = library();
    shell.choose(sample::KEPT_HERE);
    shell.menu_of(sample::KEPT_HERE);

    shell.act(Id::DeleteFolder);

    wait_until("the folder to go", || {
        !shell
            .titles()
            .iter()
            .any(|title| title == sample::KEPT_HERE)
    });
    assert_eq!(shell.selected().as_deref(), Some("Inbox"));
    shell.wait_for_toast("Folder Kept here deleted");
    assert!(shell.undo_button());

    shell.act(Id::Undo);
    wait_until("the folder back", || {
        shell
            .titles()
            .iter()
            .any(|title| title == sample::KEPT_HERE)
    });
    assert_eq!(shell.folders(), [sample::WORK, sample::KEPT_HERE]);
    // The person is back where they were, with the article that was in it.
    wait_until("the folder on screen again", || {
        shell.selected().as_deref() == Some(sample::KEPT_HERE)
            && shell.named(sample::ONLY_HERE_IN_A_FOLDER) >= 1
    });
}

#[gtk::test]
fn the_menu_acts_on_its_own_folder_and_not_on_the_one_that_is_on_screen() {
    let shell = library();
    shell.choose(sample::WORK);
    shell.menu_of(sample::KEPT_HERE);

    shell.act(Id::DeleteFolder);

    wait_until("Kept here to go", || shell.folders() == [sample::WORK]);
    shell.wait_for_toast("Folder Kept here deleted");
    assert_eq!(shell.selected().as_deref(), Some(sample::WORK));
}

#[gtk::test]
fn move_up_and_move_down_change_the_order_in_the_sidebar_and_stop_at_the_ends() {
    let shell = library();
    shell.menu_of(sample::WORK);
    wait_until("the end of the list is known", || !shell.enabled("move-up"));
    assert!(shell.enabled("move-down"));

    shell.act(Id::MoveDown);

    wait_until("the new order", || {
        shell.folders() == [sample::KEPT_HERE, sample::WORK]
    });
    // Work is last now, so it cannot go further, and Kept here is first.
    wait_until("the room to be known", || {
        shell.enabled("move-up") && !shell.enabled("move-down")
    });
    shell.menu_of(sample::KEPT_HERE);
    wait_until("Kept here to be first", || {
        !shell.enabled("move-up") && shell.enabled("move-down")
    });

    // Ctrl+Z puts it back.
    shell.act(Id::Undo);
    wait_until("the old order", || {
        shell.folders() == [sample::WORK, sample::KEPT_HERE]
    });
}

#[gtk::test]
fn a_folder_renamed_or_deleted_elsewhere_while_the_dialog_is_open_is_followed() {
    let shell = library();
    let kept = shell.fixture.folder(sample::KEPT_HERE).id;
    shell.menu_of(sample::KEPT_HERE);
    shell.act(Id::RenameFolder);
    let _dialog = shell.dialog();

    // Deleted by another window, or by the sync: there is nothing to rename.
    let core = shell.fixture.core();
    shell
        .fixture
        .run(async move { core.delete_folder(kept).await })
        .expect("deleted");

    wait_until("the dialog to go", || {
        shell.window.visible_dialog().is_none()
    });
}

/// The id of the item of an article of the library.
fn article(shell: &Shell, title: &str) -> ItemId {
    shell.fixture.row(title).item.id
}

/// Where the core says the article is.
fn place_of(shell: &Shell, item: ItemId) -> Destination {
    let core = shell.fixture.core();
    shell
        .fixture
        .run(async move { core.move_choices(item).await })
        .expect("the choices")
        .current
}

/// The drag source of the row of the list that says `title`.
fn source_of(shell: &Shell, title: &str) -> gtk::DragSource {
    let row = find_all_descendants_by_type::<gtk::Label>(&shell.window)
        .into_iter()
        .find(|label| label.text() == title)
        .expect("the row of the article");
    let mut at = row.upcast::<gtk::Widget>().parent();
    while let Some(widget) = at {
        let source = widget
            .observe_controllers()
            .iter::<gtk::glib::Object>()
            .filter_map(Result::ok)
            .find_map(|controller| controller.downcast::<gtk::DragSource>().ok());
        if let Some(source) = source {
            return source;
        }
        at = widget.parent();
    }
    panic!("no drag source over {title:?}");
}

/// Drags the row of `title` in the list: what its drag source offers.
fn dragged(shell: &Shell, title: &str) -> gtk::gdk::ContentProvider {
    source_of(shell, title)
        .emit_by_name::<Option<gtk::gdk::ContentProvider>>("prepare", &[&0.0_f64, &0.0_f64])
        .expect("something to drag")
}

/// The drag begins, as GTK says it to the source.
fn begin_drag(source: &gtk::DragSource) {
    source.emit_by_name::<()>("drag-begin", &[&None::<gtk::gdk::Drag>]);
}

/// The widget of a row of the sidebar.
fn sidebar_row(shell: &Shell, title: &str) -> gtk::ListBoxRow {
    find_all_descendants_by_type::<gtk::ListBoxRow>(&shell.sidebar())
        .into_iter()
        .find(|row| {
            find_all_descendants_by_type::<gtk::Label>(row)
                .iter()
                .any(|label| label.text() == title)
        })
        .unwrap_or_else(|| panic!("no widget for the row {title:?}"))
}

fn enter(shell: &Shell, title: &str) -> gtk::gdk::DragAction {
    shell
        .sidebar()
        .emit_by_name::<gtk::gdk::DragAction>("drop-enter", &[&shell.index_of(title)])
}

/// Drops what `provider` holds on the row of the sidebar that says `title`.
fn drop_on(shell: &Shell, provider: &gtk::gdk::ContentProvider, title: &str) -> bool {
    let value = provider.value(gtk::glib::Type::I64).expect("an i64");
    shell.sidebar().emit_by_name::<bool>(
        "drop",
        &[
            &shell.index_of(title),
            &gtk::glib::BoxedValue(value),
            &gtk::gdk::DragAction::MOVE,
        ],
    )
}

#[gtk::test]
fn a_row_of_the_list_dragged_onto_a_folder_moves_the_article_and_says_where_with_undo() {
    let shell = open(Fixture::with_library(), sample::KEPT_HERE);
    wait_until("the list", || shell.named(sample::DOCUMENT) >= 1);
    let provider = dragged(&shell, sample::DOCUMENT);

    assert!(drop_on(&shell, &provider, sample::WORK));

    shell.wait_for_toast("Article moved to Work");
    assert!(shell.undo_button());
    let item = article(&shell, sample::DOCUMENT);
    assert_eq!(
        place_of(&shell, item),
        Destination::Folder(shell.fixture.folder(sample::WORK).id)
    );
}

#[gtk::test]
fn an_article_on_instapaper_dropped_on_a_folder_that_is_only_here_is_refused_in_words() {
    let shell = open(Fixture::with_library(), sample::KEPT_HERE);
    wait_until("the list", || shell.named(sample::PLAIN) >= 1);
    let provider = dragged(&shell, sample::PLAIN);

    assert!(drop_on(&shell, &provider, sample::KEPT_HERE));

    let refusal = crate::core::words::sentence(&lectern_core::facade::FacadeError::Library(
        lectern_core::library::LibraryError::LocalFolder,
    ));
    shell.wait_for_toast(&refusal);
    assert!(!shell.undo_button(), "nothing to undo");
    let item = article(&shell, sample::PLAIN);
    assert_eq!(place_of(&shell, item), Destination::Inbox);
}

/// Puts the keyboard on the row of the list that says `title`, as the arrows
/// of the list do, and returns it.
fn keyboard_on_the_row(shell: &Shell, title: &str) -> gtk::Widget {
    let label = find_all_descendants_by_type::<gtk::Label>(&shell.window)
        .into_iter()
        .find(|label| label.text() == title && label.is_mapped())
        .expect("the row of the article");
    let row = label
        .ancestor(gtk::ListBoxRow::static_type())
        .or_else(|| label.ancestor(gtk::ListView::static_type()))
        .expect("a row");
    assert!(row.grab_focus(), "the row takes the keyboard");
    wait_until("the keyboard on the row", || {
        shell
            .keyboard()
            .is_some_and(|focus| focus == row || focus.is_ancestor(&row))
    });
    row
}

#[gtk::test]
fn the_keyboard_goes_back_to_the_row_after_new_folder_by_the_shortcut_and_esc() {
    let shell = library();
    wait_until("the list", || shell.named(sample::DOCUMENT) >= 1);
    let row = keyboard_on_the_row(&shell, sample::DOCUMENT);

    press(
        gtk::gdk::Key::N,
        gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::SHIFT_MASK,
    );
    let dialog = shell.dialog();
    wait_until("the keyboard in the dialog", || dialog.focus().is_some());
    press(gtk::gdk::Key::Escape, gtk::gdk::ModifierType::empty());

    wait_until("the dialog to go", || {
        shell.window.visible_dialog().is_none()
    });
    wait_until("the keyboard back on the row", || {
        shell
            .keyboard()
            .is_some_and(|focus| focus == row || focus.is_ancestor(&row))
    });
}

#[gtk::test]
fn the_keyboard_goes_back_to_the_row_after_creating_a_folder_with_enter() {
    let shell = library();
    wait_until("the list", || shell.named(sample::DOCUMENT) >= 1);
    let row = keyboard_on_the_row(&shell, sample::DOCUMENT);

    shell.act(Id::NewFolder);
    let dialog = shell.dialog();
    wait_until("the keyboard in the dialog", || dialog.focus().is_some());
    wait_for_frames(&shell.window, 3);
    for typed in "Maps".chars() {
        type_char(typed);
    }
    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());

    wait_until("the folder", || {
        shell.titles().iter().any(|title| title == "Maps")
    });
    wait_until("the dialog to go", || {
        shell.window.visible_dialog().is_none()
    });
    wait_until("the keyboard back on the row", || {
        shell
            .keyboard()
            .is_some_and(|focus| focus == row || focus.is_ancestor(&row))
    });
}

// --- Pictures -----------------------------------------------------------------

/// The dialogs of the folders over the whole window, at each width and in both
/// looks: a new folder with its field empty, with a name, the refusal of a
/// name that is taken (the dialog comes back with the sentence), and Rename.
#[gtk::test]
fn the_dialogs_in_pictures() {
    use crate::testing::display::Look;
    use crate::testing::picture::{self, MEDIUM, NARROW, WIDE};

    let shell = library();
    let window = shell.window.clone();
    for shot in [WIDE, MEDIUM, NARROW] {
        for look in [Look::Light, Look::Dark] {
            // New Folder, empty and typed.
            shell.act(Id::NewFolder);
            let dialog = shell.dialog();
            picture::photograph(&window, shot, look, &format!("folders-new-{}", shot.name));
            let entry = find_all_descendants_by_type::<gtk::Text>(&dialog)
                .into_iter()
                .next()
                .expect("the field");
            entry.set_text("Reading list");
            shell.tester.process_events();
            wait_for_frames(&window, 2);
            picture::photograph(
                &window,
                shot,
                look,
                &format!("folders-new-typed-{}", shot.name),
            );
            // A name that a folder has: the sentence is there at once, and the
            // button waits.
            entry.set_text(sample::WORK);
            shell.tester.process_events();
            wait_until("the sentence", || {
                shell.tester.process_events();
                find_all_descendants_by_type::<gtk::Label>(&dialog)
                    .iter()
                    .any(|label| label.has_css_class("folders-problem") && label.is_visible())
            });
            wait_for_frames(&window, 3);
            picture::photograph(
                &window,
                shot,
                look,
                &format!("folders-new-taken-{}", shot.name),
            );
            let dialog = shell.dialog();
            find_all_descendants_by_type::<gtk::Button>(&dialog)
                .into_iter()
                .find(|button| button.label().is_some_and(|label| label == "Cancel"))
                .expect("Cancel")
                .emit_clicked();
            wait_until("the dialog to go", || {
                shell.tester.process_events();
                shell.window.visible_dialog().is_none()
            });

            // Rename Folder….
            shell.menu_of(sample::KEPT_HERE);
            shell.act(Id::RenameFolder);
            let _dialog = shell.dialog();
            wait_for_frames(&window, 3);
            picture::photograph(
                &window,
                shot,
                look,
                &format!("folders-rename-{}", shot.name),
            );
            let dialog = shell.dialog();
            find_all_descendants_by_type::<gtk::Button>(&dialog)
                .into_iter()
                .find(|button| button.label().is_some_and(|label| label == "Cancel"))
                .expect("Cancel")
                .emit_clicked();
            wait_until("the dialog to go", || {
                shell.tester.process_events();
                shell.window.visible_dialog().is_none()
            });
        }
    }
    Look::Light.apply();
}

#[gtk::test]
fn dragging_an_article_on_instapaper_dims_the_folder_that_refuses_it_and_outlines_the_one_that_takes_it(
) {
    let shell = open(Fixture::with_library(), sample::KEPT_HERE);
    wait_until("the list", || shell.named(sample::PLAIN) >= 1);
    let source = source_of(&shell, sample::PLAIN);

    // Until the core has said, nothing is dimmed.
    assert!(!sidebar_row(&shell, sample::KEPT_HERE).has_css_class("sections-refuses"));

    begin_drag(&source);

    wait_until("Kept here to be dimmed", || {
        shell.tester.process_events();
        sidebar_row(&shell, sample::KEPT_HERE).has_css_class("sections-refuses")
    });
    for title in [
        sample::WORK,
        "Inbox",
        "Archive",
        "Favorites",
        sample::ESSAYS,
    ] {
        assert!(
            !sidebar_row(&shell, title).has_css_class("sections-refuses"),
            "{title}"
        );
    }
    // The pointer says so too, and the one that takes it is outlined.
    assert_eq!(
        enter(&shell, sample::KEPT_HERE),
        gtk::gdk::DragAction::empty()
    );
    assert!(!sidebar_row(&shell, sample::KEPT_HERE).has_css_class("sections-drop-here"));
    assert_eq!(enter(&shell, sample::WORK), gtk::gdk::DragAction::MOVE);
    assert!(sidebar_row(&shell, sample::WORK).has_css_class("sections-drop-here"));
    // Even a drop that the pointer was not asked about is refused there.
    let provider = dragged(&shell, sample::PLAIN);
    assert!(!drop_on(&shell, &provider, sample::KEPT_HERE));
    assert_eq!(
        place_of(&shell, article(&shell, sample::PLAIN)),
        Destination::Inbox
    );

    // The drag ends: everything is as it was.
    source.emit_by_name::<()>("drag-end", &[&None::<gtk::gdk::Drag>, &false]);
    wait_until("the rows to be as they were", || {
        shell.tester.process_events();
        !sidebar_row(&shell, sample::KEPT_HERE).has_css_class("sections-refuses")
    });
    assert!(!sidebar_row(&shell, sample::WORK).has_css_class("sections-drop-here"));
    assert_eq!(
        enter(&shell, sample::KEPT_HERE),
        gtk::gdk::DragAction::MOVE,
        "nobody is asked to refuse when nothing is dragged: the core has the last word"
    );
}

#[gtk::test]
fn an_article_only_in_lectern_dims_nothing_and_a_cancelled_drag_puts_everything_back() {
    let shell = open(Fixture::with_library(), sample::KEPT_HERE);
    wait_until("the list", || shell.named(sample::DOCUMENT) >= 1);
    let source = source_of(&shell, sample::DOCUMENT);

    begin_drag(&source);
    crate::testing::display::run_for(std::time::Duration::from_millis(150));
    for title in [sample::WORK, sample::KEPT_HERE, "Inbox"] {
        assert!(
            !sidebar_row(&shell, title).has_css_class("sections-refuses"),
            "{title}"
        );
    }

    // A drag that is cancelled says so as well.
    source.emit_by_name::<bool>(
        "drag-cancel",
        &[
            &None::<gtk::gdk::Drag>,
            &gtk::gdk::DragCancelReason::UserCancelled,
        ],
    );
    let instapaper = source_of(&shell, sample::PLAIN);
    begin_drag(&instapaper);
    wait_until("Kept here to be dimmed", || {
        shell.tester.process_events();
        sidebar_row(&shell, sample::KEPT_HERE).has_css_class("sections-refuses")
    });
    instapaper.emit_by_name::<bool>(
        "drag-cancel",
        &[
            &None::<gtk::gdk::Drag>,
            &gtk::gdk::DragCancelReason::UserCancelled,
        ],
    );
    wait_until("the rows to be as they were", || {
        shell.tester.process_events();
        !sidebar_row(&shell, sample::KEPT_HERE).has_css_class("sections-refuses")
    });
}

/// What the sidebar shows of a drag: the rows that are dimmed or outlined.
fn marked(shell: &Shell) -> usize {
    find_all_descendants_by_type::<gtk::ListBoxRow>(&shell.sidebar())
        .iter()
        .filter(|row| {
            row.has_css_class("sections-refuses") || row.has_css_class("sections-drop-here")
        })
        .count()
}

#[gtk::test]
fn the_sidebar_is_as_it_was_when_the_article_leaves_the_list_in_the_middle_of_its_drag() {
    let shell = library();
    wait_until("the list", || shell.named(sample::PLAIN) >= 1);
    let source = source_of(&shell, sample::PLAIN);
    let row = source.widget().expect("the row");
    begin_drag(&source);
    wait_until("Kept here to be dimmed", || marked(&shell) == 1);

    // The sync takes it away, and its row with it: then the drag ends.
    let (core, item) = (shell.fixture.core(), article(&shell, sample::PLAIN));
    shell
        .fixture
        .run(async move { core.delete(item).await })
        .expect("deleted");
    wait_until("the row to go", || shell.named(sample::PLAIN) == 0);
    // Its widget may show another article next, which nobody drags.
    wait_until("the widget to be as new", || {
        !row.has_css_class("list-dragged")
    });
    source.emit_by_name::<()>("drag-end", &[&None::<gtk::gdk::Drag>, &false]);

    wait_until("nothing to be dimmed", || marked(&shell) == 0);
}

#[gtk::test]
fn the_rows_that_are_made_again_in_the_middle_of_a_drag_are_dimmed_too() {
    let shell = library();
    crate::testing::display::draw_content(&shell.window, false);
    wait_until("the list", || shell.named(sample::PLAIN) >= 1);
    let source = source_of(&shell, sample::PLAIN);
    begin_drag(&source);
    wait_until("Kept here to be dimmed", || marked(&shell) == 1);

    let (work, kept) = (
        shell.fixture.folder(sample::WORK).id,
        shell.fixture.folder(sample::KEPT_HERE).id,
    );
    let core = shell.fixture.core();
    shell
        .fixture
        .run(async move { core.reorder_folders(vec![kept, work]).await })
        .expect("another order");
    wait_until("the new order", || {
        shell.folders() == [sample::KEPT_HERE, sample::WORK]
    });

    wait_until("Kept here to be dimmed where it is now", || {
        sidebar_row(&shell, sample::KEPT_HERE).has_css_class("sections-refuses")
    });
    assert!(!sidebar_row(&shell, sample::WORK).has_css_class("sections-refuses"));
    source.emit_by_name::<()>("drag-end", &[&None::<gtk::gdk::Drag>, &false]);
    wait_until("nothing to be dimmed", || marked(&shell) == 0);
}

#[gtk::test]
fn the_row_that_is_dragged_is_dimmed_in_the_list_until_the_drag_ends() {
    let shell = library();
    wait_until("the list", || shell.named(sample::PLAIN) >= 1);
    let source = source_of(&shell, sample::PLAIN);
    let row = source.widget().expect("the row");
    let dimmed = || {
        find_all_descendants_by_type::<gtk::Box>(&shell.window)
            .iter()
            .filter(|row| row.has_css_class("list-dragged"))
            .count()
    };
    assert_eq!(dimmed(), 0);

    begin_drag(&source);
    assert!(row.has_css_class("list-dragged"));
    assert_eq!(dimmed(), 1, "and no other");

    source.emit_by_name::<()>("drag-end", &[&None::<gtk::gdk::Drag>, &true]);
    assert_eq!(dimmed(), 0);
}

#[gtk::test]
fn two_moves_in_a_row_with_the_menu_key_and_the_keyboard_stays_on_the_folder() {
    let shell = library();
    crate::testing::display::draw_content(&shell.window, false);
    let core = shell.fixture.core();
    let name = lectern_core::facade::input::Name::new("Third").expect("a name");
    shell
        .fixture
        .run(async move { core.create_folder(name).await })
        .expect("a third folder");
    wait_until("the third folder", || shell.folders().len() == 3);
    let on_work = || {
        shell.keyboard().is_some_and(|focus| {
            focus == *sidebar_row(&shell, sample::WORK).upcast_ref::<gtk::Widget>()
        })
    };
    sidebar_row(&shell, "Inbox").grab_focus();
    for _ in 0..3 {
        press(gtk::gdk::Key::Down, gtk::gdk::ModifierType::empty());
    }
    wait_until("the keyboard on Work", on_work);

    for order in [
        [sample::KEPT_HERE, sample::WORK, "Third"],
        [sample::KEPT_HERE, "Third", sample::WORK],
    ] {
        press(gtk::gdk::Key::Menu, gtk::gdk::ModifierType::empty());
        let menu = || {
            find_all_descendants_by_type::<gtk::PopoverMenu>(&shell.sidebar())
                .into_iter()
                .find(gtk::prelude::WidgetExt::is_visible)
        };
        wait_until("the menu", || menu().is_some());
        let mut entry = find_all_descendants_by_type::<gtk::Label>(&menu().expect("the menu"))
            .into_iter()
            .find(|label| label.text() == "Move Down")
            .expect("Move Down")
            .upcast::<gtk::Widget>();
        while entry.type_().name() != "GtkModelButton" {
            entry = entry.parent().expect("the button of the entry");
        }
        wait_until("Move Down to be sensitive", || entry.is_sensitive());
        entry.emit_by_name::<()>("clicked", &[]);
        wait_until("the new order", || shell.folders() == order);
        wait_until("the keyboard on Work again", on_work);
    }
    wait_until("the end to be known", || {
        shell.enabled("move-up") && !shell.enabled("move-down")
    });
}

/// Whether the widget has something to draw yet (see `sections/pictures.rs`).
fn draws(widget: &impl IsA<gtk::Widget>) -> bool {
    let paintable = gtk::WidgetPaintable::new(Some(widget));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(
        &snapshot,
        f64::from(widget.width()),
        f64::from(widget.height()),
    );
    widget.width() > 0 && snapshot.to_node().is_some()
}

/// The drag that dims and the menu of a folder, in `_build/pictures/`, beside
/// the approved `shell-folder-drag-light.png`, `shell-folder-local-light.png`
/// and `shell-folder-instapaper-dark.png`.
#[gtk::test]
fn the_drag_and_the_menu_of_a_folder_in_pictures() {
    use crate::testing::display::Look;
    use crate::testing::picture::{self, WIDE};

    let shell = open(Fixture::with_library(), sample::KEPT_HERE);
    wait_until("the list", || shell.named(sample::PLAIN) >= 1);
    let window = shell.window.clone();

    // The menu of a folder of Lectern and of one of Instapaper.
    for look in [Look::Light, Look::Dark] {
        look.apply();
        for (title, name) in [
            (sample::KEPT_HERE, "folders-menu-local"),
            (sample::WORK, "folders-menu-instapaper"),
        ] {
            shell.open_menu_of(title);
            let open_popover = || {
                find_all_descendants_by_type::<gtk::PopoverMenu>(&window)
                    .into_iter()
                    .find(|popover| popover.is_visible() && draws(popover))
            };
            wait_until("the menu to be drawn", || {
                shell.tester.process_events();
                open_popover().is_some()
            });
            let popover = open_popover().expect("the menu is open");
            wait_for_frames(&popover, 2);
            picture::save(&popover, &format!("{name}-{}", look.name()));
            popover.popdown();
            wait_for_frames(&window, 2);
        }
    }

    // The drag of an article of Instapaper: Kept here is dimmed, Work is
    // outlined under the pointer.
    for look in [Look::Light, Look::Dark] {
        look.apply();
        let source = source_of(&shell, sample::PLAIN);
        begin_drag(&source);
        wait_until("Kept here to be dimmed", || {
            shell.tester.process_events();
            sidebar_row(&shell, sample::KEPT_HERE).has_css_class("sections-refuses")
        });
        enter(&shell, sample::WORK);
        wait_for_frames(&window, 3);
        picture::photograph(&window, WIDE, look, "folders-drag");
        source.emit_by_name::<()>("drag-end", &[&None::<gtk::gdk::Drag>, &false]);
        wait_until("nothing to be dimmed", || {
            shell.tester.process_events();
            !sidebar_row(&shell, sample::KEPT_HERE).has_css_class("sections-refuses")
        });
    }
    Look::Light.apply();
}
