// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The rules between the screens that belong to the window (TAR-065): what the
//! actions of the item need, what Enter does on the list, About, Close Window
//! and Quit, and the state that every way of closing saves.

use gtk::gio::prelude::ActionGroupExt;
use relm4::{adw, gtk};

use super::restore::{self, Restore};
use super::style::Style;
use super::tests::{open, window_of};
use super::*;
use crate::contract::{FolderId, ItemId};
use crate::testing::display::{
    draw_content, resize, start_application, wait_for_frames, wait_until,
};
use crate::testing::fixture::Fixture;
use crate::testing::ComponentTester;

fn item(id: i64) -> OpenItem {
    OpenItem {
        id: ItemId(id),
        archived: false,
        liked: false,
    }
}

fn enabled(window: &adw::ApplicationWindow, id: Id) -> bool {
    window
        .lookup_action(id.def().name)
        .and_downcast::<gtk::gio::SimpleAction>()
        .is_some_and(|action| action.is_enabled())
}

/// A window that keeps its state in `settings`, open and mapped.
pub(super) fn open_keeping(settings: &gio::Settings) -> ComponentTester<Window> {
    start_application();
    let restored = Restore::load(settings);
    let fixture = Fixture::new();
    let shell = ComponentTester::<Window>::launch_keeping(
        Init {
            area: restored.area,
            view: restored.view,
            core: fixture.core(),
            settings: Some(settings.clone()),
        },
        fixture,
    );
    let window = window_of(&shell);
    window.present();
    wait_until("the window", || window.is_mapped());
    shell
}

// --- The actions of the item --------------------------------------------------

#[gtk::test]
fn the_actions_of_the_item_are_off_in_an_area_where_it_is_not_on_screen() {
    let shell = open();
    let window = window_of(&shell);
    shell.send_input(Msg::List(list::Output::Selected(Some(item(7)))));
    shell.process_events();
    for id in ITEM_ACTIONS {
        assert!(enabled(&window, id), "{id:?} in To Read, with an article");
    }

    // In Discover the list shows another page and the reader the quiet empty
    // one: Delete would act on an article that nobody sees.
    shell.send_input(Msg::Sections(sections::Output::AreaChosen(Area::Discover)));
    shell.process_events();
    for id in ITEM_ACTIONS {
        assert!(!enabled(&window, id), "{id:?} in Discover");
    }
    // The list may still say something about the article it held.
    shell.send_input(Msg::List(list::Output::Selected(Some(item(8)))));
    shell.send_input(Msg::List(list::Output::Updated(item(8))));
    shell.process_events();
    for id in ITEM_ACTIONS {
        assert!(!enabled(&window, id), "{id:?} in Discover, after an answer");
    }

    // Back in To Read the article that is open is the one that was left.
    shell.send_input(Msg::Sections(sections::Output::AreaChosen(Area::ToRead)));
    shell.process_events();
    for id in ITEM_ACTIONS {
        assert!(enabled(&window, id), "{id:?} back in To Read");
    }
}

#[gtk::test]
fn the_other_areas_never_turn_the_actions_of_the_item_on_without_an_item() {
    let shell = open();
    let window = window_of(&shell);

    for area in [Area::Documents, Area::Books, Area::ToRead] {
        shell.send_input(Msg::Sections(sections::Output::AreaChosen(area)));
        shell.process_events();
        for id in ITEM_ACTIONS {
            assert!(!enabled(&window, id), "{id:?} in {area:?} with no article");
        }
    }
}

#[gtk::test]
fn delete_typed_in_discover_does_nothing_to_the_article_left_behind() {
    use crate::testing::display::press;
    use gtk::gdk::{Key, ModifierType};

    let (shell, script) = super::tests::open_scripted(Fixture::new());
    shell.send_input(Msg::List(list::Output::Selected(Some(item(7)))));
    shell.send_input(Msg::Sections(sections::Output::AreaChosen(Area::Discover)));
    shell.process_events();
    let window = window_of(&shell);
    GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);

    press(Key::Delete, ModifierType::empty());
    shell.process_events();

    assert!(
        script.on.delete.times() == 0,
        "Delete reached the core in Discover"
    );
}

