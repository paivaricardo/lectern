// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The empty shell, on the headless display: its three widths, the state it
//! keeps while it changes arrangement, the routing of the catalog's actions,
//! the toasts and the pictures of it in `_build/pictures/`.

use gtk::gio::prelude::ActionGroupExt;
use relm4::{adw, gtk};

use super::*;
use crate::testing::display::{
    draw_content, resize, start_application, wait_for_frames, wait_until, Look,
};
use crate::testing::fixture::Fixture;
use crate::testing::picture::{self, SHOTS};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::{find_all_descendants_by_type, find_descendant_by_type};
use crate::testing::ComponentTester;
use lectern_core::facade::input::Destination;
use lectern_core::facade::undo::UndoKind;
use lectern_core::facade::Event;

/// The shell, open and mapped.
pub(super) fn open() -> ComponentTester<Window> {
    open_with(Fixture::new())
}

/// The shell, open and mapped, on a core that has `fixture`'s library.
pub(super) fn open_with(fixture: Fixture) -> ComponentTester<Window> {
    let core = fixture.core();
    open_on(core, fixture)
}

/// The shell, open, with an account that is connected: without one Sync Now is
/// off, as the status of the sync says, and a key or an item that reaches it
/// has nothing to reach.
pub(super) fn open_connected() -> ComponentTester<Window> {
    use lectern_core::facade::state::{Account, Status, Token};

    let fixture = Fixture::new();
    let (core, script) = fixture.scripted();
    *script.status.lock().expect("a lock") = Some(Status {
        account: Account::Connected {
            username: None,
            sync: true,
            last_sync: None,
            token: Token::Working,
        },
        ..Status::nothing()
    });
    open_on(core, fixture)
}

/// The shell on a scripted door: what the test says the core answers, and what
/// the shell asked of it.
pub(super) fn open_scripted(fixture: Fixture) -> (ComponentTester<Window>, std::sync::Arc<Script>) {
    let (core, script) = fixture.scripted();
    (open_on(core, fixture), script)
}

pub(super) fn open_on(core: AppCore, fixture: Fixture) -> ComponentTester<Window> {
    open_in(core, fixture, crate::contract::INBOX)
}

/// The same, opening in another section.
pub(super) fn open_in(core: AppCore, fixture: Fixture, view: View) -> ComponentTester<Window> {
    start_application();
    let tester = ComponentTester::<Window>::launch_keeping(
        Init {
            area: Area::ToRead,
            view,
            core,
            settings: None,
        },
        fixture,
    );
    let window = tester.widget().clone();
    // The pictures draw it again (`picture_tests`).
    draw_content(&window, false);
    window.present();
    wait_until("the shell to open", || window.is_mapped());
    tester
}

/// Whether the focus of `window` is `widget` or something inside it (a
/// `GtkSearchEntry` keeps the focus in its inner text).
fn focus_is_in(window: &adw::ApplicationWindow, widget: &impl IsA<gtk::Widget>) -> bool {
    GtkWindowExt::focus(window).is_some_and(|focus| {
        focus.is_ancestor(widget) || &focus == widget.upcast_ref::<gtk::Widget>()
    })
}

pub(super) fn window_of(tester: &ComponentTester<Window>) -> adw::ApplicationWindow {
    tester.widget().clone()
}

pub(super) fn layouts_of(tester: &ComponentTester<Window>) -> Layouts {
    tester.model().layouts.clone()
}

#[gtk::test]
fn the_empty_shell_has_the_three_arrangements_of_the_spec_at_each_width() {
    let shell = open();
    let window = window_of(&shell);
    let layouts = layouts_of(&shell);
    let (sections, list, reader) = {
        let model = shell.model();
        (
            model.sections.widget().clone(),
            model.list.widget().clone(),
            model.reader.widget().clone(),
        )
    };

    // Wide (1400 x 900): three panes; sections 296 sp, list 386 sp.
    resize(&window, 1400, 900);
    assert_eq!(layouts.layout(), Layout::Split);
    assert!(!layouts.outer_split.is_collapsed());
    assert_eq!(sections.width(), 296);
    assert_eq!(list.width(), 386);
    assert_eq!(reader.width(), 1400 - 296 - 386);

    // Medium (1024 x 768): the sections pane is an overlay; the list takes
    // 0.35 of the window.
    resize(&window, 1024, 768);
    assert_eq!(layouts.layout(), Layout::Split);
    assert!(layouts.outer_split.is_collapsed());
    assert_eq!(list.width(), 358);
    assert_eq!(list.width() + reader.width(), 1024);

    // Narrow (400 x 800): pages, one at a time, each as wide as the window.
    resize(&window, 400, 800);
    assert_eq!(layouts.layout(), Layout::Pages);
    assert_eq!(shell.model().layout, Layout::Pages);
    // Narrowing with nothing open lands on the list, where the person was.
    assert_eq!(shell.model().page, Page::List);
    assert_eq!(list.width(), 400);
    shell.send_input(Msg::ShowPage(Page::Sections));
    shell.process_events();
    wait_for_frames(&window, 1);
    assert_eq!(shell.model().page, Page::Sections);
    assert_eq!(sections.width(), 400);
    shell.send_input(Msg::ShowPage(Page::Reader));
    shell.process_events();
    wait_for_frames(&window, 1);
    assert_eq!(reader.width(), 400);

    // And back to wide: the page remembered stays remembered, and the three
    // panes are side by side again.
    resize(&window, 1400, 900);
    assert_eq!(layouts.layout(), Layout::Split);
    assert_eq!(list.width(), 386);
    assert_eq!(shell.model().layout, Layout::Split);
}

