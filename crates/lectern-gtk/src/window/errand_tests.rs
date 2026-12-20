// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the window does for the screens across two of them: the article that is
//! selected in another section, and the toasts while Preferences is open.

use lectern_core::facade::undo::UndoKind;
use relm4::{adw, gtk};

use super::tests::{open, open_scripted, window_of};
use super::*;
use crate::contract::{Destination, FolderId, ItemId, INBOX};
use crate::testing::display::{resize, start_application, wait_until};
use crate::testing::fixture::Fixture;
use crate::testing::widget_inspection::find_all_descendants_by_type;
use crate::testing::ComponentTester;

fn button(root: &impl IsA<gtk::Widget>, label: &str) -> Option<gtk::Button> {
    find_all_descendants_by_type::<gtk::Button>(root)
        .into_iter()
        .find(|button| button.label().as_deref() == Some(label) && button.is_mapped())
}

fn says(root: &impl IsA<gtk::Widget>, text: &str) -> bool {
    find_all_descendants_by_type::<gtk::Label>(root)
        .iter()
        .any(|label| label.is_mapped() && label.text() == text)
}

fn selected(shell: &ComponentTester<Window>) -> Option<ItemId> {
    shell.model().list.model().selected()
}

fn chosen(view: View, name: &str) -> Msg {
    Msg::Sections(sections::Output::ViewChosen {
        view,
        name: name.to_owned(),
    })
}

/// The dialog of Preferences, open.
fn open_preferences(shell: &ComponentTester<Window>) -> adw::PreferencesDialog {
    shell.send_input(Msg::Action(Id::Preferences));
    let dialog = shell.model().preferences.widget().clone();
    wait_until("the dialog", || {
        shell.process_events();
        dialog.is_mapped()
    });
    dialog
}

#[gtk::test]
fn an_article_of_another_section_is_selected_after_the_section_shows() {
    let shell = open();

    shell.send_input(Msg::GoTo {
        view: View::Archive,
        item: ItemId(9),
    });
    wait_until("the archive", || {
        shell.process_events();
        shell.model().view == View::Archive
    });
    shell.process_events();
    assert_eq!(selected(&shell), Some(ItemId(9)));

    // In the section that is on screen there is nothing to wait for.
    shell.send_input(Msg::GoTo {
        view: View::Archive,
        item: ItemId(4),
    });
    wait_until("the other article", || {
        shell.process_events();
        selected(&shell) == Some(ItemId(4))
    });
}

#[gtk::test]
fn a_section_that_the_person_chooses_is_not_the_one_an_errand_waits_for() {
    let shell = open();
    shell.send_input(Msg::GoTo {
        view: View::Archive,
        item: ItemId(9),
    });
    shell.send_input(chosen(View::Liked, "Favorites"));
    shell.process_events();
    wait_until("what the sections answered", || {
        shell.process_events();
        shell.model().view == View::Archive
    });

    shell.process_events();
    assert_eq!(
        selected(&shell),
        Some(ItemId(9)),
        "it waited for its own section"
    );
}

#[gtk::test]
fn an_errand_ends_when_the_person_went_elsewhere_before_its_section_came() {
    let shell = open();
    shell.send_input(Msg::GoTo {
        view: View::Archive,
        item: ItemId(9),
    });
    shell.send_input(Msg::Sections(sections::Output::GaveUp));

    // The section comes later, by hand: nothing of the old errand acts there.
    shell.send_input(chosen(View::Archive, "Archive"));
    wait_until("the archive", || {
        shell.process_events();
        shell.model().view == View::Archive
    });
    shell.process_events();

    assert_eq!(selected(&shell), None);
}

#[gtk::test]
fn an_errand_closes_the_pane_that_would_cover_the_article() {
    let shell = open();
    let window = window_of(&shell);
    let split = shell.model().layouts.outer_split.clone();
    resize(&window, 1024, 768);
    split.set_show_sidebar(true);

    shell.send_input(Msg::GoTo {
        view: View::Archive,
        item: ItemId(9),
    });
    wait_until("the archive", || {
        shell.process_events();
        shell.model().view == View::Archive
    });

    assert!(!split.shows_sidebar());
}