// --- Save an Article ----------------------------------------------------------------

/// The "+" of the header of the list.
fn save_button(shell: &ComponentTester<Window>) -> gtk::MenuButton {
    all_of::<gtk::MenuButton>(shell.model().list.widget())
        .into_iter()
        .find(|button| button.icon_name().as_deref() == Some("list-add-symbolic"))
        .expect("the button of Save")
}

/// What Ctrl+N does now: whether the popover opens. It is closed again.
fn ctrl_n_opens(shell: &ComponentTester<Window>) -> bool {
    use crate::testing::display::press;
    use gtk::gdk::{Key, ModifierType};

    press(Key::n, ModifierType::CONTROL_MASK);
    shell.process_events();
    let popover = save_button(shell).popover().expect("a popover");
    let opened = popover.is_mapped();
    popover.popdown();
    wait_until("the popover to close", || !popover.is_mapped());
    opened
}

#[gtk::test]
fn save_an_article_is_in_to_read_only_by_the_key_and_by_the_button() {
    let shell = open();
    let window = window_of(&shell);
    assert!(save_button(&shell).is_visible());
    assert!(ctrl_n_opens(&shell));

    for area in [Area::Discover, Area::Documents, Area::Books] {
        shell.send_input(Msg::Sections(sections::Output::AreaChosen(area)));
        shell.process_events();
        assert!(!save_button(&shell).is_visible(), "{area:?}");
        assert!(!enabled(&window, Id::SaveArticle), "{area:?}");
        assert!(!ctrl_n_opens(&shell), "{area:?}");
    }

    shell.send_input(Msg::Sections(sections::Output::AreaChosen(Area::ToRead)));
    shell.process_events();
    assert!(save_button(&shell).is_visible());
    assert!(ctrl_n_opens(&shell));
}

#[gtk::test]
fn an_app_that_opens_in_another_area_offers_no_save_until_to_read_comes() {
    start_application();
    let fixture = Fixture::new();
    let shell = ComponentTester::<Window>::launch_keeping(
        Init {
            area: Area::Discover,
            view: crate::contract::INBOX,
            core: fixture.core(),
            settings: None,
        },
        fixture,
    );
    let window = window_of(&shell);
    draw_content(&window, false);
    window.present();
    wait_until("the window", || window.is_mapped());
    shell.process_events();
    assert!(!save_button(&shell).is_visible());
    assert!(!enabled(&window, Id::SaveArticle));

    shell.send_input(Msg::Sections(sections::Output::AreaChosen(Area::ToRead)));
    shell.process_events();
    assert!(save_button(&shell).is_visible());
    assert!(enabled(&window, Id::SaveArticle));
}

// --- Enter on the list ----------------------------------------------------------

/// What the reader of the app will hold: a long text that scrolls, in a scrolled
/// area, with a label that takes the focus (selectable), put over the content of
/// the provisional reader. The text is scrolled down by `place`.
pub(super) fn article_in_the_reader(
    shell: &ComponentTester<Window>,
    window: &adw::ApplicationWindow,
    place: f64,
) -> (gtk::ScrolledWindow, gtk::Label) {
    let content = shell.model().reader.widget().content().expect("a content");
    let overlay = content
        .downcast::<gtk::Overlay>()
        .expect("the content of the reader is an overlay");
    if let Some(page) = overlay.child() {
        page.set_visible(false);
    }
    let text = (0..400)
        .map(|line| format!("line {line} of the article"))
        .collect::<Vec<_>>()
        .join("\n");
    let label = gtk::Label::builder()
        .label(text)
        .selectable(true)
        .xalign(0.0)
        .build();
    let scroller = gtk::ScrolledWindow::builder().child(&label).build();
    overlay.add_overlay(&scroller);
    wait_for_frames(window, 2);
    scroller.vadjustment().set_value(place);
    wait_for_frames(window, 1);
    assert_eq!(
        scroller.vadjustment().value(),
        place,
        "the text is scrolled"
    );
    (scroller, label)
}

