// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `AdwSidebar` of To Read: the widgets that `plan` describes.
//!
//! The sidebar is kept, not made again, when only a count or a name changed:
//! the focus and the selection of the person stay where they are. It is made
//! again when a row comes or goes. Every change that this file makes by itself
//! (a rebuild, a selection) is `quiet`, so that the signals it causes are not
//! taken for the person's choice.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use relm4::gtk::gdk;
use relm4::gtk::glib;
use relm4::gtk::prelude::*;
use relm4::{adw, gtk};

use super::menus;
use super::plan::{Group, Kind, Row, Target};
use super::Input;
use crate::actions::catalog::Id;
use crate::contract::{Destination, ItemId, View};
use crate::folders::Accepting;

/// The class of the sidebar, for `sections.css`.
const CLASS: &str = "sections-sidebar";
/// The class of the row of "Show All Tags": the style sheet dims it.
const MORE: &str = "sections-more";
/// The class that the sidebar has while the menu of a folder is open.
const FOLDER_MENU: &str = "sections-folder";
/// The class of a row that cannot take the article that is being dragged.
const REFUSES: &str = "sections-refuses";
/// The class of the row that the pointer is over, with an article that it takes.
const DROP_HERE: &str = "sections-drop-here";

/// The part of a group that tells its shape: its plus and the rows it leads
/// to. (The title is the place of the section: the same section is always in
/// the same place.) Two plans with the same shape differ only in what the rows
/// say.
type Shape = Vec<(bool, Vec<Target>)>;

/// The sidebar of To Read.
pub struct ToRead {
    pub widget: adw::Sidebar,
    /// The rows that are shown, in the order of the items: what a signal
    /// that names an index looks up.
    rows: Rc<RefCell<Vec<Row>>>,
    shape: RefCell<Shape>,
    quiet: Rc<Cell<bool>>,
    connected: Rc<Cell<bool>>,
    /// The section that the sidebar shows as selected.
    wanted: Rc<Cell<Option<View>>>,
    /// The sidebar has just left the screen, and shows no selection until the
    /// main loop is idle (`let_go_when_leaving`).
    leaving: Rc<Cell<bool>>,
    /// The words of the row of "Show All Tags", if there is one.
    show_all: RefCell<Option<String>>,
    /// Who takes the article that is being dragged, once `folders` said.
    accepting: Rc<RefCell<Option<Accepting>>>,
}

