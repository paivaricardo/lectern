// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Proofs of the libadwaita and GTK behavior that the shell relies on, made
//! on stand-in panes, on the real two arrangements of `window::layouts`.
//!
//! Each test is also a lesson: what it asserts is what the screens may count
//! on, and the ones named `…_is_lost…` or `…_jumps…` pin down a trap, so that
//! a newer libadwaita that fixes it makes the test fail and the plan
//! (`plans/TAR-064.md`) get corrected.
//!
//! Every window here waits for frames, and on Broadway a frame takes a second
//! (see [`wait_for_frames`]): a test of this file lasts a few seconds.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use relm4::{adw, gtk};

use super::display::{
    resize, start_application, wait_for_frames, wait_until, with_animations, CloseWindows,
};
use super::widget_inspection::{find_all_descendants_by_type, find_descendant_by_type};
use crate::contract::{Layout, Page};
use crate::window::layouts::{self, Layouts};

/// Rows of the list of the proof: enough to scroll far.
const ROWS: u32 = 300;

/// A pane of the proof: a toolbar view with a header bar and a body, as the
/// real panes are.
fn pane(title: &str, body: &impl IsA<gtk::Widget>) -> adw::ToolbarView {
    let pane = adw::ToolbarView::new();
    pane.add_top_bar(
        &adw::HeaderBar::builder()
            .title_widget(&adw::WindowTitle::new(title, ""))
            .build(),
    );
    pane.set_content(Some(body));
    pane
}

/// The three stand-in panes, in a window with the real arrangements and
/// breakpoints.
struct Shell {
    _windows: CloseWindows,
    window: adw::ApplicationWindow,
    layouts: Layouts,
    sections: adw::ToolbarView,
    list: adw::ToolbarView,
    reader: adw::ToolbarView,
    list_view: gtk::ListView,
    scroller: gtk::ScrolledWindow,
    selection: gtk::SingleSelection,
    entry: gtk::Entry,
}

impl Shell {
    fn new() -> Self {
        let app = start_application();

        let model = gtk::StringList::new(&[]);
        for row in 0..ROWS {
            model.append(&format!("Article {row}"));
        }
        let selection = gtk::SingleSelection::new(Some(model));
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let label = gtk::Label::new(None);
            label.set_xalign(0.0);
            label.set_margin_top(12);
            label.set_margin_bottom(12);
            item.set_child(Some(&label));
        });
        factory.connect_bind(|_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let text = item.item().and_downcast::<gtk::StringObject>();
            if let (Some(label), Some(text)) = (item.child().and_downcast::<gtk::Label>(), text) {
                label.set_label(&text.string());
            }
        });
        let list_view = gtk::ListView::new(Some(selection.clone()), Some(factory));
        list_view.add_css_class("navigation-sidebar");
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list_view)
            .vexpand(true)
            .build();
        let list = pane("Inbox", &scroller);

        let sections = pane("Sections", &gtk::Label::new(Some("sections")));

        let entry = gtk::Entry::new();
        let reader = pane("Reader", &entry);

        let layouts = Layouts::new();
        layouts.place(&sections, &list, &reader);

        let window = adw::ApplicationWindow::new(&app);
        window.set_width_request(layouts::MIN_WIDTH);
        window.set_height_request(layouts::MIN_HEIGHT);
        window.set_content(Some(&layouts.view));
        layouts.add_breakpoints(&window);

        Self {
            _windows: CloseWindows,
            window,
            layouts,
            sections,
            list,
            reader,
            list_view,
            scroller,
            selection,
            entry,
        }
    }

    /// Opens the window at a size, and waits for the layout that goes with it.
    fn show_at(&self, width: i32, height: i32) {
        self.window.set_default_size(width, height);
        self.window.present();
        wait_until("the window to open", || self.window.is_mapped());
        resize(&self.window, width, height);
    }

    /// Switches the arrangement, as the narrow breakpoint does. The children
    /// change parents at once; what needs a frame, such as a size, is waited
    /// for by the test.
    fn switch_to(&self, name: &str) {
        self.layouts.view.set_layout_name(name);
    }

    fn focused(&self) -> Option<gtk::Widget> {
        GtkWindowExt::focus(&self.window)
    }

    /// Waits until the list has been laid out and can scroll.
    fn wait_for_the_list(&self) {
        wait_until("the list to be laid out", || {
            let adjustment = self.scroller.vadjustment();
            adjustment.upper() > adjustment.page_size() * 2.0
        });
    }
}