#[gtk::test]
fn enter_on_the_list_takes_the_focus_to_the_article_and_not_to_its_text_so_the_place_stays() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let (article, text) = article_in_the_reader(&shell, &window, 600.0);
    let list = shell.model().list.widget().clone();
    let first = find_first_focusable(&list);
    first.grab_focus();
    wait_until("the focus in the list", || first.has_focus());

    shell.send_input(Msg::List(list::Output::Activated(ItemId(3))));
    shell.process_events();
    wait_for_frames(&window, 2);

    assert!(article.has_focus(), "the scrolled area has the focus");
    assert!(
        !text.has_focus(),
        "the text does not: GTK would scroll to it"
    );
    assert_eq!(
        article.vadjustment().value(),
        600.0,
        "the place of the reading"
    );
    assert_eq!(shell.model().layout, Layout::Split, "no page was changed");
}

#[gtk::test]
fn enter_with_three_pages_shows_the_reader_and_not_the_focus_of_the_wide_panes() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);

    shell.send_input(Msg::List(list::Output::Activated(ItemId(3))));
    shell.process_events();

    assert_eq!(shell.model().page, Page::Reader);
}

#[gtk::test]
fn enter_goes_to_the_content_of_the_reader_and_not_to_the_buttons_of_its_header() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let list = shell.model().list.widget().clone();
    let first = find_first_focusable(&list);
    first.grab_focus();
    wait_until("the focus in the list", || first.has_focus());

    shell.send_input(Msg::List(list::Output::Activated(ItemId(3))));
    shell.process_events();
    wait_for_frames(&window, 1);

    let reader = shell.model().reader.widget().clone();
    let content = reader.content().expect("a content");
    let focus = GtkWindowExt::focus(&window).expect("the focus is somewhere");
    assert!(
        focus.is_ancestor(&content),
        "the focus is in the content of the reader, not in {focus:?}"
    );
}

/// The first widget of `root` that takes the focus.
fn find_first_focusable(root: &impl IsA<gtk::Widget>) -> gtk::Widget {
    root.upcast_ref::<gtk::Widget>()
        .pick_focusable()
        .expect("a widget that takes the focus")
}

trait PickFocusable {
    fn pick_focusable(&self) -> Option<gtk::Widget>;
}

impl PickFocusable for gtk::Widget {
    fn pick_focusable(&self) -> Option<gtk::Widget> {
        let mut child = self.first_child();
        while let Some(widget) = child {
            if widget.is_focusable() && widget.is_mapped() && widget.is_sensitive() {
                return Some(widget);
            }
            if let Some(found) = widget.pick_focusable() {
                return Some(found);
            }
            child = widget.next_sibling();
        }
        None
    }
}

// --- About, Close Window and Quit -----------------------------------------------

#[gtk::test]
fn about_opens_its_dialog_over_the_window_and_only_one() {
    let shell = open();
    let window = window_of(&shell);
    assert!(window.visible_dialog().is_none());

    shell.send_input(Msg::Action(Id::About));
    shell.process_events();

    let dialog = window.visible_dialog().expect("the dialog opens");
    assert!(dialog.is::<adw::AboutDialog>());
    assert_eq!(window.dialogs().n_items(), 1);
}