impl ToRead {
    /// An empty sidebar that tells `input` what the person does with it.
    pub fn new(input: &relm4::Sender<Input>) -> Self {
        let widget = adw::Sidebar::new();
        widget.add_css_class(CLASS);
        let rows: Rc<RefCell<Vec<Row>>> = Rc::default();
        let quiet = Rc::new(Cell::new(false));
        let connected = Rc::new(Cell::new(false));
        let wanted: Rc<Cell<Option<View>>> = Rc::default();

        let leaving = Rc::new(Cell::new(false));
        let accepting: Rc<RefCell<Option<Accepting>>> = Rc::default();

        let_go_when_leaving(&widget, &rows, &quiet, &wanted, &leaving);

        widget.connect_selected_notify({
            let (rows, quiet, input) = (Rc::clone(&rows), Rc::clone(&quiet), input.clone());
            move |sidebar| {
                if quiet.get() {
                    return;
                }
                let target = rows
                    .borrow()
                    .get(sidebar.selected() as usize)
                    .map(|row| row.target);
                if let Some(target) = target {
                    // The window may be gone when a selection clears.
                    let _ = input.send(Input::Picked(target));
                }
            }
        });
        widget.connect_activated({
            let (rows, quiet, input) = (Rc::clone(&rows), Rc::clone(&quiet), input.clone());
            move |_, index| {
                if quiet.get() {
                    return;
                }
                let target = rows.borrow().get(index as usize).map(|row| row.target);
                if let Some(target) = target {
                    let _ = input.send(Input::Activated(target));
                }
            }
        });

        // One menu for every item, made again for the row it opens on.
        let menu = gtk::gio::Menu::new();
        widget.set_menu_model(Some(&menu));
        widget.connect_setup_menu({
            let (rows, connected, input) = (Rc::clone(&rows), Rc::clone(&connected), input.clone());
            move |sidebar, item| {
                // Closing says nothing: the action chosen in the menu may come
                // after it.
                let Some(item) = item else { return };
                let rows = rows.borrow();
                let Some(row) = rows.get(item.index() as usize) else {
                    return;
                };
                menus::fill(&menu, row, connected.get());
                // Delete Folder is the last button of the menu of a folder, and
                // the one in the destructive color (`sections.css`): the menu
                // is not ours to reach into, so the sidebar says which kind of
                // menu is open and the style sheet picks the button.
                if matches!(row.kind, Kind::Folder { .. }) {
                    sidebar.add_css_class(FOLDER_MENU);
                } else {
                    sidebar.remove_css_class(FOLDER_MENU);
                }
                let _ = input.send(Input::MenuOpened(row.target));
                // The name of the section ("On Instapaper") is on the left, over
                // the text of the entries, as drawn: the toolkit centers it.
                glib::idle_add_local_once({
                    let sidebar = sidebar.clone();
                    move || {
                        if let Some(popover) = find_popover(sidebar.upcast_ref()) {
                            align_titles(popover.upcast_ref());
                            // The toolkit may build the lines as it shows them.
                            let once: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
                            let id = popover.connect_map({
                                let once = Rc::clone(&once);
                                move |popover| {
                                    align_titles(popover.upcast_ref());
                                    if let Some(id) = once.borrow_mut().take() {
                                        popover.disconnect(id);
                                    }
                                }
                            });
                            *once.borrow_mut() = Some(id);
                        }
                    }
                });
                keep_the_row_of_the_menu(sidebar);
                // A row with no entries would show an empty white box: it is
                // closed before a frame is drawn.
                if menu.n_items() == 0 {
                    let sidebar = sidebar.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(popover) = find_popover(sidebar.upcast_ref()) {
                            popover.popdown();
                        }
                    });
                }
            }
        });

        take_articles(&widget, &rows, &accepting, input);

        Self {
            widget,
            rows,
            shape: RefCell::default(),
            quiet,
            connected,
            wanted,
            leaving,
            show_all: RefCell::default(),
            accepting,
        }
    }

    /// An article is being dragged, and `accepting` says who takes it; or the
    /// drag ended (`None`). What refuses is dimmed, and refuses the drop.
    pub fn accepting(&self, accepting: Option<Accepting>) {
        *self.accepting.borrow_mut() = accepting;
        self.mark_drag();
        if self.accepting.borrow().is_none() {
            outline(&self.widget, &self.rows.borrow(), None);
        }
    }

    fn mark_drag(&self) {
        let (sidebar, rows) = (self.widget.clone(), self.rows.borrow().clone());
        let accepting = self.accepting.borrow().clone();
        mark_drag(&sidebar, &rows, accepting.as_ref());
    }

    /// Shows `groups`, with the row of `view` selected.
    pub fn show(&self, groups: &[Group], view: View, connected: bool) {
        self.quiet.set(true);
        self.connected.set(connected);
        let shape: Shape = groups
            .iter()
            .map(|group| (group.add, group.rows.iter().map(|row| row.target).collect()))
            .collect();
        self.arrange(groups);
        self.dim_show_all(groups);
        *self.shape.borrow_mut() = shape;
        *self.rows.borrow_mut() = groups.iter().flat_map(|group| group.rows.clone()).collect();
        // The rows may be new ones, and a drag may be going on.
        self.mark_drag();
        self.select(view);
        self.quiet.set(false);
    }

    /// "Show All Tags" is not a section, and is dimmed: its row gets a class.
    /// The rows are `AdwSidebar`'s own, made when it wants, so this is done
    /// now and again when the main loop is idle.
    fn dim_show_all(&self, groups: &[Group]) {
        let title = groups
            .iter()
            .flat_map(|group| &group.rows)
            .find(|row| row.target == Target::ShowAll)
            .map(|row| row.title.clone());
        self.show_all.replace(title);
        self.mark_show_all();
    }

    fn mark_show_all(&self) {
        let title = self.show_all.borrow().clone();
        let sidebar = self.widget.clone();
        mark_show_all(&sidebar, title.as_deref());
        glib::idle_add_local_once(move || mark_show_all(&sidebar, title.as_deref()));
    }

    /// The selection goes to the row of `view`, or to none. A sidebar that is
    /// leaving the screen takes it a moment later (`let_go_when_leaving`).
    pub fn select(&self, view: View) {
        self.wanted.set(Some(view));
        if !self.leaving.get() {
            apply(&self.widget, &self.rows.borrow(), &self.quiet, Some(view));
        }
    }

    /// The sidebar of the arrangement: a sidebar when there is room, the boxed
    /// lists of a page when there are pages.
    pub fn set_page_mode(&self, page: bool) {
        self.widget.set_mode(if page {
            adw::SidebarMode::Page
        } else {
            adw::SidebarMode::Sidebar
        });
        // The mode makes the rows again.
        self.mark_show_all();
    }

    /// Brings the widgets to `groups` by touching only what differs: a
    /// section that is the same is left alone (nothing at all when nothing
    /// changed), a section whose rows came or went has its rows made again,
    /// and the rest is a word or a number changed in place. The scroll and the
    /// focus of the person stay where they are in every section that is not
    /// the one that changed.
    fn arrange(&self, groups: &[Group]) {
        let was = self.shape.borrow().clone();
        let old_rows = self.rows.borrow().clone();
        for at in (groups.len()..was.len()).rev() {
            if let Some(section) = u32::try_from(at)
                .ok()
                .and_then(|at| self.widget.section(at))
            {
                self.widget.remove(&section);
            }
        }
        let mut first = 0;
        for (at, group) in groups.iter().enumerate() {
            let Some((add, targets)) = was.get(at) else {
                self.widget.append(section_of(group));
                continue;
            };
            let section = u32::try_from(at)
                .ok()
                .and_then(|at| self.widget.section(at));
            let Some(section) = section else {
                self.widget.append(section_of(group));
                first += targets.len();
                continue;
            };
            if *add != group.add {
                section.set_property("suffix", group.add.then(new_folder_button));
            }
            let wanted: Vec<Target> = group.rows.iter().map(|row| row.target).collect();
            rebuild(
                &section,
                &old_rows[first..first + targets.len()],
                &group.rows,
                &wanted,
                targets,
            );
            first += targets.len();
        }
    }
}

