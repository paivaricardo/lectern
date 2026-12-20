// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a person sees and does in the shell, one rule per test: the pages of
//! the narrow arrangement, the sections pane over the list, the toasts and
//! their Undo, the dialogs, what the window remembers. A test here fails when
//! the rule it names is broken (each was broken once to check).

use std::time::{Duration, Instant};

use gtk::gio::prelude::ActionGroupExt;
use lectern_core::facade::input::Destination;
use lectern_core::facade::notice::Notice as SyncNotice;
use lectern_core::facade::undo::UndoKind;
use lectern_core::facade::Event;
use relm4::{adw, gtk};

use super::restore::{self, Restore};
use super::tests::{open, open_scripted, window_of};
use super::*;
use crate::contract::{FolderId, ItemId, INBOX};
use crate::testing::display::{resize, settle, start_application, wait_for_frames, wait_until};
use crate::testing::fixture::Fixture;
use crate::testing::widget_inspection::find_all_descendants_by_type;
use crate::testing::ComponentTester;

fn item(id: i64) -> OpenItem {
    OpenItem {
        id: ItemId(id),
        archived: false,
        liked: false,
    }
}

fn buttons_in(window: &adw::ApplicationWindow) -> Vec<gtk::Button> {
    find_all_descendants_by_type(window)
}

fn toast_labels(window: &adw::ApplicationWindow) -> Vec<String> {
    find_all_descendants_by_type::<gtk::Label>(window)
        .iter()
        .filter(|label| label.is_mapped())
        .map(|label| label.text().to_string())
        .collect()
}

fn layouts_of_shell(shell: &ComponentTester<Window>) -> Layouts {
    shell.model().layouts.clone()
}

// --- The pages of the narrow arrangement ------------------------------------

#[gtk::test]
fn choosing_a_section_when_narrow_shows_the_list() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);
    shell.send_input(Msg::ShowPage(Page::Sections));
    shell.process_events();
    assert_eq!(shell.model().page, Page::Sections);

    shell.send_input(Msg::Sections(sections::Output::ViewChosen {
        view: View::Liked,
        name: "Favorites".to_owned(),
    }));
    shell.process_events();

    assert_eq!(shell.model().page, Page::List);
    assert_eq!(shell.model().view, View::Liked);
}

#[gtk::test]
fn activating_an_article_when_narrow_shows_the_reader_and_when_wide_changes_nothing() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);
    shell.send_input(Msg::List(list::Output::Selected(Some(item(3)))));
    shell.send_input(Msg::ShowPage(Page::List));
    shell.process_events();
    assert_eq!(shell.model().page, Page::List);

    shell.send_input(Msg::List(list::Output::Activated(ItemId(3))));
    shell.process_events();
    assert_eq!(shell.model().page, Page::Reader);

    // Wide: the list and the reader are side by side, and there is no page.
    resize(&window, 1400, 900);
    let wide = layouts_of_shell(&shell).page();
    shell.send_input(Msg::List(list::Output::Activated(ItemId(3))));
    shell.process_events();
    assert_eq!(layouts_of_shell(&shell).page(), wide);
}

#[gtk::test]
fn narrowing_with_an_article_open_lands_on_the_reader() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    shell.send_input(Msg::List(list::Output::Selected(Some(item(3)))));
    shell.process_events();

    resize(&window, 400, 800);

    assert_eq!(shell.model().layout, Layout::Pages);
    assert_eq!(shell.model().page, Page::Reader);

    // And with nothing open, on the list.
    shell.send_input(Msg::List(list::Output::Selected(None)));
    shell.process_events();
    resize(&window, 1400, 900);
    resize(&window, 400, 800);
    assert_eq!(shell.model().page, Page::List);
}

#[gtk::test]
fn two_backs_in_a_row_go_back_two_pages() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);
    shell.send_input(Msg::ShowPage(Page::Reader));
    shell.process_events();
    assert_eq!(shell.model().page, Page::Reader);

    // Both are in the queue before either is handled: the window reads the
    // page where it is now, not where it was when the first was sent.
    shell.send_input(Msg::Action(Id::Back));
    shell.send_input(Msg::Action(Id::Back));
    shell.process_events();

    assert_eq!(shell.model().page, Page::Sections);
}

#[gtk::test]
fn back_does_nothing_when_the_panes_are_side_by_side() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);

    shell.send_input(Msg::Action(Id::Back));
    shell.process_events();

    assert_eq!(layouts_of_shell(&shell).layout(), Layout::Split);
    assert!(layouts_of_shell(&shell).outer_split.shows_sidebar());
}