#[gtk::test]
fn the_shortcuts_window_lists_what_exists_and_opens_by_its_action_and_its_key() {
    let shell = open();
    let window = window_of(&shell);

    shell.send_input(Msg::Action(Id::KeyboardShortcuts));
    shell.process_events();

    let dialog = window.visible_dialog().expect("the dialog opens");
    assert!(dialog.is::<adw::ShortcutsDialog>());
    // The sections are those of the catalog and no more: Discover's, the
    // reader's and the annotations' come with their stages.
    let titles: Vec<String> = catalog::shortcut_rows()
        .into_iter()
        .map(|(section, _)| section.title())
        .collect();
    assert_eq!(titles, ["General", "Navigation", "Items"]);
    assert_eq!(
        catalog::Id::KeyboardShortcuts.accels(),
        ["<Control>question"]
    );
    assert!(window
        .application()
        .is_some_and(|app| { app.accels_for_action("app.shortcuts") == ["<Control>question"] }));
}

#[gtk::test]
fn close_window_closes_it() {
    let shell = open();
    let window = window_of(&shell);

    shell.send_input(Msg::Action(Id::CloseWindow));
    shell.process_events();

    assert!(!window.is_visible());
}

#[gtk::test]
fn ctrl_q_is_the_applications_quit_and_it_closes_the_window() {
    let shell = open();
    let window = window_of(&shell);

    ActionGroupExt::activate_action(&main_application(), "quit", None);
    shell.process_events();

    assert!(!window.is_visible());
    assert_eq!(
        main_application().accels_for_action("app.quit"),
        ["<Control>q"]
    );
}

/// A window with its state in memory, moved to where the person leaves it, and
/// closed by `way`. What `settings` holds afterwards.
fn closed_by(way: impl FnOnce(&ComponentTester<Window>, &adw::ApplicationWindow)) -> Restore {
    let settings = restore::tests::settings_in_memory();
    let shell = open_keeping(&settings);
    let window = window_of(&shell);
    resize(&window, 1100, 700);
    shell.send_input(Msg::Sections(sections::Output::AreaChosen(Area::Books)));
    shell.send_input(chosen(View::Folder(FolderId(4)), "Work"));
    shell.process_events();

    way(&shell, &window);
    shell.process_events();

    Restore::load(&settings)
}

fn left_as_the_person_left_it(saved: &Restore) {
    assert_eq!(saved.area, Area::Books);
    assert_eq!(saved.view, View::Folder(FolderId(4)));
    assert_eq!((saved.width, saved.height), (1100, 700));
}

#[gtk::test]
fn the_close_button_saves_the_area_the_section_and_the_size() {
    left_as_the_person_left_it(&closed_by(|_, window| window.close()));
}

#[gtk::test]
fn close_window_saves_the_area_the_section_and_the_size() {
    left_as_the_person_left_it(&closed_by(|shell, _| {
        shell.send_input(Msg::Action(Id::CloseWindow));
    }));
}

#[gtk::test]
fn ctrl_q_saves_the_area_the_section_and_the_size() {
    left_as_the_person_left_it(&closed_by(|_, _| {
        ActionGroupExt::activate_action(&main_application(), "quit", None);
    }));
}

fn chosen(view: View, name: &str) -> Msg {
    Msg::Sections(sections::Output::ViewChosen {
        view,
        name: name.to_owned(),
    })
}

#[gtk::test]
fn the_application_ending_with_no_close_request_saves_the_state_once() {
    let settings = restore::tests::settings_in_memory();
    let shell = open_keeping(&settings);
    let window = window_of(&shell);
    resize(&window, 1100, 700);
    shell.send_input(chosen(View::Liked, "Favorites"));
    shell.process_events();

    // What the session manager does: it ends the application, and the
    // windows get no close request.
    main_application().emit_by_name::<()>("shutdown", &[]);

    let saved = Restore::load(&settings);
    assert_eq!(saved.view, View::Liked);
    assert_eq!((saved.width, saved.height), (1100, 700));

    // Once saved it is not saved again: a window on its way out reads
    // itself as if it were no longer maximized.
    settings.set_boolean("is-maximized", true).expect("set");
    main_application().emit_by_name::<()>("shutdown", &[]);
    assert!(Restore::load(&settings).maximized);
}