#[gtk::test]
fn undoing_selects_the_article_that_came_back_and_not_the_one_that_took_its_place() {
    let (shell, script) = open_scripted(Fixture::new());
    *script.undone_item.lock().expect("a lock") = Some(ItemId(5));
    // 5 was archived, the list moved on to 4, and the toast came after that.
    shell.send_input(Msg::List(list::Output::Selected(Some(OpenItem {
        id: ItemId(4),
        archived: false,
        liked: false,
    }))));
    let id = script.entry(UndoKind::Move(Destination::Archive));
    shell.send_input(Msg::Notice(Notice::with_undo("Article archived", id)));
    shell.process_events();

    shell.send_input(Msg::Undo(Some(id)));

    wait_until("the article that came back", || {
        shell.process_events();
        selected(&shell) == Some(ItemId(5))
    });
}

#[gtk::test]
fn an_article_is_shown_in_to_read_also_from_another_area() {
    let shell = open();
    shell.send_input(Msg::Sections(sections::Output::AreaChosen(Area::Discover)));
    shell.process_events();
    let page = || {
        let (_, page) = shell.model().list.model().heading();
        page.map(|name| name.to_string())
    };
    assert_eq!(page().as_deref(), Some("coming"));

    shell.send_input(Msg::GoTo {
        view: INBOX,
        item: ItemId(3),
    });

    wait_until("the article", || {
        shell.process_events();
        selected(&shell) == Some(ItemId(3))
    });
    assert_eq!(shell.model().area, Area::ToRead);
    assert_ne!(page().as_deref(), Some("coming"));
}

#[gtk::test]
fn a_toast_said_while_preferences_is_open_is_in_the_dialog_and_its_undo_works() {
    let (shell, script) = open_scripted(Fixture::new());
    let window = window_of(&shell);
    resize(&window, 1024, 768);
    let dialog = open_preferences(&shell);
    let id = script.entry(UndoKind::Disconnect);

    shell.send_input(Msg::Notice(Notice::disconnected("Disconnected", id)));
    wait_until("the toast in the dialog", || {
        button(&dialog, "Undo").is_some()
    });
    shell.send_input(chosen(View::Liked, "Favorites"));
    shell.process_events();
    button(&dialog, "Undo").expect("Undo").emit_clicked();

    // The window forgets where the action happened when the answer arrives.
    wait_until("the answer of the undo", || {
        shell.process_events();
        script.undone.lock().expect("a lock").contains(&id) && shell.model().whereabouts.is_empty()
    });
    shell.process_events();
    assert_eq!(
        shell.model().view,
        View::Liked,
        "the person stays where they are"
    );
}

#[gtk::test]
fn a_toast_of_the_dialog_closes_with_it_and_a_disconnect_ends_there() {
    let (shell, script) = open_scripted(Fixture::new());
    let window = window_of(&shell);
    resize(&window, 1024, 768);
    let dialog = open_preferences(&shell);
    let id = script.entry(UndoKind::Disconnect);
    shell.send_input(Msg::Notice(Notice::disconnected("Disconnected", id)));
    wait_until("the toast in the dialog", || says(&dialog, "Disconnected"));
    assert!(script.finished.lock().expect("a lock").is_empty());

    dialog.close();

    wait_until("the disconnect to finish", || {
        shell.process_events();
        script.finished.lock().expect("a lock").contains(&id)
    });
    // And the next one is the window's again.
    shell.send_input(Msg::Notice(Notice::plain("Back in the window")));
    wait_until("the toast in the window", || {
        says(&shell.model().toasts, "Back in the window")
    });
}

#[gtk::test]
fn a_connection_that_begins_closes_the_toast_of_the_disconnect() {
    let (shell, script) = open_scripted(Fixture::new());
    let id = script.entry(UndoKind::Disconnect);
    shell.send_input(Msg::Notice(Notice::disconnected("Disconnected", id)));
    shell.process_events();
    assert!(shell.model().showing.is_some());

    script.forget(id);
    shell.send_input(Msg::Core(Event::UndoGone(id)));

    wait_until("the toast to close", || {
        shell.process_events();
        shell.model().showing.is_none()
    });
    assert!(script.finished.lock().expect("a lock").contains(&id));
}