// --- The sections pane ------------------------------------------------------

#[gtk::test]
fn entering_a_section_closes_the_pane_that_lies_over_the_list_and_only_that_one() {
    let shell = open();
    let window = window_of(&shell);
    let split = layouts_of_shell(&shell).outer_split;
    let chosen = || {
        Msg::Sections(sections::Output::ViewChosen {
            view: View::Archive,
            name: "Archive".to_owned(),
        })
    };

    // Medium: the pane is an overlay, opened by the person, and it closes.
    resize(&window, 1024, 768);
    assert!(split.is_collapsed());
    split.set_show_sidebar(true);
    // The arrows choose a section at each step: the person is still walking.
    shell.send_input(chosen());
    shell.process_events();
    assert!(split.shows_sidebar(), "the arrows do not close it");
    shell.send_input(Msg::Sections(sections::Output::Entered));
    shell.process_events();
    assert!(!split.shows_sidebar());

    // Wide: the pane is part of the window, and it stays.
    resize(&window, 1400, 900);
    split.set_show_sidebar(true);
    shell.send_input(chosen());
    shell.send_input(Msg::Sections(sections::Output::Entered));
    shell.process_events();
    assert!(split.shows_sidebar());

    // Narrow: the section on screen says nothing but that it was entered.
    resize(&window, 400, 800);
    let layouts = layouts_of_shell(&shell);
    layouts.show_page(Page::Sections);
    shell.send_input(Msg::Sections(sections::Output::Entered));
    shell.process_events();
    assert_eq!(layouts.page(), Page::List);
}

#[gtk::test]
fn the_sections_key_when_narrow_goes_to_the_sections_and_does_not_hide_them_when_wide() {
    let shell = open();
    let window = window_of(&shell);
    let split = layouts_of_shell(&shell).outer_split;
    resize(&window, 400, 800);
    assert_eq!(shell.model().page, Page::List);

    ActionGroupExt::activate_action(&window, "toggle-sidebar", None);
    shell.process_events();
    assert_eq!(shell.model().page, Page::Sections);
    ActionGroupExt::activate_action(&window, "toggle-sidebar", None);
    shell.process_events();
    assert_eq!(shell.model().page, Page::List);

    // Widening finds the pane where it was: shown.
    resize(&window, 1400, 900);
    assert!(split.shows_sidebar());
}

#[gtk::test]
fn the_list_is_never_wider_than_400_nor_the_sections_wider_than_296() {
    let shell = open();
    let window = window_of(&shell);

    resize(&window, 2000, 900);

    assert_eq!(shell.model().list.widget().width(), 400);
    assert_eq!(shell.model().sections.widget().width(), 296);
}

#[gtk::test]
fn the_panes_hear_that_the_arrangement_changed() {
    let shell = open();
    let window = window_of(&shell);

    resize(&window, 400, 800);

    {
        let model = shell.model();
        assert_eq!(model.sections.model().layout(), Layout::Pages);
        assert_eq!(model.list.model().layout(), Layout::Pages);
        assert_eq!(model.reader.model().layout(), Layout::Pages);
    }
    resize(&window, 1400, 900);
    let model = shell.model();
    assert_eq!(model.sections.model().layout(), Layout::Split);
    assert_eq!(model.list.model().layout(), Layout::Split);
    assert_eq!(model.reader.model().layout(), Layout::Split);
}

#[gtk::test]
fn the_article_that_left_is_no_longer_selected_in_the_list() {
    let shell = open();
    shell.model().list.emit(list::Input::Select(ItemId(4)));
    shell.process_events();
    assert_eq!(shell.model().list.model().selected(), Some(ItemId(4)));

    shell.send_input(Msg::Reader(reader::Output::Actions(actions::Output::Left(
        ItemId(4),
    ))));
    shell.process_events();

    assert_eq!(shell.model().list.model().selected(), None);
}

// --- The actions, their owners and their dialogs ---------------------------

#[gtk::test]
fn sync_now_reaches_the_core_through_the_status() {
    let (shell, script) = open_scripted(Fixture::new());

    shell.send_input(Msg::Action(Id::SyncNow));

    wait_until("the core to be asked", || {
        *script.syncs.lock().expect("a lock") == 1
    });
}