#[gtk::test]
fn the_style_is_read_before_the_first_frame_and_saved_when_the_person_changes_it() {
    let settings = restore::tests::settings_in_memory();
    Style::Dark.save(&settings).expect("saved");
    let shell = open_keeping(&settings);
    assert_eq!(Style::current(), Style::Dark, "applied by the window");

    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceLight);
    assert_eq!(Style::load(Some(&settings)), Style::Light);
    drop(shell);
}

#[gtk::test]
fn a_window_that_was_saved_narrow_opens_on_the_list_and_not_on_the_sections() {
    let settings = restore::tests::settings_in_memory();
    settings.set_int("window-width", 400).expect("set");
    settings.set_int("window-height", 800).expect("set");
    settings.set_string("section", "favorites").expect("set");
    let shell = open_keeping(&settings);
    let window = window_of(&shell);

    wait_until("the narrow arrangement", || {
        shell.process_events();
        shell.model().layout == Layout::Pages
    });
    wait_for_frames(&window, 1);

    assert_eq!(shell.model().page, Page::List);
    assert_eq!(shell.model().list.model().heading().0, "Favorites");
}

// --- Links of the article --------------------------------------------------------

#[gtk::test]
fn a_link_of_the_article_opens_in_the_browser_and_only_when_it_is_a_web_address() {
    use super::browser::seam;

    let shell = open();
    let window = window_of(&shell);

    shell.send_input(Msg::Reader(reader::Output::Link(
        "https://example.com/more".to_owned(),
    )));
    shell.send_input(Msg::Reader(reader::Output::Link(
        "file:///etc/passwd".to_owned(),
    )));
    shell.process_events();
    wait_for_frames(&window, 1);

    assert_eq!(seam::launched(), ["https://example.com/more"]);
    // The address that was refused is told as a toast.
    let labels: Vec<gtk::Label> =
        crate::testing::widget_inspection::find_all_descendants_by_type(&window);
    assert!(
        labels
            .iter()
            .any(|label| label.text() == "Lectern could not open the browser."),
        "the toast is on screen"
    );
}

// --- Sync Now, the action of the window ------------------------------------------

/// Every widget of type `T` under `root`.
fn all_of<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>) -> Vec<T> {
    crate::testing::widget_inspection::find_all_descendants_by_type(root)
}

/// The Sync Now of the account's page, in Preferences, is the action of the
/// window: the status owns it, so the button, the key and Main Menu reach one
/// place, and the cycle is asked of the core.
#[gtk::test]
fn sync_now_of_the_account_page_reaches_the_core_with_preferences_open() {
    use lectern_core::facade::state::{Account, Status, Token};

    let fixture = Fixture::new();
    let (core, script) = fixture.scripted();
    *script.status.lock().expect("a lock") = Some(Status {
        account: Account::Connected {
            username: Some("helena.varga@example.org".to_owned()),
            sync: true,
            last_sync: Some(jiff::Timestamp::now()),
            token: Token::Working,
        },
        ..Status::nothing()
    });
    let shell = super::tests::open_on(core, fixture);
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    assert!(enabled(&window, Id::SyncNow), "the status turned it on");

    shell.send_input(Msg::Action(Id::Preferences));
    let dialog = shell.model().preferences.widget().clone();
    wait_until("the dialog", || {
        shell.process_events();
        dialog.is_mapped()
    });
    wait_for_frames(&window, 2);
    let sync_now = all_of::<gtk::Button>(&dialog)
        .into_iter()
        .find(|button| button.icon_name().as_deref() == Some("view-refresh-symbolic"))
        .expect("Sync Now on the account's page");
    assert!(sync_now.is_sensitive());
    assert_eq!(script.on.sync_now.times(), 0);

    sync_now.emit_clicked();
    wait_until("the cycle that was asked for", || {
        shell.process_events();
        script.on.sync_now.times() == 1
    });
}