/// The ancestors of a widget, nearest first, as their type names.
fn ancestry(widget: &impl IsA<gtk::Widget>) -> Vec<String> {
    let mut names = Vec::new();
    let mut parent = widget.parent();
    while let Some(widget) = parent {
        names.push(widget.type_().name().to_string());
        parent = widget.parent();
    }
    names
}

/// Whether `widget` is `ancestor` or inside it.
fn is_inside(widget: &impl IsA<gtk::Widget>, ancestor: &impl IsA<gtk::Widget>) -> bool {
    widget.is_ancestor(ancestor) || widget.upcast_ref::<gtk::Widget>() == ancestor.upcast_ref()
}

#[gtk::test]
fn the_window_takes_the_arrangements_of_the_shell_spec_at_each_width() {
    let shell = Shell::new();
    shell.show_at(1400, 900);

    // Wide: three panes side by side, the sections pane 296 sp, the list
    // 0.35 of the rest up to 400 (shell.md, "Grid and spacing": 386 sp).
    assert_eq!(shell.layouts.layout(), Layout::Split);
    assert!(!shell.layouts.outer_split.is_collapsed());
    assert_eq!(shell.sections.width(), 296);
    assert_eq!(shell.list.width(), 386);

    // Medium: the sections pane becomes an overlay and the list takes 0.35 of
    // the whole window (358 sp).
    resize(&shell.window, 1024, 768);
    assert_eq!(shell.layouts.layout(), Layout::Split);
    assert!(shell.layouts.outer_split.is_collapsed());
    assert_eq!(shell.list.width(), 358);

    // Narrow: the pages, each as wide as the window, one at a time.
    resize(&shell.window, 400, 800);
    assert_eq!(shell.layouts.layout(), Layout::Pages);
    assert_eq!(shell.layouts.page(), Page::Sections);
    assert_eq!(shell.sections.width(), 400);
    shell.layouts.show_page(Page::List);
    wait_for_frames(&shell.window, 1);
    assert_eq!(shell.list.width(), 400);
    shell.layouts.show_page(Page::Reader);
    wait_for_frames(&shell.window, 1);
    assert_eq!(shell.reader.width(), 400);

    // The edges: up to 1180 sp is medium, up to 860 is narrow.
    resize(&shell.window, 1181, 800);
    assert!(!shell.layouts.outer_split.is_collapsed());
    resize(&shell.window, 1180, 800);
    assert!(shell.layouts.outer_split.is_collapsed());
    resize(&shell.window, 861, 800);
    assert_eq!(shell.layouts.layout(), Layout::Split);
    resize(&shell.window, 860, 800);
    assert_eq!(shell.layouts.layout(), Layout::Pages);
}

#[gtk::test]
fn the_three_panes_are_the_same_widgets_in_both_arrangements() {
    let shell = Shell::new();
    shell.show_at(1400, 900);

    let in_split = |pane: &adw::ToolbarView| ancestry(pane);
    // The panes sit in slots, inside the split views of "split".
    assert_eq!(
        in_split(&shell.sections)[..3],
        ["AdwLayoutSlot", "AdwBin", "AdwOverlaySplitView"]
    );
    assert_eq!(
        in_split(&shell.list)[..4],
        [
            "AdwLayoutSlot",
            "AdwNavigationPage",
            "AdwBin",
            "AdwNavigationSplitView"
        ]
    );

    shell.switch_to("pages");
    assert_eq!(shell.layouts.layout(), Layout::Pages);

    // Now they sit in the nested split views of "pages": the reader in the
    // outer one, the sections and the list in the inner one, which is the
    // sidebar of the outer one.
    let reader = ancestry(&shell.reader);
    assert_eq!(
        reader[..3],
        ["AdwLayoutSlot", "AdwNavigationPage", "AdwNavigationView"]
    );
    assert!(is_inside(&shell.reader, &shell.layouts.outer_pages));
    assert!(!is_inside(&shell.reader, &shell.layouts.inner_pages));
    assert!(is_inside(&shell.list, &shell.layouts.inner_pages));
    assert!(is_inside(&shell.sections, &shell.layouts.inner_pages));
    assert!(is_inside(&shell.list, &shell.layouts.outer_pages));

    // The view still answers with the very same widgets.
    for (id, pane) in [
        (layouts::SLOT_SECTIONS, &shell.sections),
        (layouts::SLOT_LIST, &shell.list),
        (layouts::SLOT_READER, &shell.reader),
    ] {
        assert_eq!(
            shell.layouts.view.child(id).as_ref(),
            Some(pane.upcast_ref()),
            "{id}"
        );
    }

    shell.switch_to("split");
    assert!(is_inside(&shell.list, &shell.layouts.inner_split));
}