/// Brings the rows of `section` from `old` to `rows`: the rows that the two
/// have at the start and at the end stay (their words and numbers changed in
/// place), and only what lies between them goes or comes. "Show All Tags" opens
/// and closes the middle of the tags, so the row that is pressed is the same
/// widget before and after: the focus is on it still, and the rows above it
/// are not touched.
fn rebuild(
    section: &adw::SidebarSection,
    old: &[Row],
    rows: &[Row],
    wanted: &[Target],
    was: &[Target],
) {
    let shortest = was.len().min(wanted.len());
    let start = was.iter().zip(wanted).take_while(|(a, b)| a == b).count();
    let end = was
        .iter()
        .rev()
        .zip(wanted.iter().rev())
        .take(shortest - start)
        .take_while(|(a, b)| a == b)
        .count();
    let item = |at: usize| u32::try_from(at).ok().and_then(|at| section.item(at));
    for at in (0..start).chain(was.len() - end..was.len()) {
        // The same row, at the same place or at the other end of the section.
        let now = if at < start {
            at
        } else {
            at + wanted.len() - was.len()
        };
        if let Some(item) = item(at) {
            change(&item, &rows[now], &old[at]);
        }
    }
    for at in (start..was.len() - end).rev() {
        if let Some(item) = item(at) {
            section.remove(&item);
        }
    }
    for (at, row) in rows.iter().enumerate().take(wanted.len() - end).skip(start) {
        section.insert(item_of(row), i32::try_from(at).unwrap_or(i32::MAX));
    }
}