#[gtk::test]
fn the_shell_keeps_what_the_person_typed_while_it_changes_arrangement() {
    let shell = open();
    let window = window_of(&shell);
    let layouts = layouts_of(&shell);
    resize(&window, 1400, 900);

    // The person opens the search of the list and types into it.
    shell.model().list.emit(list::Input::Action(Id::Search));
    shell.process_events();
    wait_for_frames(&window, 1);
    let list_root = shell.model().list.widget().clone();
    let entry: gtk::SearchEntry =
        find_descendant_by_type(&list_root).expect("the list has a search entry");
    entry.grab_focus();
    entry.set_text("rust async");
    entry.set_position(4);
    // Focusing an entry selects its text when the window next draws: let that
    // happen, and take the cursor where the test wants it afterwards.
    wait_for_frames(&window, 1);
    entry.set_position(4);
    wait_for_frames(&window, 1);
    assert_eq!(entry.position(), 4, "the cursor is where it was put");
    assert!(focus_is_in(&window, &entry));

    // The window narrows and widens twice: the arrangement changes each
    // time, and the entry, its text, its cursor and the focus stay.
    for width in [400, 1400, 400, 1024] {
        resize(&window, width, 800);
        wait_for_frames(&window, 1);
        assert_eq!(entry.text(), "rust async", "{width}");
        wait_until("the cursor where it was", || entry.position() == 4);
        assert!(
            focus_is_in(&window, &entry),
            "{width}: the focus stays in the search entry"
        );
    }

    // Where the person is stays in the model too.
    let model = shell.model();
    assert_eq!(model.area, Area::ToRead);
    assert_eq!(model.view, crate::contract::INBOX);
    assert_eq!(layouts.layout(), Layout::Split);
}

#[gtk::test]
fn the_back_action_walks_the_pages_of_the_narrow_arrangement_backwards() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);

    shell.send_input(Msg::ShowPage(Page::Reader));
    shell.process_events();
    assert_eq!(shell.model().page, Page::Reader);
    shell.send_input(Msg::Action(Id::Back));
    shell.process_events();
    assert_eq!(shell.model().page, Page::List);
    shell.send_input(Msg::Action(Id::Back));
    shell.process_events();
    assert_eq!(shell.model().page, Page::Sections);
    shell.send_input(Msg::Action(Id::Back));
    shell.process_events();
    assert_eq!(shell.model().page, Page::Sections, "nowhere to go back to");
}

#[gtk::test]
fn the_window_installs_every_action_and_routes_each_to_its_owner() {
    let shell = open();
    let window = window_of(&shell);

    for def in catalog::ALL
        .iter()
        .filter(|def| def.group == catalog::Group::Window)
    {
        assert!(
            ActionGroupExt::has_action(&window, def.name),
            "{} is on the window",
            def.name
        );
    }
    assert!(
        !ActionGroupExt::has_action(&window, "quit"),
        "Quit is the application's"
    );

    // Toggle Sidebar hides and shows the sections pane.
    let split = layouts_of(&shell).outer_split;
    resize(&window, 1400, 900);
    assert!(split.shows_sidebar());
    ActionGroupExt::activate_action(&window, "toggle-sidebar", None);
    shell.process_events();
    assert!(!split.shows_sidebar());
    ActionGroupExt::activate_action(&window, "toggle-sidebar", None);
    shell.process_events();
    assert!(split.shows_sidebar());

    // Every action fired by its id reaches its owner without a panic: the
    // routing is total, and an owner that has nothing to do yet ignores it.
    for def in catalog::ALL {
        shell.send_input(Msg::Action(def.id));
    }
    shell.process_events();
}