#[gtk::test]
fn selection_scroll_focus_and_text_survive_the_move_between_arrangements() {
    let shell = Shell::new();
    shell.show_at(1400, 900);
    shell.wait_for_the_list();

    shell.selection.set_selected(42);
    shell.scroller.vadjustment().set_value(1500.0);
    shell.entry.set_text("a half-written note");
    shell.entry.set_position(7);
    shell.entry.select_region(2, 5);
    shell.list_view.grab_focus();
    let focus = shell.focused().expect("the list has the focus");
    assert!(is_inside(&focus, &shell.list));

    for name in ["pages", "split", "pages", "split"] {
        shell.switch_to(name);
        // Let the new arrangement be sized and drawn: the values must not
        // change when it is.
        wait_for_frames(&shell.window, 1);

        // The model keeps the selection.
        assert_eq!(shell.selection.selected(), 42, "{name}");
        // The scrolled window keeps its adjustment.
        assert_eq!(shell.scroller.vadjustment().value(), 1500.0, "{name}");
        // The focus stays on the very widget that had it.
        assert_eq!(shell.focused().as_ref(), Some(&focus), "{name}");
        // A text entry keeps its text, its cursor and its selection.
        assert_eq!(shell.entry.text(), "a half-written note", "{name}");
        assert_eq!(shell.entry.selection_bounds(), Some((2, 5)), "{name}");
    }
}

#[gtk::test]
fn an_animation_on_a_widget_that_moves_jumps_to_its_end() {
    let _animated = with_animations();
    // A trap: `AdwAnimation` plays while its widget is mapped, and a move
    // between arrangements unmaps it for a moment, which skips the animation
    // to its last value. The progress ring of a list row that is animating
    // at that moment would jump too.
    let shell = Shell::new();
    shell.show_at(1400, 900);

    let value = Rc::new(Cell::new(0.0_f64));
    let seen = Rc::clone(&value);
    let animation = adw::TimedAnimation::new(
        &shell.entry,
        0.0,
        1.0,
        30_000,
        adw::CallbackAnimationTarget::new(move |v| seen.set(v)),
    );
    animation.play();
    wait_until("the animation to run", || value.get() > 0.0);
    assert_eq!(animation.state(), adw::AnimationState::Playing);

    shell.switch_to("pages");

    assert_eq!(animation.state(), adw::AnimationState::Finished);
    assert_eq!(value.get(), 1.0);
}

#[gtk::test]
fn an_animation_on_the_window_runs_through_the_move() {
    let _animated = with_animations();
    // The way around it: the widget of an animation is only the clock it
    // runs on, so use one that does not move, and let the callback change
    // the widget that does.
    let shell = Shell::new();
    shell.show_at(1400, 900);

    let value = Rc::new(Cell::new(0.0_f64));
    let seen = Rc::clone(&value);
    let animation = adw::TimedAnimation::new(
        &shell.window,
        0.0,
        1.0,
        4_000,
        adw::CallbackAnimationTarget::new(move |v| seen.set(v)),
    );
    let started = Instant::now();
    animation.play();
    wait_until("the animation to run", || value.get() > 0.0);

    shell.switch_to("pages");

    assert_eq!(animation.state(), adw::AnimationState::Playing);
    wait_until("the animation to end", || {
        animation.state() == adw::AnimationState::Finished
    });
    assert_eq!(value.get(), 1.0);
    assert!(
        started.elapsed().as_millis() >= 3_900,
        "it ran for its whole length"
    );
}

/// The back buttons that a header bar shows, by the icon of the button.
fn back_button_is_shown(pane: &adw::ToolbarView) -> bool {
    let headers: Vec<adw::HeaderBar> = find_all_descendants_by_type(pane);
    let buttons: Vec<gtk::Button> = headers
        .iter()
        .flat_map(find_all_descendants_by_type::<gtk::Button>)
        .filter(|button| button.icon_name().as_deref() == Some("go-previous-symbolic"))
        .collect();
    assert_eq!(buttons.len(), 1, "one back button in the header bar");
    buttons[0].is_visible()
}