/// A section with its rows.
fn section_of(group: &Group) -> adw::SidebarSection {
    let section = adw::SidebarSection::new();
    section.set_title(group.title.as_deref());
    if group.add {
        // The binding has no setter for the suffix of a section: the property
        // is the same.
        section.set_property("suffix", new_folder_button());
    }
    for row in &group.rows {
        section.append(item_of(row));
    }
    section
}

/// Same place, other row (or the same one, other words or numbers): change
/// only what differs. The item is the place, and what a signal does with it is
/// looked up in the rows by its index.
fn change(item: &adw::SidebarItem, row: &Row, old: &Row) {
    if row.title != old.title {
        item.set_title(Some(&row.title));
    }
    if row.icon != old.icon {
        set_icon(item, row);
    }
    if row.title != old.title || row.kind != old.kind {
        set_tooltip(item, row);
    }
    if (row.count, row.cloud) != (old.count, old.cloud) {
        item.set_suffix(suffix_of(row).as_ref());
    }
}

/// `AdwSidebar` runs an idle when it is mapped, to scroll to the row that is
/// selected, again and again until its viewport has a size; leave before the
/// first drawing and it runs for ever (libadwaita 1.10, `page_mapped_idle_cb`),
/// and the main loop never rests. With nothing selected the idle ends at its
/// next turn, so the sidebar lets its selection go as it leaves the screen, and
/// has it back one turn later, behind that idle: when it maps again the
/// selection is there, and libadwaita scrolls to it (the arrangement of the
/// window changed, and the rows were made again).
fn let_go_when_leaving(
    widget: &adw::Sidebar,
    rows: &Rc<RefCell<Vec<Row>>>,
    quiet: &Rc<Cell<bool>>,
    wanted: &Rc<Cell<Option<View>>>,
    leaving: &Rc<Cell<bool>>,
) {
    let give_back = {
        let (rows, quiet) = (Rc::clone(rows), Rc::clone(quiet));
        let (wanted, leaving) = (Rc::clone(wanted), Rc::clone(leaving));
        move |sidebar: &adw::Sidebar| {
            if leaving.replace(false) {
                apply(sidebar, &rows.borrow(), &quiet, wanted.get());
            }
        }
    };
    widget.connect_unmap({
        let (quiet, leaving, give_back) = (Rc::clone(quiet), Rc::clone(leaving), give_back.clone());
        move |sidebar| {
            leaving.set(true);
            quiet.set(true);
            sidebar.set_selected(gtk::INVALID_LIST_POSITION);
            quiet.set(false);
            let (sidebar, give_back) = (sidebar.downgrade(), give_back.clone());
            glib::idle_add_local_once(move || {
                if let Some(sidebar) = sidebar.upgrade() {
                    give_back(&sidebar);
                }
            });
        }
    });
    // Back on screen before the main loop was idle.
    widget.connect_map(give_back);
}

