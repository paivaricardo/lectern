// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The three sizes and every passage from one to the other, with an article
//! open, a search typed, a menu open and Preferences open: what the person
//! was doing stays, and the focus is never lost.

use std::time::Duration;

use relm4::{adw, gtk};

use super::tests::{open, open_connected, window_of};
use super::*;
use crate::testing::display::{resize, run_for, wait_for_frames, wait_until};
use crate::testing::widget_inspection::{find_all_descendants_by_type, find_descendant_by_type};
use crate::testing::ComponentTester;

/// The three sizes of the design: wide, medium and narrow.
const WIDE: (i32, i32, Layout) = (1400, 900, Layout::Split);
const MEDIUM: (i32, i32, Layout) = (1024, 768, Layout::Split);
const NARROW: (i32, i32, Layout) = (400, 800, Layout::Pages);

/// Every passage from one size to another, each one once, in one walk.
const WALK: [(i32, i32, Layout); 7] = [WIDE, MEDIUM, NARROW, WIDE, NARROW, MEDIUM, WIDE];

fn item(id: i64) -> OpenItem {
    OpenItem {
        id: crate::contract::ItemId(id),
        archived: false,
        liked: false,
    }
}

/// Where the keyboard is: a widget that is on screen and can be used. A focus
/// that is on nothing, or on a widget that is no longer on screen, is a focus
/// that was lost: the next key goes nowhere.
fn focus_of(window: &adw::ApplicationWindow) -> Result<gtk::Widget, String> {
    let focus = GtkWindowExt::focus(window).ok_or("the focus is on nothing")?;
    if !focus.is_mapped() {
        let mut chain = Vec::new();
        let mut at = Some(focus.clone());
        while let Some(widget) = at {
            chain.push(widget.type_().name().to_string());
            at = widget.parent();
        }
        return Err(format!("the focus is on {chain:?}, which is not on screen"));
    }
    if !focus.is_sensitive() {
        return Err(format!("the focus is on {focus:?}, which is insensitive"));
    }
    Ok(focus)
}

/// Walks the window through every size and says what was lost on the way.
/// `check` runs after each passage, with the size it came to.
fn walk(
    shell: &ComponentTester<Window>,
    window: &adw::ApplicationWindow,
    mut check: impl FnMut(&str),
) {
    let mut steps = Vec::new();
    for (width, height, layout) in WALK {
        resize(window, width, height);
        shell.process_events();
        wait_for_frames(window, 2);
        shell.process_events();
        assert_eq!(shell.model().layout, layout, "{width} x {height}");
        steps.push(format!("{width} x {height}"));
        check(&steps.join(" -> "));
    }
}

/// An article that is open, with the focus in the list, as after the arrows.
#[gtk::test]
fn an_article_open_with_the_focus_in_the_list_stays_open_and_the_focus_is_not_lost() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    shell.send_input(Msg::List(list::Output::Selected(Some(item(7)))));
    shell.send_input(Msg::Reader(reader::Output::Titled(
        "A long way home".into(),
    )));
    shell.process_events();
    let list = shell.model().list.widget().clone();
    let button = find_all_descendants_by_type::<gtk::MenuButton>(&list)
        .into_iter()
        .next()
        .expect("a button in the header of the list");
    button.grab_focus();
    wait_until("the focus", || focus_of(&window).is_ok());

    walk(&shell, &window, |path| {
        assert_eq!(shell.model().item, Some(item(7)), "{path}: the article");
        assert!(focus_of(&window).is_ok(), "{path}: {:?}", focus_of(&window));
    });
}