#[gtk::test]
fn each_page_of_the_narrow_layout_has_the_back_button_that_leads_to_the_one_before() {
    let shell = Shell::new();
    shell.show_at(400, 800);
    assert_eq!(shell.layouts.layout(), Layout::Pages);

    // The header bars find their navigation view through the slot: no Back
    // on the first page, Back on the others, and nothing for Lectern to add.
    for (page, sections, list, reader) in [
        (Page::Sections, false, false, false),
        (Page::List, false, true, false),
        (Page::Reader, false, true, true),
    ] {
        shell.layouts.show_page(page);
        wait_for_frames(&shell.window, 1);
        assert_eq!(back_button_is_shown(&shell.sections), sections, "{page:?}");
        // The panes that are not on screen keep the state of the last time.
        if page != Page::Sections {
            assert_eq!(back_button_is_shown(&shell.list), list, "{page:?}");
        }
        if page == Page::Reader {
            assert_eq!(back_button_is_shown(&shell.reader), reader, "{page:?}");
        }
    }

    // The window changes pages by itself when Back is pressed, and says so.
    let pages = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&pages);
    shell
        .layouts
        .connect_page_changed(move |page| seen.borrow_mut().push(page));
    shell.layouts.outer_pages.set_show_content(false);
    shell.layouts.inner_pages.set_show_content(false);
    assert_eq!(*pages.borrow(), [Page::List, Page::Sections]);
}

#[gtk::test]
fn the_window_says_when_its_arrangement_changes() {
    let shell = Shell::new();
    shell.show_at(1400, 900);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&changes);
    shell
        .layouts
        .connect_layout_changed(move |layout| seen.borrow_mut().push(layout));

    resize(&shell.window, 400, 800);
    resize(&shell.window, 1024, 768);

    assert_eq!(*changes.borrow(), [Layout::Pages, Layout::Split]);
}

/// A sidebar item that carries data of its own: here, a number that stands
/// for the place it shows. `AdwSidebarItem` is derivable for this, and the
/// subclass needs no `unsafe`.
mod place_item {
    use adw::subclass::prelude::*;
    use gtk::glib;
    use relm4::{adw, gtk};
    use std::cell::Cell;

    mod imp {
        use super::*;

        #[derive(Default)]
        pub struct PlaceItem {
            pub place: Cell<i64>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for PlaceItem {
            const NAME: &'static str = "LecternProofPlaceItem";
            type Type = super::PlaceItem;
            type ParentType = adw::SidebarItem;
        }

        impl ObjectImpl for PlaceItem {}
        impl SidebarItemImpl for PlaceItem {}
    }

    glib::wrapper! {
        pub struct PlaceItem(ObjectSubclass<imp::PlaceItem>) @extends adw::SidebarItem;
    }

    impl PlaceItem {
        pub fn new(title: &str, place: i64) -> Self {
            let item: Self = glib::Object::builder().property("title", title).build();
            item.imp().place.set(place);
            item
        }

        pub fn place(&self) -> i64 {
            self.imp().place.get()
        }
    }
}

use place_item::PlaceItem;

/// A sidebar of the proof: Inbox with a count, a folder without one.
struct SidebarProof {
    _windows: CloseWindows,
    window: gtk::Window,
    sidebar: adw::Sidebar,
    menu: gtk::gio::Menu,
    /// The places that `setup-menu` was told about, `None` for a close.
    menus: Rc<RefCell<Vec<Option<i64>>>>,
}

impl SidebarProof {
    fn new() -> Self {
        start_application();
        let sidebar = adw::Sidebar::new();
        let section = adw::SidebarSection::new();
        for (title, place, count, icon) in [
            ("Inbox", 1, Some("12"), "inbox-symbolic"),
            ("Long Reads", 2, None, "folder-symbolic"),
        ] {
            let item = PlaceItem::new(title, place);
            item.set_icon_name(Some(icon));
            if let Some(count) = count {
                let label = gtk::Label::new(Some(count));
                label.add_css_class("numeric");
                item.set_suffix(Some(&label));
            }
            section.append(item);
        }
        sidebar.append(section);

        let menu = gtk::gio::Menu::new();
        menu.append(Some("Delete Folder"), Some("win.delete-folder"));
        sidebar.set_menu_model(Some(&menu));
        let menus = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&menus);
        sidebar.connect_setup_menu(move |_, item| {
            log.borrow_mut().push(
                item.and_then(|item| item.downcast_ref::<PlaceItem>())
                    .map(PlaceItem::place),
            );
        });