/// An article dropped on Inbox, the Archive or a folder: the pointer is
/// refused by the rows that cannot take it, once `accepting` is known, and the
/// one that can is outlined.
fn take_articles(
    widget: &adw::Sidebar,
    rows: &Rc<RefCell<Vec<Row>>>,
    accepting: &Rc<RefCell<Option<Accepting>>>,
    input: &relm4::Sender<Input>,
) {
    widget.setup_drop_target(gdk::DragAction::MOVE, &[glib::Type::I64]);
    widget.connect_drop_enter({
        let (rows, accepting) = (Rc::clone(rows), Rc::clone(accepting));
        move |sidebar, index| {
            let takes = destination(&rows.borrow(), index).is_some_and(|to| {
                // Until `folders` has answered, the core is the one to refuse.
                accepting
                    .borrow()
                    .as_ref()
                    .is_none_or(|accepting| accepting.takes(to))
            });
            outline(sidebar, &rows.borrow(), takes.then_some(index));
            if takes {
                gdk::DragAction::MOVE
            } else {
                gdk::DragAction::empty()
            }
        }
    });
    // The pointer leaves the sidebar: nothing is outlined.
    let motion = gtk::DropControllerMotion::new();
    motion.connect_leave({
        let (rows, widget) = (Rc::clone(rows), widget.downgrade());
        move |_| {
            if let Some(widget) = widget.upgrade() {
                outline(&widget, &rows.borrow(), None);
            }
        }
    });
    widget.add_controller(motion);
    widget.connect_drop({
        let (rows, input, accepting) = (Rc::clone(rows), input.clone(), Rc::clone(accepting));
        move |sidebar, index, value, _| {
            let (Some(to), Ok(item)) = (destination(&rows.borrow(), index), value.get::<i64>())
            else {
                return false;
            };
            // Whatever the pointer said, a row that refuses the article does
            // not take it.
            let refuses = accepting
                .borrow()
                .as_ref()
                .is_some_and(|accepting| accepting.refuses(to));
            outline(sidebar, &rows.borrow(), None);
            if refuses {
                return false;
            }
            input
                .send(Input::Dropped {
                    item: ItemId(item),
                    to,
                })
                .is_ok()
        }
    });
}

/// The row widgets of the sidebar, in the order of its items, each with the
/// row of the plan that it shows: a widget that does not say the words of its
/// row is not matched (the rows are `AdwSidebar`'s own, made when it wants).
fn widgets_of(sidebar: &adw::Sidebar, rows: &[Row]) -> Vec<(usize, gtk::ListBoxRow)> {
    fn walk(widget: &gtk::Widget, found: &mut Vec<gtk::ListBoxRow>) {
        if let Some(row) = widget.downcast_ref::<gtk::ListBoxRow>() {
            found.push(row.clone());
            return;
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            walk(&next, found);
            child = next.next_sibling();
        }
    }
    fn says(widget: &gtk::Widget, text: &str) -> bool {
        if widget
            .downcast_ref::<gtk::Label>()
            .is_some_and(|label| label.text() == text)
        {
            return true;
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            if says(&next, text) {
                return true;
            }
            child = next.next_sibling();
        }
        false
    }
    let mut found = Vec::new();
    walk(sidebar.upcast_ref(), &mut found);
    found
        .into_iter()
        .enumerate()
        .filter(|(at, widget)| {
            rows.get(*at)
                .is_some_and(|row| says(widget.upcast_ref(), &row.title))
        })
        .collect()
}

/// Dims the rows that cannot take the article being dragged, now and when the
/// main loop is idle (the rows are made again at times).
fn mark_drag(sidebar: &adw::Sidebar, rows: &[Row], accepting: Option<&Accepting>) {
    let now = |sidebar: &adw::Sidebar, rows: &[Row], accepting: Option<&Accepting>| {
        for (at, widget) in widgets_of(sidebar, rows) {
            let refuses = accepting.is_some_and(|accepting| {
                u32::try_from(at)
                    .ok()
                    .and_then(|at| destination(rows, at))
                    .is_some_and(|to| accepting.refuses(to))
            });
            if refuses {
                widget.add_css_class(REFUSES);
            } else {
                widget.remove_css_class(REFUSES);
            }
        }
    };
    now(sidebar, rows, accepting);
    let (sidebar, rows, accepting) = (sidebar.clone(), rows.to_vec(), accepting.cloned());
    glib::idle_add_local_once(move || now(&sidebar, &rows, accepting.as_ref()));
}