/// The first widget of `root` that a person can put the keyboard on: it is on
/// screen's tree, visible, used and focusable.
fn first_that_takes_the_focus(root: &gtk::Widget) -> Option<gtk::Widget> {
    if !root.is_visible() || !root.is_sensitive() {
        return None;
    }
    if root.is_focusable() && root.can_target() {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(found) = first_that_takes_the_focus(&widget) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

/// What a person puts the keyboard on in a pane: found by what it does (it
/// takes the focus), not by where a screen put it, so that the tests go on
/// when the real screens come: a row of the sidebar, the rows of the list, the
/// scrolled area of the article. A pane that has nothing of the kind yet (the
/// sketches of the first stage) gets a button, in the place that its content
/// leaves for one.
fn what_takes_the_focus_in(pane: &adw::ToolbarView, label: &str) -> gtk::Widget {
    let content = pane.content().expect("a content");
    if let Some(found) = first_that_takes_the_focus(&content) {
        return found;
    }
    let button = gtk::Button::with_label(label);
    if let Some(overlay) = content.downcast_ref::<gtk::Overlay>() {
        overlay.add_overlay(&button);
    } else if let Some(container) = content.downcast_ref::<gtk::Box>() {
        container.append(&button);
    } else {
        panic!("{content:?} has nothing that takes the focus and no place for a button");
    }
    button.upcast()
}

fn sections_button(shell: &ComponentTester<Window>) -> gtk::Widget {
    what_takes_the_focus_in(shell.model().sections.widget(), "a section")
}

fn reader_button(shell: &ComponentTester<Window>) -> gtk::Widget {
    what_takes_the_focus_in(shell.model().reader.widget(), "the article")
}

fn focus(window: &adw::ApplicationWindow, button: &impl IsA<gtk::Widget>) {
    let button = button.upcast_ref::<gtk::Widget>();
    button.grab_focus();
    wait_until("the focus", || {
        button.has_focus() && focus_of(window).is_ok()
    });
}

#[gtk::test]
fn back_through_the_pages_never_leaves_the_focus_on_a_page_that_went_away() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);
    let article = reader_button(&shell);
    // The pages of this stage have nothing to take the focus but their headers:
    // the list has its buttons, the sections a row.
    sections_button(&shell);
    shell.send_input(Msg::ShowPage(Page::Reader));
    shell.process_events();
    wait_for_frames(&window, 2);
    focus(&window, &article);

    for (step, page) in [("Back", Page::List), ("Back again", Page::Sections)] {
        shell.send_input(Msg::Action(Id::Back));
        shell.process_events();
        wait_for_frames(&window, 2);
        shell.process_events();
        assert_eq!(shell.model().page, page, "{step}");
        assert!(focus_of(&window).is_ok(), "{step}: {:?}", focus_of(&window));
    }
}

/// How many times the window asked the list for the keyboard. The list answers
/// it with its rows (TAR-067); here it is the message that is proved.
fn asked(shell: &ComponentTester<Window>) -> usize {
    shell.model().list_asked.get()
}

/// Where the focus is, among the three panes: the name of the one that holds it.
fn pane_of_the_focus(shell: &ComponentTester<Window>, window: &adw::ApplicationWindow) -> String {
    let Some(focus) = GtkWindowExt::focus(window) else {
        return "nowhere".to_owned();
    };
    let model = shell.model();
    for (name, pane) in [
        ("the sections", model.sections.widget()),
        ("the list", model.list.widget()),
        ("the reader", model.reader.widget()),
    ] {
        if focus.is_ancestor(pane) {
            return name.to_owned();
        }
    }
    format!("somewhere else, {focus:?}")
}

#[gtk::test]
fn a_section_that_is_entered_over_the_list_closes_its_pane_and_asks_the_list_for_the_keyboard() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1024, 768);
    let section = sections_button(&shell);
    reader_button(&shell);
    shell.send_input(Msg::Action(Id::ToggleSidebar));
    shell.process_events();
    wait_for_frames(&window, 2);
    focus(&window, &section);
    assert_eq!(pane_of_the_focus(&shell, &window), "the sections");
    let before = asked(&shell);

    shell.send_input(Msg::Sections(sections::Output::Entered));
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();

    assert!(!shell.model().layouts.outer_split.shows_sidebar());
    wait_until("the list to be asked for the keyboard", || {
        shell.process_events();
        asked(&shell) == before + 1
    });
}

/// The first review saw the focus go to the reader when the pane closed: the
/// toolkit moves it as it likes when the pane that has it goes away. The test
/// makes it do so, and the window still says where the focus goes.
#[gtk::test]
fn a_section_that_is_entered_asks_the_list_for_the_keyboard_after_the_toolkit_moved_the_focus() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1024, 768);
    let section = sections_button(&shell);
    let article = reader_button(&shell);
    shell.send_input(Msg::Action(Id::ToggleSidebar));
    shell.process_events();
    wait_for_frames(&window, 2);
    focus(&window, &section);
    let before = asked(&shell);
    let moved = std::rc::Rc::new(std::cell::Cell::new(false));
    let by_the_toolkit = std::rc::Rc::clone(&moved);
    shell
        .model()
        .layouts
        .outer_split
        .connect_show_sidebar_notify(move |split| {
            if !split.shows_sidebar() {
                by_the_toolkit.set(article.grab_focus());
            }
        });

    shell.send_input(Msg::Sections(sections::Output::Entered));
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();
    // The toolkit gave the focus to the article as the pane went away, and the
    // window asked the list for it after that: the request is the last word.
    wait_until("the list to be asked for the keyboard", || {
        shell.process_events();
        asked(&shell) == before + 1
    });
    assert!(moved.get(), "the toolkit's move was made before");
}