#[gtk::test]
fn preferences_and_the_folders_are_presented_by_the_window() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);

    shell.send_input(Msg::Action(Id::Preferences));
    let preferences = shell.model().preferences.widget().clone();
    wait_until("the preferences", || preferences.is_mapped());
    preferences.force_close();
    wait_until("the preferences to close", || !preferences.is_mapped());

    // Connect Instapaper… is the preferences' too, at Accounts.
    shell.send_input(Msg::Action(Id::ConnectInstapaper));
    wait_until("the preferences again", || preferences.is_mapped());
    preferences.force_close();
    wait_until("the preferences to close", || !preferences.is_mapped());

    shell.send_input(Msg::Action(Id::NewFolder));
    let folders = shell.model().folders.widget().clone();
    wait_until("the folders", || folders.is_mapped());
    folders.force_close();
}

#[gtk::test]
fn with_three_pages_an_action_that_opens_something_goes_to_the_page_of_that_pane() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);
    shell.send_input(Msg::List(list::Output::Selected(Some(item(3)))));
    shell.process_events();

    for (id, page) in [
        (Id::Search, Page::List),
        (Id::SaveArticle, Page::List),
        (Id::MainMenu, Page::List),
        (Id::EditTags, Page::Reader),
        (Id::MoveToFolder, Page::Reader),
        (Id::MoreActions, Page::Reader),
    ] {
        shell.send_input(Msg::ShowPage(Page::Sections));
        shell.process_events();
        shell.send_input(Msg::Action(id));
        shell.process_events();
        assert_eq!(shell.model().page, page, "{id:?}");
    }
    // An action that opens nothing stays where it is.
    shell.send_input(Msg::ShowPage(Page::Sections));
    shell.send_input(Msg::Action(Id::SyncNow));
    shell.process_events();
    assert_eq!(shell.model().page, Page::Sections);
}

#[gtk::test]
fn the_archive_button_says_move_to_inbox_on_an_archived_article() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let archive = || {
        buttons_in(&window)
            .into_iter()
            .find(|button| button.action_name().as_deref() == Some("win.archive"))
            .expect("the Archive button")
    };

    shell.send_input(Msg::List(list::Output::Selected(Some(item(3)))));
    shell.process_events();
    wait_for_frames(&window, 1);
    let before = archive().tooltip_markup().unwrap_or_default().to_string();
    let icon_before = archive().icon_name();

    shell.send_input(Msg::List(list::Output::Updated(OpenItem {
        archived: true,
        ..item(3)
    })));
    shell.process_events();
    wait_for_frames(&window, 1);
    let after = archive().tooltip_markup().unwrap_or_default().to_string();

    assert_ne!(
        icon_before,
        archive().icon_name(),
        "the icon follows the state"
    );
    assert!(before.contains("Archive"), "{before}");
    assert!(after.contains("Move to Inbox"), "{after}");
    assert_ne!(before, after);
}

#[gtk::test]
fn a_button_with_only_an_icon_has_an_accessible_name() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    shell.send_input(Msg::List(list::Output::Selected(Some(item(3)))));
    shell.process_events();
    wait_for_frames(&window, 1);

    let mut without = Vec::new();
    for button in buttons_in(&window) {
        // The title buttons of the window are the toolkit's, and it names them;
        // the close button of a search bar is hidden unless the bar asks for it.
        let decoration = button
            .ancestor(gtk::WindowControls::static_type())
            .is_some()
            || !WidgetExt::is_visible(&button);
        let icon_only = button.icon_name().is_some() && button.label().is_none();
        if icon_only
            && !decoration
            && !gtk::test_accessible_has_property(&button, gtk::AccessibleProperty::Label)
        {
            let mut chain = Vec::new();
            let mut parent = button.parent();
            while let Some(widget) = parent {
                chain.push(widget.type_().name().to_owned());
                parent = widget.parent();
            }
            without.push(format!(
                "{:?} {:?} in {}",
                button.icon_name(),
                button.action_name(),
                chain.join(" < ")
            ));
        }
    }

    assert_eq!(without, Vec::<String>::new());
}

// --- The toasts -------------------------------------------------------------

#[gtk::test]
fn a_new_toast_replaces_the_one_on_screen_at_once() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1024, 768);

    shell.send_input(Msg::Notice(Notice::plain("First toast")));
    wait_until("the first toast", || {
        toast_labels(&window)
            .iter()
            .any(|text| text == "First toast")
    });
    shell.send_input(Msg::Notice(Notice::plain("Second toast")));

    // Without the dismissal the second waits for the first to time out, which
    // takes five seconds.
    let start = Instant::now();
    wait_until("the second toast", || {
        toast_labels(&window)
            .iter()
            .any(|text| text == "Second toast")
    });
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
}