        let window = gtk::Window::new();
        window.set_default_size(300, 400);
        window.set_child(Some(&sidebar));
        window.present();
        wait_until("the window to open", || window.is_mapped());
        wait_for_frames(&window, 1);
        Self {
            _windows: CloseWindows,
            window,
            sidebar,
            menu,
            menus,
        }
    }

    fn rows(&self) -> Vec<gtk::ListBoxRow> {
        find_all_descendants_by_type(&self.sidebar)
    }

    /// A long press on a row, which is what a secondary click does: GTK has
    /// no way to send a pointer event to a test, but the gesture's signal is
    /// the same one.
    fn long_press(&self, row: usize) {
        let press = self.rows()[row]
            .observe_controllers()
            .iter::<gtk::glib::Object>()
            .filter_map(Result::ok)
            .find_map(|controller| controller.downcast::<gtk::GestureLongPress>().ok())
            .expect("a row has a long press gesture");
        press.emit_by_name::<()>("pressed", &[&10.0_f64, &10.0_f64]);
        wait_for_frames(&self.window, 1);
    }

    fn popover(&self) -> Option<gtk::PopoverMenu> {
        find_descendant_by_type(&self.sidebar)
    }
}

#[gtk::test]
fn a_sidebar_row_carries_its_count_and_its_data() {
    let proof = SidebarProof::new();

    // The item that is selected is the object that was added, with its data.
    let selected = proof.sidebar.selected_item().expect("an item is selected");
    assert_eq!(
        selected.downcast_ref::<PlaceItem>().map(PlaceItem::place),
        Some(1)
    );
    // The count is a widget in the suffix, small and numeric, and the row of
    // an item without one has no such label.
    let counts: Vec<gtk::Label> = proof
        .rows()
        .iter()
        .flat_map(find_all_descendants_by_type::<gtk::Label>)
        .filter(|label| label.has_css_class("numeric"))
        .collect();
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].text(), "12");

    // A count that goes to zero leaves: the suffix is taken off the item.
    let item = proof.sidebar.item(0).expect("the first item");
    item.set_suffix(gtk::Widget::NONE);
    wait_for_frames(&proof.window, 1);
    let counts: Vec<gtk::Label> = proof
        .rows()
        .iter()
        .flat_map(find_all_descendants_by_type::<gtk::Label>)
        .filter(|label| label.has_css_class("numeric"))
        .collect();
    assert!(counts.is_empty());
}

#[gtk::test]
fn a_menu_on_a_sidebar_row_is_set_up_for_the_row_it_opens_on() {
    let proof = SidebarProof::new();
    assert!(
        proof.popover().is_none(),
        "no popover before the first menu"
    );

    // The handler rebuilds the one menu of the sidebar for the item (shell.md,
    // "Folders": a title and an entry that only one kind of folder has).
    let menu = proof.menu.clone();
    proof.sidebar.connect_setup_menu(move |_, item| {
        menu.remove_all();
        if let Some(item) = item.and_then(|item| item.downcast_ref::<PlaceItem>()) {
            if item.place() == 2 {
                menu.append(Some("Rename Folder…"), Some("win.rename-folder"));
            }
            menu.append(Some("Delete Folder"), Some("win.delete-folder"));
        }
    });

    proof.long_press(1);
    assert_eq!(*proof.menus.borrow(), [Some(2)]);
    let popover = proof.popover().expect("the menu opened");
    assert!(popover.is_visible());
    assert_eq!(proof.menu.n_items(), 2, "this folder has both entries");

    popover.popdown();
    // Closing says so too, with no item, when the popover is gone.
    wait_until("the menu to say it closed", || {
        proof.menus.borrow().len() == 2
    });
    assert_eq!(*proof.menus.borrow(), [Some(2), None]);

    proof.long_press(0);
    assert_eq!(proof.menus.borrow().last(), Some(&Some(1)));
    assert_eq!(proof.menu.n_items(), 1, "this one has only Delete Folder");
}