#[gtk::test]
fn a_section_that_is_only_passed_by_leaves_its_pane_open_and_the_focus_in_it() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1024, 768);
    let section = sections_button(&shell);
    shell.send_input(Msg::Action(Id::ToggleSidebar));
    shell.process_events();
    wait_for_frames(&window, 2);
    focus(&window, &section);
    let before = asked(&shell);

    shell.send_input(Msg::Sections(sections::Output::ViewChosen {
        view: View::Liked,
        name: "Favorites".to_owned(),
    }));
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();

    assert!(shell.model().layouts.outer_split.shows_sidebar());
    assert_eq!(pane_of_the_focus(&shell, &window), "the sections");
    assert_eq!(asked(&shell), before, "the list was left alone");
}

#[gtk::test]
fn a_section_that_is_entered_in_the_narrow_window_goes_to_the_list_and_asks_it_for_the_keyboard() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);
    let section = sections_button(&shell);
    shell.send_input(Msg::ShowPage(Page::Sections));
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();
    focus(&window, &section);
    assert_eq!(shell.model().page, Page::Sections);
    let before = asked(&shell);

    shell.send_input(Msg::Sections(sections::Output::Entered));
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();

    assert_eq!(shell.model().page, Page::List);
    wait_until("the list to be asked for the keyboard", || {
        shell.process_events();
        asked(&shell) > before
    });
}

#[gtk::test]
fn the_focus_in_the_sections_goes_on_when_the_window_gets_narrow_and_wide_again() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let section = sections_button(&shell);
    focus(&window, &section);

    let mut known = asked(&shell);
    walk(&shell, &window, |path| {
        // Where the list is the page on screen the window asks it for the
        // keyboard, and the list has the last word. The sections are waited
        // for first, for the frames of a passage.
        wait_until("the focus, or the list to be asked for it", || {
            shell.process_events();
            asked(&shell) > known || focus_of(&window).is_ok()
        });
        let now = asked(&shell);
        if now > known {
            known = now;
            return;
        }
        // The sections are a page of their own when narrow: the person was
        // there, and the window lands on the list, so the focus has to move
        // with it.
        assert!(focus_of(&window).is_ok(), "{path}: {:?}", focus_of(&window));
    });
}

#[gtk::test]
fn the_focus_in_the_reader_goes_on_through_every_passage_with_an_article_open() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let article = reader_button(&shell);
    shell.send_input(Msg::List(list::Output::Selected(Some(item(7)))));
    shell.process_events();
    focus(&window, &article);

    walk(&shell, &window, |path| {
        assert!(focus_of(&window).is_ok(), "{path}: {:?}", focus_of(&window));
    });
    assert!(article.is_mapped());
}

#[gtk::test]
fn a_search_that_is_typed_keeps_its_text_its_cursor_and_the_focus_through_every_passage() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    shell.model().list.emit(list::Input::Action(Id::Search));
    shell.process_events();
    wait_for_frames(&window, 1);
    let list = shell.model().list.widget().clone();
    let entry: gtk::SearchEntry = find_descendant_by_type(&list).expect("the search entry");
    entry.grab_focus();
    entry.set_text("rust async");
    wait_for_frames(&window, 1);
    entry.set_position(4);
    wait_for_frames(&window, 1);
    shell.send_input(Msg::List(list::Output::Searching(Some(
        "rust async".into(),
    ))));
    shell.process_events();
    let before = asked(&shell);

    walk(&shell, &window, |path| {
        assert_eq!(asked(&shell), before, "{path}: the list was asked for it");
        assert_eq!(entry.text(), "rust async", "{path}: the text");
        wait_until("the cursor where it was", || entry.position() == 4);
        let focus = focus_of(&window).unwrap_or_else(|error| panic!("{path}: {error}"));
        assert!(
            focus.is_ancestor(&entry),
            "{path}: the focus left the entry"
        );
        assert_eq!(
            shell.model().search.as_deref(),
            Some("rust async"),
            "{path}"
        );
    });
}