#[gtk::test]
fn a_screen_says_a_toast_through_its_channel_without_the_window_being_asked() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1024, 768);

    // What every screen does: it holds `Toasts` from its `Init`.
    shell
        .model()
        .services
        .toasts
        .show(Notice::plain("From a screen"));

    wait_until("the toast", || {
        toast_labels(&window)
            .iter()
            .any(|text| text == "From a screen")
    });
}

#[gtk::test]
fn what_the_sync_found_is_a_toast_in_the_words_of_the_interface() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1024, 768);

    shell.send_input(Msg::Core(Event::Notice(SyncNotice::Unreadable)));

    let words = crate::core::words::notice(&SyncNotice::Unreadable).expect("words");
    wait_until("the toast", || toast_labels(&window).contains(&words));
}

fn undo_button(window: &adw::ApplicationWindow) -> Option<gtk::Button> {
    buttons_in(window)
        .into_iter()
        .find(|button| button.label().as_deref() == Some("Undo") && button.is_mapped())
}

#[gtk::test]
fn a_toast_shows_its_undo_only_when_the_core_can_still_undo_it() {
    let (shell, script) = open_scripted(Fixture::new());
    let window = window_of(&shell);
    resize(&window, 1024, 768);
    let live = script.entry(UndoKind::Move(Destination::Archive));
    let gone = script.entry(UndoKind::Like(true));
    script.forget(gone);

    // The entry left the list before the answer of the command reached the
    // toast: it says what happened, with no button.
    shell.send_input(Msg::Notice(Notice::with_undo("Gone already", gone)));
    wait_until("the toast", || {
        toast_labels(&window)
            .iter()
            .any(|text| text == "Gone already")
    });
    wait_for_frames(&window, 1);
    assert!(undo_button(&window).is_none());

    shell.send_input(Msg::Notice(Notice::with_undo("Archived", live)));
    wait_until("the undo", || undo_button(&window).is_some());
}

#[gtk::test]
fn the_undo_of_a_toast_goes_when_the_core_says_so_by_the_event_or_at_the_reload() {
    let (shell, script) = open_scripted(Fixture::new());
    let window = window_of(&shell);
    resize(&window, 1024, 768);

    // The event that says that the entry left.
    let first = script.entry(UndoKind::Move(Destination::Archive));
    shell.send_input(Msg::Notice(Notice::with_undo("Archived", first)));
    wait_until("the undo", || undo_button(&window).is_some());
    script.forget(first);
    shell.send_input(Msg::Core(Event::UndoGone(first)));
    wait_until("the undo to go", || undo_button(&window).is_none());
    assert!(
        toast_labels(&window).iter().any(|text| text == "Archived"),
        "the toast keeps its words"
    );

    // The event came before the toast: the reload asks again.
    let second = script.entry(UndoKind::Move(Destination::Archive));
    shell.send_input(Msg::Notice(Notice::with_undo("Archived again", second)));
    wait_until("the undo", || undo_button(&window).is_some());
    script.forget(second);
    shell.send_input(Msg::Core(Event::Reload));
    wait_until("the undo to go", || undo_button(&window).is_none());
}

#[gtk::test]
fn the_toast_of_a_disconnect_finishes_it_when_it_closes_and_not_before() {
    let (shell, script) = open_scripted(Fixture::new());
    let window = window_of(&shell);
    resize(&window, 1024, 768);
    let id = script.entry(UndoKind::Disconnect);

    shell.send_input(Msg::Notice(Notice::disconnected("Disconnected", id)));
    wait_until("the toast", || {
        toast_labels(&window)
            .iter()
            .any(|text| text == "Disconnected")
    });
    assert!(script.finished.lock().expect("a lock").is_empty());

    // The next toast closes it.
    shell.send_input(Msg::Notice(Notice::plain("Something else")));
    wait_until("the disconnect to finish", || {
        script.finished.lock().expect("a lock").contains(&id)
    });
}