#[gtk::test]
fn the_sidebar_changes_to_page_mode_with_the_narrow_breakpoint() {
    let proof = SidebarProof::new();
    assert_eq!(proof.sidebar.mode(), adw::SidebarMode::Sidebar);

    // A breakpoint can set the mode of a sidebar that exists when the window
    // is built (`add_setter(&sidebar, "mode", ...)`), but not of one that
    // comes later: each area has its own, in a stack, and the folders and
    // tags are added as the library says. Those follow the window's own
    // `LayoutChanged`, as here, by hand.
    proof.sidebar.set_mode(adw::SidebarMode::Page);
    wait_for_frames(&proof.window, 1);
    assert_eq!(proof.sidebar.mode(), adw::SidebarMode::Page);
    // In page mode the rows are the boxed lists of an `AdwPreferencesPage`.
    assert!(find_descendant_by_type::<adw::PreferencesPage>(&proof.sidebar).is_some());
    // The selection, the items and their counts stay.
    assert_eq!(proof.sidebar.selected(), 0);
    assert_eq!(
        proof
            .sidebar
            .item(1)
            .map(|item| item.title().unwrap_or_default())
            .as_deref(),
        Some("Long Reads")
    );

    proof.sidebar.set_mode(adw::SidebarMode::Sidebar);
    wait_for_frames(&proof.window, 1);
    assert!(find_descendant_by_type::<adw::PreferencesPage>(&proof.sidebar).is_none());
}

/// A focused entry in the reader pane, with its cursor at 4, put on screen
/// in the "pages" arrangement with the reader as the page that shows.
fn focused_entry_in_pages(shell: &Shell) {
    shell.entry.grab_focus();
    shell.entry.set_text("a half-written note");
    shell.entry.set_position(4);
    // Focusing an entry selects its text at the next draw: let it, and take
    // the cursor back to where the test wants it.
    wait_for_frames(&shell.window, 1);
    shell.entry.set_position(4);
    wait_for_frames(&shell.window, 1);
    assert_eq!(shell.entry.position(), 4);
    assert_eq!(shell.entry.selection_bounds(), None);

    shell.layouts.show_page(Page::Reader);
    shell.switch_to("pages");
    // The focus comes back from the display when the display sends it, and the
    // idle of `keep_selection` runs after the map: the moment depends on the
    // speed of the machine, so the tests wait for what they look at, not for
    // a number of frames.
    wait_until("the focus back in the entry", || {
        shell
            .focused()
            .is_some_and(|focus| is_inside(&focus, &shell.entry))
    });
}

#[gtk::test]
fn a_focused_entry_that_moves_has_its_text_selected_again() {
    // A trap: the move unmaps the entry and maps it again, and GTK focuses it
    // again on the way, which selects all its text (`select-on-focus`). The
    // next key the person types replaces the lot. The text stays; the cursor
    // and the selection do not.
    let shell = Shell::new();
    shell.show_at(1400, 900);

    focused_entry_in_pages(&shell);

    assert_eq!(shell.entry.text(), "a half-written note");
    wait_until("the text selected", || {
        shell.entry.selection_bounds() == Some((0, 19))
    });
    assert!(shell
        .focused()
        .is_some_and(|focus| is_inside(&focus, &shell.entry)));
}

#[gtk::test]
fn keep_selection_gives_a_focused_entry_its_cursor_back_after_the_move() {
    // The way around it: `keep_selection` notes the cursor and the selection
    // when the entry is unmapped and puts them back once GTK is done with
    // the focus, in the idle that follows the map.
    let shell = Shell::new();
    shell.show_at(1400, 900);
    layouts::keep_selection(&shell.entry);

    focused_entry_in_pages(&shell);

    assert_eq!(shell.entry.text(), "a half-written note");
    wait_until("the cursor back at 4", || {
        shell.entry.position() == 4 && shell.entry.selection_bounds().is_none()
    });
    assert!(shell
        .focused()
        .is_some_and(|focus| is_inside(&focus, &shell.entry)));

    // A selection is kept as it was, too.
    shell.entry.select_region(2, 9);
    wait_for_frames(&shell.window, 1);
    shell.switch_to("split");
    wait_until("the selection back", || {
        shell.entry.selection_bounds() == Some((2, 9))
    });
}