#[gtk::test]
fn a_menu_that_is_open_when_the_window_changes_size_leaves_the_focus_on_something_usable() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let list = shell.model().list.widget().clone();
    let button = find_all_descendants_by_type::<gtk::MenuButton>(&list)
        .into_iter()
        .find(|button| button.icon_name().as_deref() == Some("open-menu-symbolic"))
        .expect("the main menu button");
    let popover = button.popover().expect("the popover");

    for (width, height, layout) in WALK {
        shell.send_input(Msg::Action(Id::MainMenu));
        shell.process_events();
        wait_until("the menu", || popover.is_mapped());
        let path = format!("{width} x {height}, with the menu open");
        resize(&window, width, height);
        shell.process_events();
        wait_for_frames(&window, 2);
        shell.process_events();
        assert_eq!(shell.model().layout, layout, "{path}");
        // The menu is open or closed, as GTK decides when its button moves;
        // either way the keyboard is somewhere that can be used.
        assert!(focus_of(&window).is_ok(), "{path}: {:?}", focus_of(&window));
        popover.popdown();
        shell.process_events();
        wait_for_frames(&window, 1);
        shell.process_events();
        assert!(
            focus_of(&window).is_ok(),
            "{path}, closed: {:?}",
            focus_of(&window)
        );
    }
}

#[gtk::test]
fn preferences_open_through_every_passage_stays_open_and_the_focus_returns_when_it_closes() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let list = shell.model().list.widget().clone();
    let button = find_all_descendants_by_type::<gtk::MenuButton>(&list)
        .into_iter()
        .next()
        .expect("a button in the header of the list");
    button.grab_focus();
    shell.send_input(Msg::Action(Id::Preferences));
    let dialog = shell.model().preferences.widget().clone();
    wait_until("the dialog", || {
        shell.process_events();
        dialog.is_mapped()
    });

    walk(&shell, &window, |path| {
        assert!(dialog.is_mapped(), "{path}: the dialog stays open");
        assert!(
            window.visible_dialog().is_some_and(
                |open| open.upcast_ref::<gtk::Widget>() == dialog.upcast_ref::<gtk::Widget>()
            ),
            "{path}"
        );
        let focus = focus_of(&window).unwrap_or_else(|error| panic!("{path}: {error}"));
        assert!(
            focus.is_ancestor(&dialog),
            "{path}: the focus is in the dialog"
        );
    });

    dialog.close();
    wait_until("the dialog to close", || {
        shell.process_events();
        window.visible_dialog().is_none()
    });
    // The window waits for the frames of a passage before it gives the focus.
    wait_until("the focus after it closes", || {
        shell.process_events();
        focus_of(&window).is_ok()
    });
}

#[gtk::test]
fn a_dialog_that_closes_after_the_window_got_narrow_gives_the_focus_to_the_page_on_screen() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let list = shell.model().list.widget().clone();
    let button = find_all_descendants_by_type::<gtk::MenuButton>(&list)
        .into_iter()
        .next()
        .expect("a button in the header of the list");
    button.grab_focus();
    shell.send_input(Msg::List(list::Output::Selected(Some(item(7)))));
    shell.send_input(Msg::Action(Id::Preferences));
    let dialog = shell.model().preferences.widget().clone();
    wait_until("the dialog", || {
        shell.process_events();
        dialog.is_mapped()
    });

    // The window narrows with an article open, so it lands on the reader: the
    // button that the dialog will give the focus back to is on a page that
    // is not on screen.
    resize(&window, 400, 800);
    shell.process_events();
    dialog.close();
    wait_until("the dialog to close", || {
        shell.process_events();
        window.visible_dialog().is_none()
    });
    // The button is waited for, for the frames of a passage.
    wait_until("the focus on the page that shows", || {
        shell.process_events();
        focus_of(&window).is_ok()
    });
    assert_eq!(shell.model().page, Page::Reader);
}

/// A key typed on the display, with the focus somewhere in the page that shows.
#[gtk::test]
fn alt_left_goes_back_one_page_and_only_one_each_time() {
    use crate::testing::display::press;
    use gtk::gdk::{Key, ModifierType};

    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);
    let article = reader_button(&shell);
    sections_button(&shell);
    shell.send_input(Msg::ShowPage(Page::Reader));
    shell.process_events();
    wait_for_frames(&window, 2);
    focus(&window, &article);
    assert_eq!(shell.model().page, Page::Reader);

    press(Key::Left, ModifierType::ALT_MASK);
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();
    assert_eq!(shell.model().page, Page::List, "one press, one page");

    press(Key::Left, ModifierType::ALT_MASK);
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();
    assert_eq!(shell.model().page, Page::Sections);

    // On the first page there is nowhere to go back to: the key does nothing.
    press(Key::Left, ModifierType::ALT_MASK);
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();
    assert_eq!(shell.model().page, Page::Sections);
    assert!(focus_of(&window).is_ok(), "{:?}", focus_of(&window));
}