#[gtk::test]
fn undoing_returns_to_the_section_where_the_action_happened() {
    let (shell, script) = open_scripted(Fixture::new());
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    *script.undone_item.lock().expect("a lock") = Some(ItemId(5));

    // The action happens in Favorites, and the toast comes.
    shell.send_input(Msg::Sections(sections::Output::ViewChosen {
        view: View::Liked,
        name: "Favorites".to_owned(),
    }));
    let id = script.entry(UndoKind::Move(Destination::Archive));
    shell.send_input(Msg::Notice(Notice::with_undo("Archived", id)));
    shell.process_events();
    // The person goes elsewhere, and presses Undo on the toast.
    shell.send_input(Msg::Sections(sections::Output::ViewChosen {
        view: View::Archive,
        name: "Archive".to_owned(),
    }));
    shell.process_events();
    assert_eq!(shell.model().view, View::Archive);
    wait_until("the undo", || undo_button(&window).is_some());
    undo_button(&window).expect("the button").emit_clicked();

    wait_until("the section to come back", || {
        shell.process_events();
        shell.model().view == View::Liked
    });
    assert_eq!(shell.model().sections.model().view(), View::Liked);
}

#[gtk::test]
fn the_button_of_a_toast_that_shows_goes_to_the_article_in_its_section() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);

    shell.send_input(Msg::Notice(Notice::with_show(
        "Already in the Archive",
        ItemId(9),
        View::Archive,
    )));
    let show = || {
        buttons_in(&window)
            .into_iter()
            .find(|button| button.label().as_deref() == Some("Show") && button.is_mapped())
    };
    wait_until("the button", || show().is_some());
    show().expect("the button").emit_clicked();

    wait_until("the archive to show", || {
        shell.process_events();
        shell.model().view == View::Archive
    });
}

#[gtk::test]
fn undo_is_enabled_by_the_core_at_the_start_and_when_an_entry_comes() {
    let fixture = Fixture::new();
    let (core, script) = fixture.scripted();
    script.entry(UndoKind::Like(true));
    start_application();
    let shell = ComponentTester::<Window>::launch_keeping(
        Init {
            area: Area::ToRead,
            view: INBOX,
            core,
            settings: None,
        },
        fixture,
    );
    let window = window_of(&shell);
    let enabled = || {
        window
            .lookup_action("undo")
            .and_downcast::<gtk::gio::SimpleAction>()
            .is_some_and(|action| action.is_enabled())
    };

    // The first event of the subscription is the reload: it finds the entry
    // that was there before the window.
    wait_until("undo to be enabled", || {
        shell.process_events();
        enabled()
    });
}

// --- What the window remembers ----------------------------------------------

#[gtk::test]
fn the_window_remembers_the_area_the_section_and_the_size_and_opens_again_there() {
    let settings = restore::tests::settings_in_memory();
    let fixture = Fixture::new();
    start_application();
    let first = ComponentTester::<Window>::launch_keeping(
        Init {
            area: Area::ToRead,
            view: INBOX,
            core: fixture.core(),
            settings: Some(settings.clone()),
        },
        fixture,
    );
    let window = window_of(&first);
    window.present();
    wait_until("the window", || window.is_mapped());
    resize(&window, 1100, 700);

    first.send_input(Msg::Sections(sections::Output::AreaChosen(Area::Documents)));
    first.send_input(Msg::Sections(sections::Output::ViewChosen {
        view: View::Folder(crate::contract::FolderId(7)),
        name: "Work".to_owned(),
    }));
    first.process_events();
    window.close();
    first.process_events();

    let saved = Restore::load(&settings);
    assert_eq!(saved.area, Area::Documents);
    assert_eq!(saved.view, View::Folder(crate::contract::FolderId(7)));
    assert_eq!((saved.width, saved.height), (1100, 700));
    assert!(!saved.maximized);
    drop(first);

    // The next window opens where the person was.
    let fixture = Fixture::new();
    let second = ComponentTester::<Window>::launch_keeping(
        Init {
            area: saved.area,
            view: saved.view,
            core: fixture.core(),
            settings: Some(settings),
        },
        fixture,
    );
    let window = window_of(&second);
    assert_eq!(second.model().area, Area::Documents);
    assert_eq!(
        second.model().view,
        View::Folder(crate::contract::FolderId(7))
    );
    assert_eq!(window.default_size(), (1100, 700));
}