/// Outlines the row at `index`, and no other: the one under the pointer that
/// takes the article.
fn outline(sidebar: &adw::Sidebar, rows: &[Row], index: Option<u32>) {
    for (at, widget) in widgets_of(sidebar, rows) {
        if index.is_some_and(|index| index as usize == at) {
            widget.add_css_class(DROP_HERE);
        } else {
            widget.remove_css_class(DROP_HERE);
        }
    }
}

/// Gives the row that says `title` the class that dims it, and takes the class
/// from the rest.
fn mark_show_all(sidebar: &adw::Sidebar, title: Option<&str>) {
    fn walk(widget: &gtk::Widget, title: Option<&str>) {
        if let Some(row) = widget.downcast_ref::<gtk::ListBoxRow>() {
            let says = title.is_some_and(|title| says(widget, title));
            if says {
                row.add_css_class(MORE);
            } else {
                row.remove_css_class(MORE);
            }
            return;
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            walk(&next, title);
            child = next.next_sibling();
        }
    }
    fn says(widget: &gtk::Widget, text: &str) -> bool {
        if widget
            .downcast_ref::<gtk::Label>()
            .is_some_and(|label| label.text() == text)
        {
            return true;
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            if says(&next, text) {
                return true;
            }
            child = next.next_sibling();
        }
        false
    }
    walk(sidebar.upcast_ref(), title);
}

/// Selects the row of `view`, or none if it has no row.
fn apply(sidebar: &adw::Sidebar, rows: &[Row], quiet: &Cell<bool>, view: Option<View>) {
    let at = view
        .and_then(|view| rows.iter().position(|row| row.target == Target::View(view)))
        .and_then(|at| u32::try_from(at).ok())
        .unwrap_or(gtk::INVALID_LIST_POSITION);
    quiet.set(true);
    if sidebar.selected() != at {
        sidebar.set_selected(at);
    }
    quiet.set(false);
}

/// Where an article dropped on the row at `index` goes, if the row takes
/// articles.
fn destination(rows: &[Row], index: u32) -> Option<Destination> {
    match rows.get(index as usize)?.target {
        Target::View(View::Inbox) => Some(Destination::Inbox),
        Target::View(View::Archive) => Some(Destination::Archive),
        Target::View(View::Folder(folder)) => Some(Destination::Folder(folder)),
        _ => None,
    }
}

fn item_of(row: &Row) -> adw::SidebarItem {
    let item = adw::SidebarItem::new(&row.title);
    set_icon(&item, row);
    // The pointer crossing a row while an article is dragged must not open the
    // section: the article is for the row.
    item.set_drag_motion_activate(false);
    set_tooltip(&item, row);
    item.set_suffix(suffix_of(row).as_ref());
    item
}

fn set_icon(item: &adw::SidebarItem, row: &Row) {
    match row.icon {
        Some(icon) => item.set_icon_name(Some(icon)),
        // "Show All Tags" has no icon, but its words line up with the names
        // above it: an empty one of the same size holds their place.
        None => item.set_icon_paintable(Some(&gdk::Paintable::new_empty(16, 16))),
    }
}

fn set_tooltip(item: &adw::SidebarItem, row: &Row) {
    match row.kind {
        Kind::Folder { .. } | Kind::Tag => item.set_tooltip(Some(&tooltip_of(row))),
        // The name of the row and its key, as on the "+" it stands for.
        Kind::NewFolder => item.set_tooltip(Some(&Id::NewFolder.tooltip_markup(false))),
        Kind::Section | Kind::ShowAll => item.set_tooltip(None),
    }
}

/// The whole name, for a row that cuts it. The tooltip reads markup, and the
/// name comes from outside: it is escaped.
fn tooltip_of(row: &Row) -> String {
    glib::markup_escape_text(&row.title).to_string()
}