/// Every widget that Tab reaches from where the focus is, in order, until it
/// comes back to the first. `through` is where Tab is pressed: a window, or a
/// popover that holds it.
fn tab_around(window: &adw::ApplicationWindow, through: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut reached: Vec<gtk::Widget> = Vec::new();
    for _ in 0..60 {
        if !through.child_focus(gtk::DirectionType::TabForward) {
            break;
        }
        let Some(focus) = GtkWindowExt::focus(window) else {
            break;
        };
        if reached.first() == Some(&focus) {
            break;
        }
        reached.push(focus);
    }
    reached
}

#[gtk::test]
fn main_menu_is_reached_with_the_keyboard_the_style_and_every_item() {
    let shell = open_connected();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let list = shell.model().list.widget().clone();
    let button = find_all_descendants_by_type::<gtk::MenuButton>(&list)
        .into_iter()
        .find(|button| button.icon_name().as_deref() == Some("open-menu-symbolic"))
        .expect("the main menu button");
    let popover = button.popover().expect("the popover");

    shell.send_input(Msg::Action(Id::MainMenu));
    shell.process_events();
    wait_until("the menu", || popover.is_mapped());
    wait_for_frames(&window, 2);

    let reached = tab_around(&window, popover.upcast_ref());
    let items = reached
        .iter()
        .filter(|widget| widget.type_().name() == "GtkModelButton")
        .count();
    assert_eq!(
        items, 4,
        "Sync Now, Preferences, Keyboard Shortcuts and About Lectern: {reached:?}"
    );

    // The three styles are one group: one stop for Tab, and the arrows go from
    // one to the next, as in any group of radio buttons.
    let stops: Vec<_> = reached
        .iter()
        .filter(|widget| widget.is::<gtk::CheckButton>())
        .collect();
    assert_eq!(stops.len(), 1, "the group is one stop: {reached:?}");
    let switcher = find_descendant_by_css_class(&popover, "style-switcher");
    stops[0].grab_focus();
    wait_until("the focus on the style", || stops[0].has_focus());
    let mut seen = vec![stops[0].clone()];
    for _ in 0..2 {
        assert!(
            switcher.child_focus(gtk::DirectionType::Right),
            "an arrow moves on"
        );
        let focus = GtkWindowExt::focus(&window).expect("the focus");
        assert!(focus.is::<gtk::CheckButton>(), "{focus:?}");
        assert!(!seen.contains(&focus), "a style that was not reached yet");
        seen.push(focus);
    }
    assert_eq!(seen.len(), 3, "the three styles are reached");
}

/// The first widget under `root` with the style class `class`.
fn find_descendant_by_css_class(root: &impl IsA<gtk::Widget>, class: &str) -> gtk::Widget {
    fn walk(widget: &gtk::Widget, class: &str) -> Option<gtk::Widget> {
        if widget.has_css_class(class) {
            return Some(widget.clone());
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            if let Some(found) = walk(&next, class) {
                return Some(found);
            }
            child = next.next_sibling();
        }
        None
    }
    walk(root.upcast_ref(), class).unwrap_or_else(|| panic!("a widget with the class {class}"))
}

#[gtk::test]
fn tab_goes_through_the_three_panes_of_the_wide_window_and_the_page_of_the_narrow_one() {
    let shell = open();
    let window = window_of(&shell);
    let sections_button = sections_button(&shell);
    let reader_button = reader_button(&shell);
    shell.send_input(Msg::List(list::Output::Selected(Some(item(7)))));
    shell.process_events();

    resize(&window, 1400, 900);
    shell.process_events();
    wait_for_frames(&window, 2);
    sections_button.grab_focus();
    wait_until("the focus", || sections_button.has_focus());
    let reached = tab_around(&window, window.upcast_ref());
    let sections = shell.model().sections.widget().clone();
    let list = shell.model().list.widget().clone();
    let reader = shell.model().reader.widget().clone();
    for (name, pane) in [
        ("sections", &sections),
        ("list", &list),
        ("reader", &reader),
    ] {
        assert!(
            reached.iter().any(|widget| widget.is_ancestor(pane)),
            "Tab reaches the {name} when the panes are side by side: {reached:?}"
        );
    }
    assert!(reached.contains(reader_button.upcast_ref::<gtk::Widget>()));

    // Narrow, only the page that shows is reached: nothing of the others.
    resize(&window, 400, 800);
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();
    let page = match shell.model().page {
        Page::Sections => sections,
        Page::List => list,
        Page::Reader => reader,
    };
    let reached = tab_around(&window, window.upcast_ref());
    assert!(!reached.is_empty(), "Tab reaches something");
    assert!(
        reached.iter().all(|widget| widget.is_ancestor(&page)),
        "only the page on screen is reached: {reached:?}"
    );
    let _ = sections_button;
}