#[gtk::test]
fn the_pages_of_the_narrow_arrangement_are_named_by_what_they_show() {
    let (shell, _script) = open_scripted(Fixture::new());
    let layouts = layouts_of_shell(&shell);
    let titles = |pages: &[adw::NavigationPage]| {
        pages
            .iter()
            .map(|page| page.title().to_string())
            .collect::<Vec<_>>()
    };
    // Before anything is chosen or open, the pages say what they are.
    assert_eq!(titles(&layouts.reader_pages()), ["Reader", "Reader"]);

    shell.send_input(Msg::Sections(sections::Output::ViewChosen {
        view: View::Liked,
        name: "Favorites".to_owned(),
    }));
    shell.process_events();
    assert_eq!(titles(&layouts.list_pages()), ["Favorites", "Favorites"]);
    // A section that has no name yet (a folder before its screen) keeps the last.
    shell.send_input(Msg::Sections(sections::Output::ViewChosen {
        view: View::Folder(FolderId(3)),
        name: String::new(),
    }));
    shell.process_events();
    assert_eq!(titles(&layouts.list_pages()), ["List", "List"]);

    shell.send_input(Msg::Reader(reader::Output::Titled(
        "A long way home".to_owned(),
    )));
    shell.process_events();
    assert_eq!(
        titles(&layouts.reader_pages()),
        ["A long way home", "A long way home"]
    );
    shell.send_input(Msg::Reader(reader::Output::Titled(String::new())));
    shell.process_events();
    assert_eq!(titles(&layouts.reader_pages()), ["Reader", "Reader"]);
}

#[gtk::test]
fn the_arrangements_are_freed_when_the_window_lets_go_of_them() {
    // A closure that held the views it is connected to would make each view
    // own itself, and a closed window would never free its panes.
    let layouts = Layouts::new();
    layouts.connect_page_changed(|_| {});
    layouts.connect_layout_changed(|_| {});
    let weak = (
        layouts.outer_pages.downgrade(),
        layouts.inner_pages.downgrade(),
        layouts.view.downgrade(),
    );
    assert!(weak.0.upgrade().is_some());
    drop(layouts);
    assert!(weak.0.upgrade().is_none(), "the outer pages stay alive");
    assert!(weak.1.upgrade().is_none(), "the inner pages stay alive");
    assert!(
        weak.2.upgrade().is_none(),
        "the multi-layout view stays alive"
    );
}

#[gtk::test]
fn the_quiet_page_does_not_send_the_person_to_an_empty_list() {
    let shell = open();
    let window = window_of(&shell);
    let hint = "Choose an article from the list to start reading.".to_owned();
    let hints = |wanted: bool, what: &str| {
        wait_until(what, || {
            shell.process_events();
            toast_labels(&window).contains(&hint) == wanted
        });
    };
    // The library of this window has no article, and its own list says so.
    hints(false, "the list to say that it is empty");

    shell.send_input(Msg::List(list::Output::Empty(false)));
    hints(true, "the hint");

    shell.send_input(Msg::List(list::Output::Empty(true)));
    hints(false, "the hint to go");
}

#[gtk::test]
fn the_sidebar_button_is_pressed_while_the_pane_is_on_show() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let button = || {
        find_all_descendants_by_type::<gtk::ToggleButton>(&window)
            .into_iter()
            .find(|button| button.icon_name().as_deref() == Some("sidebar-show-symbolic"))
            .expect("the sidebar button")
    };
    wait_until("the pane on show", || button().is_active());

    shell.send_input(Msg::Action(Id::ToggleSidebar));
    wait_until("the pane away", || !button().is_active());

    shell.send_input(Msg::Action(Id::ToggleSidebar));
    wait_until("the pane back", || button().is_active());

    // A click toggles the button by itself too: the two never part.
    for shown in [false, true] {
        button().emit_clicked();
        shell.process_events();
        settle();
        assert_eq!(shell.model().layouts.outer_split.shows_sidebar(), shown);
        assert_eq!(button().is_active(), shown);
    }
}

/// The arrows that point back and are on screen.
fn backs_on_screen(window: &adw::ApplicationWindow) -> usize {
    find_all_descendants_by_type::<gtk::Button>(window)
        .into_iter()
        .filter(|button| {
            button.is_mapped() && button.icon_name().as_deref() == Some("go-previous-symbolic")
        })
        .count()
}

#[gtk::test]
fn each_narrow_page_has_one_back_and_not_two() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);
    for (page, backs) in [(Page::Sections, 0), (Page::List, 1), (Page::Reader, 1)] {
        shell.send_input(Msg::ShowPage(page));
        wait_until("the page", || backs_on_screen(&window) == backs);
        wait_for_frames(&window, 2);
        assert_eq!(backs_on_screen(&window), backs, "{page:?}");
    }
}