/// The count, small and quiet, and the crossed cloud of a folder that is only
/// in Lectern; nothing for zero.
fn suffix_of(row: &Row) -> Option<gtk::Widget> {
    if row.count == 0 && !row.cloud {
        return None;
    }
    let held = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    if row.cloud {
        let cloud = gtk::Image::from_icon_name("cloud-disabled-symbolic");
        cloud.add_css_class("dim-label");
        let name = gettext("Only in Lectern");
        cloud.set_tooltip_text(Some(&name));
        cloud.update_property(&[gtk::accessible::Property::Label(&name)]);
        held.append(&cloud);
    }
    if row.count > 0 {
        let count = gtk::Label::new(Some(&row.count.to_string()));
        for class in ["numeric", "caption", "dim-label"] {
            count.add_css_class(class);
        }
        held.append(&count);
    }
    Some(held.upcast())
}

/// The plus of the title of the folders.
fn new_folder_button() -> gtk::Button {
    let button = gtk::Button::from_icon_name("list-add-symbolic");
    button.add_css_class("flat");
    button.set_valign(gtk::Align::Center);
    button.set_action_name(Some(&Id::NewFolder.detailed_name()));
    Id::NewFolder.set_tooltip(&button, false);
    button
}

/// The menu is about to open on the row that has the keyboard: when it closes
/// the keyboard goes back there. `AdwSidebar` gives it to the first row of all
/// in the boxed lists of the narrow page (libadwaita 1.10,
/// `adw_sidebar_grab_focus`). With the pointer there may be no such row.
fn keep_the_row_of_the_menu(sidebar: &adw::Sidebar) {
    let focus = sidebar.root().and_then(|root| root.focus());
    let Some(row) = focus.filter(|it| it.is::<gtk::ListBoxRow>() && it.is_ancestor(sidebar)) else {
        return;
    };
    let (sidebar, row) = (sidebar.downgrade(), row.downgrade());
    // The popover is made after this signal, the first time.
    glib::idle_add_local_once(move || {
        let Some(popover) = (sidebar.upgrade()).and_then(|it| find_popover(it.upcast_ref())) else {
            return;
        };
        let handler: Rc<Cell<Option<glib::SignalHandlerId>>> = Rc::default();
        let id = popover.connect_closed({
            let handler = Rc::clone(&handler);
            move |popover| {
                if let Some(handler) = handler.take() {
                    popover.disconnect(handler);
                }
                // After the toolkit moved it, and before the action that was
                // chosen opens its dialog.
                let (sidebar, row) = (sidebar.clone(), row.clone());
                glib::idle_add_local_full(glib::Priority::HIGH, move || {
                    if let (Some(sidebar), Some(row)) = (sidebar.upgrade(), row.upgrade()) {
                        let focus = sidebar.root().and_then(|root| root.focus());
                        let here = focus.is_none_or(|focus| focus.is_ancestor(&sidebar));
                        if here && row.is_mapped() {
                            row.grab_focus();
                        }
                    }
                    glib::ControlFlow::Break
                });
            }
        });
        handler.set(Some(id));
    });
}

/// Puts the titles of the sections of a menu on the left.
fn align_titles(widget: &gtk::Widget) {
    if let Some(label) = widget.downcast_ref::<gtk::Label>() {
        if label.has_css_class("title") && label.has_css_class("separator") {
            label.set_halign(gtk::Align::Start);
            label.set_xalign(0.0);
        }
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        align_titles(&next);
        child = next.next_sibling();
    }
}

/// The popover of the sidebar, which `AdwSidebar` keeps in its tree.
fn find_popover(widget: &gtk::Widget) -> Option<gtk::PopoverMenu> {
    if let Some(popover) = widget.downcast_ref::<gtk::PopoverMenu>() {
        return Some(popover.clone());
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        if let Some(found) = find_popover(&next) {
            return Some(found);
        }
        child = next.next_sibling();
    }
    None
}