/// The two breakpoints of the design (`shell.md`): at 1180 sp the sections
/// pane overlays the list, at 860 sp the window shows one page at a time. At
/// the width itself the narrower arrangement is already on ("max-width").
#[gtk::test]
fn the_breakpoints_are_where_the_design_puts_them() {
    let shell = open();
    let window = window_of(&shell);
    let outer = shell.model().layouts.outer_split.clone();

    // Only the last breakpoint that matches applies, and the sections pane is
    // not on screen in the pages: its state there means nothing.
    for (width, overlaid, layout) in [
        (1181, Some(false), Layout::Split),
        (1180, Some(true), Layout::Split),
        (861, Some(true), Layout::Split),
        (860, None, Layout::Pages),
        (500, None, Layout::Pages),
    ] {
        resize(&window, width, 800);
        shell.process_events();
        wait_for_frames(&window, 2);
        shell.process_events();
        if let Some(overlaid) = overlaid {
            assert_eq!(outer.is_collapsed(), overlaid, "{width} sp: the sections");
        }
        assert_eq!(shell.model().layout, layout, "{width} sp: the arrangement");
    }
}

/// While a dialog is open its own focus is its business: the window does not
/// move the focus to a pane behind it.
#[gtk::test]
fn the_window_leaves_the_focus_to_a_dialog_that_is_open() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    shell.send_input(Msg::Action(Id::Preferences));
    let dialog = shell.model().preferences.widget().clone();
    wait_until("the dialog", || {
        shell.process_events();
        dialog.is_mapped()
    });
    GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);

    shell.send_input(Msg::CheckFocus);
    shell.process_events();
    wait_for_frames(&window, 1);

    let behind = [
        shell.model().sections.widget().clone(),
        shell.model().list.widget().clone(),
        shell.model().reader.widget().clone(),
    ];
    let focus = GtkWindowExt::focus(&window);
    assert!(
        !focus
            .as_ref()
            .is_some_and(|focus| behind.iter().any(|pane| focus.is_ancestor(pane))),
        "the focus went to a pane behind the dialog: {focus:?}"
    );
}

/// With nothing open and the focus cleared, the window gives it back to a pane
/// that is on screen, whenever it is asked.
#[gtk::test]
fn the_window_gives_the_focus_back_when_it_was_cleared_with_no_dialog_open() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let section = sections_button(&shell);
    focus(&window, &section);

    GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
    shell.process_events();
    wait_for_frames(&window, 1);
    shell.process_events();

    assert!(focus_of(&window).is_ok(), "{:?}", focus_of(&window));
}

/// The arrows walk the sections, and each one shows its list: the focus stays
/// where the person is, also when the panes are side by side and nothing is in
/// the way of the window moving it to the list.
#[gtk::test]
fn walking_the_sections_in_the_wide_window_leaves_the_focus_in_them() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let section = sections_button(&shell);
    focus(&window, &section);

    shell.send_input(Msg::Sections(sections::Output::ViewChosen {
        view: View::Liked,
        name: "Favorites".to_owned(),
    }));
    for _ in 0..5 {
        shell.process_events();
        wait_for_frames(&window, 1);
    }

    assert_eq!(pane_of_the_focus(&shell, &window), "the sections");
}

// --- What the person had, kept through the crossings ----------------------------

/// The place of the reading is the person's: the focus goes to the scrolled
/// area of the article and never to the text in it, which GTK would scroll to.
#[gtk::test]
fn the_place_of_the_reading_stays_through_every_passage_and_the_text_never_takes_the_focus() {
    use super::rules_tests::article_in_the_reader;

    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let (article, text) = article_in_the_reader(&shell, &window, 600.0);
    shell.send_input(Msg::List(list::Output::Selected(Some(item(7)))));
    shell.process_events();
    article.grab_focus();
    wait_until("the focus on the article", || article.has_focus());

    walk(&shell, &window, |path| {
        assert!(!text.has_focus(), "{path}: the text took the focus");
        assert_eq!(article.vadjustment().value(), 600.0, "{path}: the place");
        // One page for the article, when narrow.
        if shell.model().layout == Layout::Pages {
            shell.send_input(Msg::ShowPage(Page::Reader));
            shell.process_events();
            wait_for_frames(&window, 2);
            shell.process_events();
            assert!(!text.has_focus(), "{path}: the text took the focus");
            assert_eq!(article.vadjustment().value(), 600.0, "{path}: the place");
        }
    });
}