#[gtk::test]
fn a_connection_that_failed_says_so_until_the_person_closes_it() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1024, 768);

    shell.send_input(Msg::Notice(Notice::with_try_again("You’re offline")));

    wait_until("the button", || button(&window, "Try Again").is_some());
    let timeout = shell
        .model()
        .showing
        .as_ref()
        .map(|showing| showing.toast.timeout());
    assert_eq!(timeout, Some(0));
}

#[gtk::test]
fn the_folders_hear_which_folder_their_menu_is_about() {
    let shell = open();
    let target = || shell.model().folders.model().target();

    shell.send_input(Msg::Sections(sections::Output::MenuOpened(View::Folder(
        FolderId(7),
    ))));
    shell.process_events();
    assert_eq!(target(), Some(FolderId(7)));

    shell.send_input(Msg::Sections(sections::Output::MenuOpened(INBOX)));
    shell.process_events();
    assert_eq!(target(), None);
}

#[gtk::test]
fn a_window_that_opens_again_in_the_archive_says_so_over_the_list() {
    start_application();
    let fixture = Fixture::new();
    let shell = ComponentTester::<Window>::launch_keeping(
        Init {
            area: Area::ToRead,
            view: View::Archive,
            core: fixture.core(),
            settings: None,
        },
        fixture,
    );

    assert_eq!(shell.model().list.model().heading().0, "Archive");
}

#[gtk::test]
fn a_toast_that_stays_closes_with_the_dialog_that_it_is_in() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1024, 768);
    let dialog = open_preferences(&shell);
    shell.send_input(Msg::Notice(Notice::with_try_again("You’re offline")));
    wait_until("the button", || button(&dialog, "Try Again").is_some());

    dialog.close();

    wait_until("the toast to close", || {
        shell.process_events();
        shell.model().showing.is_none()
    });
}

#[gtk::test]
fn a_folder_that_has_another_name_changes_the_title_and_keeps_the_selection() {
    let shell = open();
    shell.send_input(chosen(View::Folder(FolderId(7)), "Work"));
    shell.send_input(Msg::GoTo {
        view: View::Folder(FolderId(7)),
        item: ItemId(9),
    });
    wait_until("the article", || {
        shell.process_events();
        selected(&shell) == Some(ItemId(9))
    });

    shell.send_input(Msg::Sections(sections::Output::Renamed("Job".to_owned())));

    shell.process_events();
    assert_eq!(shell.model().list.model().heading().0, "Job");
    assert_eq!(selected(&shell), Some(ItemId(9)));
}

#[gtk::test]
fn the_place_of_an_undo_is_kept_when_the_core_says_that_its_entry_left_the_list() {
    // The core publishes `UndoGone` when an undo begins, before its answer.
    let (shell, script) = open_scripted(Fixture::new());
    shell.send_input(chosen(View::Liked, "Favorites"));
    shell.process_events();
    let id = script.entry(UndoKind::Move(Destination::Archive));
    shell.send_input(Msg::Notice(Notice::with_undo("Article archived", id)));
    shell.send_input(chosen(INBOX, "Inbox"));
    shell.process_events();

    shell.send_input(Msg::Core(Event::UndoGone(id)));
    shell.send_input(Msg::Undo(Some(id)));

    wait_until("the section where it happened", || {
        shell.process_events();
        shell.model().view == View::Liked
    });
}

#[gtk::test]
fn a_connection_that_begins_closes_what_the_last_one_said() {
    let shell = open();
    let window = window_of(&shell);
    shell.send_input(Msg::Notice(Notice::with_try_again("You’re offline")));
    wait_until("the button", || button(&window, "Try Again").is_some());

    shell.send_input(Msg::Preferences(preferences::Output::Connecting));

    wait_until("the toast to go", || button(&window, "Try Again").is_none());
}