#[gtk::test]
fn the_item_actions_wait_for_an_item_to_be_open() {
    let shell = open();
    let window = window_of(&shell);
    let enabled = |id: Id| {
        window
            .lookup_action(id.def().name)
            .and_downcast::<gtk::gio::SimpleAction>()
            .map(|action| action.is_enabled())
    };

    for id in ITEM_ACTIONS.into_iter().chain([Id::Undo]) {
        assert_eq!(enabled(id), Some(false), "{id:?} starts disabled");
    }
    assert_eq!(enabled(Id::Search), Some(true));
    assert_eq!(enabled(Id::SaveArticle), Some(true));

    let item = OpenItem {
        id: crate::contract::ItemId(7),
        archived: false,
        liked: false,
    };
    shell.send_input(Msg::List(list::Output::Selected(Some(item))));
    shell.process_events();
    for id in ITEM_ACTIONS {
        assert_eq!(enabled(id), Some(true), "{id:?} with an item open");
    }
    assert_eq!(enabled(Id::Undo), Some(false), "nothing to undo yet");

    // The core says when something can be undone, and when nothing can.
    shell.send_input(Msg::Core(Event::Undo(Some(UndoKind::Like(true)))));
    shell.process_events();
    assert_eq!(enabled(Id::Undo), Some(true));
    shell.send_input(Msg::Core(Event::Undo(None)));
    shell.process_events();
    assert_eq!(enabled(Id::Undo), Some(false));

    shell.send_input(Msg::List(list::Output::Selected(None)));
    shell.process_events();
    for id in ITEM_ACTIONS {
        assert_eq!(enabled(id), Some(false), "{id:?} with nothing open");
    }
}

#[gtk::test]
fn a_notice_is_a_toast_with_plain_text_and_one_at_a_time() {
    let (shell, script) = open_scripted(Fixture::new());
    let window = window_of(&shell);
    resize(&window, 1024, 768);

    shell.send_input(Msg::Notice(Notice::plain("Saved <b>Rust</b> & more")));
    shell.process_events();
    wait_for_frames(&window, 1);
    // The text is not read as markup: the label shows the tags as written.
    let labels: Vec<gtk::Label> = find_all_descendants_by_type(&window);
    let toast = labels
        .iter()
        .find(|label| label.text().contains("Saved"))
        .expect("the toast is on screen");
    assert_eq!(toast.text(), "Saved <b>Rust</b> & more");

    // With Undo, the button takes back that action, and no other.
    let archived = script.entry(UndoKind::Move(Destination::Archive));
    let favorited = script.entry(UndoKind::Like(true));
    shell.send_input(Msg::Notice(Notice::with_undo("Article archived", archived)));
    shell.process_events();
    wait_for_frames(&window, 1);
    let buttons: Vec<gtk::Button> = find_all_descendants_by_type(&window);
    let undo = buttons
        .iter()
        .find(|button| button.label().as_deref() == Some("Undo"))
        .expect("the toast has an Undo button");
    undo.emit_clicked();
    shell.process_events();
    assert_eq!(*script.undone.lock().expect("a lock"), [archived]);
    assert_eq!(
        *script.undo_last_calls.lock().expect("a lock"),
        0,
        "the last action is not the one the toast is about"
    );
    assert!(script
        .undoable
        .lock()
        .expect("a lock")
        .iter()
        .any(|(id, _)| *id == favorited));
}

#[gtk::test]
fn the_empty_shell_in_six_pictures() {
    let shell = open();
    let window = window_of(&shell);

    let mut pictures = Vec::new();
    for shot in SHOTS {
        for look in [Look::Light, Look::Dark] {
            pictures.push((
                shot,
                look,
                picture::photograph(&window, shot, look, "shell"),
            ));
        }
    }

    for (shot, look, picture) in &pictures {
        let name = format!("{}-{}", shot.name, look.name());
        assert!(picture.path.is_file(), "{name}");
        assert_eq!(
            (picture.width, picture.height),
            (shot.width, shot.height),
            "{name}"
        );
        assert!(
            picture.colors > 5,
            "{name}: a blank picture has {} colors",
            picture.colors
        );
        match look {
            Look::Light => assert!(picture.brightness > 0.6, "{name}: {}", picture.brightness),
            Look::Dark => assert!(picture.brightness < 0.4, "{name}: {}", picture.brightness),
        }
    }
    // Leave the style as it was found.
    Look::Light.apply();
}