/// On the page of the article with the focus lost and no place to go back to,
/// the window gives the focus to the scrolled area, and the text stays out.
#[gtk::test]
fn the_page_of_the_article_takes_the_focus_in_its_scrolled_area_and_not_in_its_text() {
    use super::rules_tests::article_in_the_reader;

    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);
    shell.send_input(Msg::ShowPage(Page::Reader));
    shell.process_events();
    wait_for_frames(&window, 2);
    let (article, text) = article_in_the_reader(&shell, &window, 600.0);

    shell.model().place.set(None::<&gtk::Widget>);
    GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
    shell.send_input(Msg::CheckFocus);
    shell.process_events();

    wait_until("the focus on the article", || article.has_focus());
    assert!(!text.has_focus(), "the text took the focus");
    assert_eq!(article.vadjustment().value(), 600.0, "the place");
}

/// The narrow window turns the page, and GTK gives the page that comes a button
/// of its header: the first arrow would go from there into the text, scroll to
/// its start, and the place would be lost.
#[gtk::test]
fn enter_in_the_narrow_window_takes_the_focus_to_the_article_and_the_place_stays() {
    use super::rules_tests::article_in_the_reader;

    let shell = open();
    let window = window_of(&shell);
    resize(&window, 400, 800);
    shell.send_input(Msg::ShowPage(Page::Reader));
    shell.process_events();
    wait_for_frames(&window, 2);
    let (article, text) = article_in_the_reader(&shell, &window, 600.0);
    shell.send_input(Msg::ShowPage(Page::List));
    shell.process_events();
    wait_for_frames(&window, 2);
    let list = shell.model().list.widget().clone();
    super::focus::into(&list);
    wait_until("the focus in the list", || {
        GtkWindowExt::focus(&window).is_some_and(|focus| focus.is_ancestor(&list))
    });

    shell.send_input(Msg::List(list::Output::Activated(item(3).id)));

    wait_until("the focus on the article", || {
        shell.process_events();
        article.has_focus()
    });
    wait_for_frames(&window, 2);
    shell.process_events();
    assert_eq!(shell.model().page, Page::Reader);
    assert!(article.has_focus(), "{:?}", focus_of(&window));
    assert!(!text.has_focus(), "the text took the focus");
    assert_eq!(article.vadjustment().value(), 600.0, "the place");
}

/// Enter on an article that the library is still reading: there is nothing to
/// take the focus yet, and the arrows would go on in the list or in a header.
#[gtk::test]
fn an_article_that_comes_after_enter_takes_the_focus_when_it_comes() {
    use super::rules_tests::article_in_the_reader;

    for (width, height) in [(1400, 900), (400, 800)] {
        let shell = open();
        let window = window_of(&shell);
        resize(&window, width, height);
        shell.send_input(Msg::ShowPage(Page::Reader));
        shell.process_events();
        wait_for_frames(&window, 2);
        let (article, _) = article_in_the_reader(&shell, &window, 600.0);
        // The article goes before the page does, and the focus leaves it for a
        // button: the window may give the focus to the article that has come
        // when the page is mapped, as late as a slow machine likes, and the
        // narrow page gives back to the person the widget that had the focus
        // when it went, the article that is gone or not.
        article.set_visible(false);
        focus(&window, &reader_button(&shell));
        shell.send_input(Msg::ShowPage(Page::List));
        shell.process_events();
        wait_for_frames(&window, 2);
        super::focus::into(shell.model().list.widget());

        shell.send_input(Msg::List(list::Output::Activated(item(3).id)));
        shell.process_events();
        wait_for_frames(&window, 3);
        assert!(!article.has_focus(), "{width}: it is not there");
        if width == 400 {
            focus(&window, &reader_button(&shell));
        }
        run_for(Duration::from_millis(200));
        article.set_visible(true);

        wait_until("the focus on the article", || {
            shell.process_events();
            article.has_focus()
        });
        assert_eq!(article.vadjustment().value(), 600.0, "{width}: the place");
    }
}

#[gtk::test]
fn an_article_that_comes_after_the_person_went_elsewhere_leaves_the_focus_there() {
    use super::rules_tests::article_in_the_reader;

    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let (article, _) = article_in_the_reader(&shell, &window, 600.0);
    article.set_visible(false);
    super::focus::into(shell.model().list.widget());
    shell.send_input(Msg::List(list::Output::Activated(item(3).id)));
    shell.process_events();

    let elsewhere = sections_button(&shell);
    focus(&window, &elsewhere);
    article.set_visible(true);

    run_for(Duration::from_millis(400));
    assert!(elsewhere.has_focus(), "{:?}", focus_of(&window));
}

#[gtk::test]
fn the_pane_that_was_hidden_with_f9_stays_hidden_when_the_window_gets_wider_again() {
    let shell = open();
    let window = window_of(&shell);
    let outer = shell.model().layouts.outer_split.clone();
    resize(&window, 1400, 900);
    assert!(outer.shows_sidebar(), "the sections are shown at the start");

    shell.send_input(Msg::Action(Id::ToggleSidebar));
    shell.process_events();
    assert!(!outer.shows_sidebar(), "F9 hid them");

    for width in [1100, 700, 1100, 1400] {
        resize(&window, width, 800);
        shell.process_events();
        wait_for_frames(&window, 2);
        shell.process_events();
    }
    assert!(
        !outer.shows_sidebar(),
        "still hidden, as the person left them"
    );

    // And the other way round: shown, then over the list, then shown again.
    shell.send_input(Msg::Action(Id::ToggleSidebar));
    shell.process_events();
    assert!(outer.shows_sidebar());
    for width in [1100, 1400] {
        resize(&window, width, 800);
        shell.process_events();
        wait_for_frames(&window, 2);
        shell.process_events();
    }
    assert!(outer.shows_sidebar(), "shown again");
}

#[gtk::test]
fn the_pane_that_the_person_opened_over_the_list_does_not_become_the_choice_for_the_wide_window() {
    let shell = open();
    let window = window_of(&shell);
    let outer = shell.model().layouts.outer_split.clone();
    resize(&window, 1100, 800);
    shell.process_events();
    wait_for_frames(&window, 2);
    assert!(outer.is_collapsed());
    shell.send_input(Msg::Action(Id::ToggleSidebar));
    shell.process_events();
    assert!(outer.shows_sidebar(), "over the list");

    resize(&window, 1400, 900);
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();
    assert!(
        outer.shows_sidebar(),
        "wide, the sections are there as they were"
    );

    // Hidden over the list again, and wide again: the wide choice was kept.
    resize(&window, 1100, 800);
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();
    shell.send_input(Msg::Action(Id::ToggleSidebar));
    shell.process_events();
    shell.send_input(Msg::Action(Id::ToggleSidebar));
    shell.process_events();
    resize(&window, 1400, 900);
    shell.process_events();
    wait_for_frames(&window, 2);
    shell.process_events();
    assert!(outer.shows_sidebar());
}

#[gtk::test]
fn the_list_is_asked_for_the_keyboard_at_the_start_and_when_the_focus_is_lost_in_its_turn() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    assert_eq!(asked(&shell), 1, "at the start");

    // Where the focus is usable, nobody is asked.
    let section = sections_button(&shell);
    focus(&window, &section);
    shell.send_input(Msg::CheckFocus);
    shell.process_events();
    assert_eq!(asked(&shell), 1, "the focus is usable");

    // Lost, with nowhere that the person had it to go back to: the list's turn.
    shell.model().place.set(None::<&gtk::Widget>);
    GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
    shell.send_input(Msg::CheckFocus);
    shell.process_events();
    assert!(asked(&shell) > 1, "the list was asked for the keyboard");
}

/// Lost, with the place that the person had on screen: back there, and the
/// list is left alone.
#[gtk::test]
fn the_focus_that_is_lost_goes_back_to_where_the_person_had_it() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let section = sections_button(&shell);
    focus(&window, &section);
    let before = asked(&shell);

    GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
    shell.send_input(Msg::CheckFocus);
    shell.process_events();

    assert!(section.has_focus(), "back on the button");
    assert_eq!(asked(&shell), before, "the list was left alone");
}

#[gtk::test]
fn the_page_of_the_list_is_named_by_the_section_that_the_sections_name() {
    let shell = open();
    shell.send_input(Msg::Sections(sections::Output::Renamed(
        "Long Reads".to_owned(),
    )));
    shell.process_events();

    let titles: Vec<String> = shell
        .model()
        .layouts
        .list_pages()
        .iter()
        .map(|page| page.title().to_string())
        .collect();
    assert_eq!(titles, ["Long Reads", "Long Reads"]);
}

#[gtk::test]
fn opening_the_app_again_brings_the_window_to_the_front() {
    let shell = open();
    let window = window_of(&shell);
    window.set_visible(false);
    assert!(!window.is_visible());

    relm4::main_application().activate();
    shell.process_events();

    assert!(window.is_visible(), "presented by the activation");
}
