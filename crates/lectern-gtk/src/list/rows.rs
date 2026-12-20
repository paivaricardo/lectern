// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The widget that shows the rows: a `GtkListView` over a store, in a
//! scrolled window. It applies the [`Change`]s of `core::listing` one by one,
//! in order, to the store, and reads and sets the selection.
//!
//! What the view keeps by itself, and why it is a list view and not a box of
//! rows: only the rows on screen have widgets (twenty thousand articles are a
//! few dozen widgets), the store tells exactly which row changed so that the
//! others are not touched, and the selection is the model's, which follows its
//! row when one above it leaves.

use std::cell::Cell;
use std::rc::Rc;

use relm4::adw;
use relm4::gtk::prelude::*;
use relm4::gtk::{self, gio, glib};
use relm4::typed_view::list::TypedListView;

use super::row::{Context, Entry};
use crate::contract::ItemId;
use crate::core::rows::Change;

/// What the view tells the screen. Each is a plain notification: the screen
/// asks the view what it needs to know.
pub struct Callbacks {
    /// The selection may have changed.
    pub chosen: Box<dyn Fn()>,
    /// Enter, or a click or a tap on a row.
    pub activated: Box<dyn Fn(u32)>,
    /// The person pressed End.
    pub end: Box<dyn Fn()>,
    /// The person pressed a key that goes up: whatever was being waited for
    /// down the list is not wanted any more.
    pub up: Box<dyn Fn()>,
    /// The window became the one in use (after a suspend, a lock, another
    /// window): the day may have turned.
    pub active: Box<dyn Fn()>,
    /// The person came close to the last row loaded.
    pub near_end: Box<dyn Fn()>,
    /// An article is being dragged, or the drag ended (`None`), however it did.
    pub dragging: Box<dyn Fn(Option<ItemId>)>,
}

/// The rows on screen.
pub struct Rows {
    list: TypedListView<Entry, gtk::SingleSelection>,
    pub scroll: gtk::ScrolledWindow,
    context: Rc<Context>,
    /// The list moved the selection by itself since it was last told (an
    /// article left, the core changed the rows), and the person did not.
    by_itself: std::cell::Cell<bool>,
}

impl Rows {
    pub fn new(context: Rc<Context>, callbacks: Callbacks) -> Self {
        let list = TypedListView::<Entry, gtk::SingleSelection>::new();
        list.selection_model.set_autoselect(false);
        list.selection_model.set_can_unselect(true);
        // Not on a click, and above all not by hovering: with it, GTK selects
        // the row under the pointer. A click on a row selects and activates it
        // (see `Entry::setup`).
        list.view.set_single_click_activate(false);
        list.view.add_css_class("list-rows");
        list.view.add_css_class("navigation-sidebar");
        list.view.set_focusable(true);

        let chosen = callbacks.chosen;
        list.selection_model
            .connect_selected_notify(move |_| chosen());
        let activated = callbacks.activated;
        list.view
            .connect_activate(move |_, position| activated(position));

        let end = callbacks.end;
        let up = callbacks.up;
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, state| {
            let plain = !state.intersects(
                gtk::gdk::ModifierType::CONTROL_MASK
                    | gtk::gdk::ModifierType::ALT_MASK
                    | gtk::gdk::ModifierType::SHIFT_MASK,
            );
            if plain
                && matches!(
                    key,
                    gtk::gdk::Key::Home
                        | gtk::gdk::Key::KP_Home
                        | gtk::gdk::Key::Page_Up
                        | gtk::gdk::Key::KP_Page_Up
                        | gtk::gdk::Key::Up
                        | gtk::gdk::Key::KP_Up
                )
            {
                up();
            }
            if plain && matches!(key, gtk::gdk::Key::End | gtk::gdk::Key::KP_End) {
                end();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        list.view.add_controller(keys);

        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list.view)
            .build();

        // What a row says when its article is dragged (`row.rs`).
        let dragging: Rc<dyn Fn(Option<ItemId>)> = Rc::from(callbacks.dragging);
        let group = gio::SimpleActionGroup::new();
        let begin = gio::SimpleAction::new("begin", Some(glib::VariantTy::INT64));
        begin.connect_activate({
            let dragging = Rc::clone(&dragging);
            move |_, item| {
                if let Some(item) = item.and_then(glib::Variant::get::<i64>) {
                    dragging(Some(ItemId(item)));
                }
            }
        });
        let end = gio::SimpleAction::new("end", None);
        end.connect_activate(move |_, _| dragging(None));
        group.add_action(&begin);
        group.add_action(&end);
        scroll.insert_action_group("dragging", Some(&group));

        // Told at every move and every change of size while the end is near:
        // `Listing::more` answers once for a page that is on its way, and
        // nothing when the list is whole, so a flood costs a message each.
        let notify: Rc<dyn Fn()> = Rc::from(callbacks.near_end);
        let check = move |adjustment: &gtk::Adjustment| {
            if is_near_end(adjustment) {
                notify();
            }
        };
        scroll.vadjustment().connect_value_changed(check.clone());
        scroll.vadjustment().connect_changed(check);

        // The day is looked at again when the window is the one in use.
        let active: Rc<dyn Fn()> = Rc::from(callbacks.active);
        let joined = Rc::new(Cell::new(false));
        list.view.connect_map(move |view| {
            if let Some(window) = view.root().and_downcast::<gtk::Window>() {
                if !joined.replace(true) {
                    let active = Rc::clone(&active);
                    window.connect_is_active_notify(move |window| {
                        if window.is_active() {
                            active();
                        }
                    });
                }
            }
        });

        Self {
            list,
            scroll,
            context,
            by_itself: std::cell::Cell::new(false),
        }
    }

    pub fn context(&self) -> &Rc<Context> {
        &self.context
    }

    pub fn len(&self) -> usize {
        self.list.len() as usize
    }

    #[cfg(test)]
    pub fn view(&self) -> &gtk::ListView {
        &self.list.view
    }

    /// Applies the changes of the held rows to the store, in order. The rows
    /// that a page adds at the end go in together, as one change of the store:
    /// the view lays out once for the page, not once for each of its rows.
    pub fn apply_all(&mut self, changes: Vec<Change>) {
        let mut appended: Vec<Entry> = Vec::new();
        for change in changes {
            match change {
                Change::Insert { at, row } if at == self.len() + appended.len() => {
                    appended.push(Entry::new(&self.context, row));
                }
                other => {
                    self.append(&mut appended);
                    self.apply(other);
                }
            }
        }
        self.append(&mut appended);
    }

    fn append(&mut self, entries: &mut Vec<Entry>) {
        if !entries.is_empty() {
            self.list.extend_from_iter(std::mem::take(entries));
        }
    }

    /// Applies one change of the held rows to the store. The index of each
    /// is the one the store has at that point.
    fn apply(&mut self, change: Change) {
        match change {
            Change::Insert { at, row } => {
                self.list
                    .insert(position(at), Entry::new(&self.context, row));
            }
            Change::Update { at, row } => {
                // Only this row is drawn again, where it is.
                if let Some(entry) = self.list.get(position(at)) {
                    entry.borrow().set(row);
                }
            }
            Change::Remove { at, .. } => self.list.remove(position(at)),
        }
    }

    /// Drops every row: another section.
    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// The article of the row at `at`, as the store has it now.
    pub fn id_at(&self, at: usize) -> Option<ItemId> {
        Some(self.list.get(position(at))?.borrow().id())
    }

    /// The position of the selected row.
    pub fn selected(&self) -> Option<usize> {
        let selected = self.list.selection_model.selected();
        (selected != gtk::INVALID_LIST_POSITION).then_some(selected as usize)
    }

    /// Whether the selection that was last told was the list's own move, and
    /// not the person's (a click, J, K): the answer is forgotten once given.
    pub fn take_by_itself(&self) -> bool {
        self.by_itself.take()
    }

    /// The selection that was just moved by [`Rows::select`] was the person's
    /// own after all: Enter on a row that was not the chosen one, End, J past
    /// the rows that are here.
    pub fn by_the_person(&self) {
        self.by_itself.set(false);
    }

    /// The article of the selected row.
    pub fn selected_id(&self) -> Option<ItemId> {
        let object = self.list.selection_model.selected_item()?;
        let object = object.downcast::<glib::BoxedAnyObject>().ok()?;
        let entry = object.borrow::<Entry>();
        Some(entry.id())
    }

    /// Whether the keyboard is in the list.
    fn has_focus(&self) -> bool {
        self.list.view.has_focus() || self.list.view.focus_child().is_some()
    }

    /// Selects the row at `at`, and brings it into view when `scroll`. The
    /// keyboard goes with it only when it was in the list already: a sync that
    /// moves the selection must not take it from the search.
    pub fn select(&self, at: usize, scroll: bool) {
        if self.selected() != Some(at) {
            self.by_itself.set(true);
        }
        self.select_with(at, scroll, self.has_focus());
    }

    /// The person moved the selection by a key (J, K): the keyboard goes to the
    /// row, so that the arrows and Enter go on from there. In another pane it
    /// stays where it is: whoever presses J in the article goes on reading, and
    /// Space scrolls the next one (reader.md, "Keyboard shortcuts").
    pub fn choose(&self, at: usize) {
        let here = !self.keyboard_is_in_another_pane();
        if here && !self.has_focus() {
            self.list.view.grab_focus();
        }
        self.select_with(at, true, here);
        // Whatever the list moved by itself a moment ago, this is the person's.
        self.by_itself.set(false);
    }

    /// Whether the keyboard is somewhere that is not the pane of the list: its
    /// header and its rows are the pane, nowhere is not another one.
    fn keyboard_is_in_another_pane(&self) -> bool {
        let pane = self.scroll.ancestor(adw::ToolbarView::static_type());
        match (self.keyboard(), pane) {
            (Some(now), Some(pane)) => now != pane && !now.is_ancestor(&pane),
            _ => false,
        }
    }

    /// The keyboard goes to the chosen row, or to the first one, without
    /// choosing anything: the arrows work at once. `false` when there is no row.
    pub fn give_focus(&self) -> bool {
        self.give_focus_at(None)
    }

    /// The same, with the row that takes it when none is chosen.
    pub fn give_focus_at(&self, otherwise: Option<usize>) -> bool {
        if self.len() == 0 {
            return false;
        }
        let at = position(self.selected().or(otherwise).unwrap_or(0));
        self.list.view.grab_focus();
        self.list
            .view
            .scroll_to(at, gtk::ListScrollFlags::FOCUS, None);
        true
    }

    /// Whether the person has not put the keyboard somewhere else since
    /// `before`: it is nowhere, where it was, or on the list itself (the
    /// scrolled area takes it by its own).
    pub fn keyboard_is_free(&self, before: Option<&gtk::Widget>) -> bool {
        let Some(now) = self.scroll.root().and_then(|root| root.focus()) else {
            return true;
        };
        before == Some(&now)
            || now == *self.scroll.upcast_ref::<gtk::Widget>()
            || now.is_ancestor(&self.scroll)
    }

    /// Where the keyboard is, as a widget.
    pub fn keyboard(&self) -> Option<gtk::Widget> {
        self.scroll.root().and_then(|root| root.focus())
    }

    fn select_with(&self, at: usize, scroll: bool, focus: bool) {
        let at = position(at);
        if self.list.selection_model.selected() != at {
            self.list.selection_model.set_selected(at);
        }
        if scroll {
            let flags = if focus {
                gtk::ListScrollFlags::FOCUS
            } else {
                gtk::ListScrollFlags::NONE
            };
            self.list.view.scroll_to(at, flags, None);
        }
    }

    /// Whether the person sees the selected row.
    pub fn selected_is_seen(&self) -> bool {
        self.selected()
            .and_then(|at| self.list.get(position(at)))
            .is_some_and(|entry| entry.borrow().is_seen_in(&self.scroll, false))
    }

    /// When the row that has the keyboard leaves, GTK gives the keyboard to the
    /// first row, selects it and scrolls to it: the person is thrown to the
    /// top. The keyboard goes, before, to a row that is on screen and stays:
    /// the first one from the selected row down, or else the one before it.
    pub fn save_focus(&self, leaving: &[ItemId]) {
        if !self.has_focus() {
            return;
        }
        let first = self.selected().unwrap_or(0);
        // A row that shows in part is scrolled into view whole when the
        // keyboard gets to it: only a whole one keeps the view where it is.
        let stays = |at: &usize, whole: bool| {
            self.list.get(position(*at)).is_some_and(|entry| {
                let entry = entry.borrow();
                !leaving.contains(&entry.id()) && entry.is_seen_in(&self.scroll, whole)
            })
        };
        let find = |whole: bool| {
            (first..self.len())
                .find(|at| stays(at, whole))
                .or_else(|| (0..first).rev().find(|at| stays(at, whole)))
        };
        let at = find(true).or_else(|| find(false));
        if let Some(entry) = at.and_then(|at| self.list.get(position(at))) {
            let handle = entry.borrow().clone_handle();
            handle.take_focus();
        }
    }

    /// What the view says of the row at `at` to a screen reader.
    #[cfg(test)]
    pub fn accessible_of(&self, at: usize) -> Option<(String, String)> {
        self.list.get(position(at))?.borrow().accessible()
    }

    /// The name of the list for a screen reader.
    pub fn set_label(&self, label: &str) {
        self.list
            .view
            .update_property(&[gtk::accessible::Property::Label(label)]);
    }

    pub fn unselect(&self) {
        if self.selected().is_some() {
            self.by_itself.set(true);
        }
        self.list.selection_model.unselect_all();
    }

    /// The selection is not drawn in the narrow arrangement: the reader is a
    /// page there, not a neighbor.
    pub fn set_narrow(&self, narrow: bool) {
        if narrow {
            self.list.view.add_css_class("list-narrow");
        } else {
            self.list.view.remove_css_class("list-narrow");
        }
    }

    /// Every row that is on screen is drawn again: the day turned, or the
    /// account came or went.
    pub fn refresh_visible(&self) {
        for entry in self.list.iter() {
            let entry = entry.borrow();
            if entry.is_bound() {
                entry.refresh();
            }
        }
    }

    /// The row of `item`, drawn again with its thumbnail asked for once more.
    pub fn retry_thumbnail(&self, at: usize) {
        if let Some(entry) = self.list.get(position(at)) {
            entry.borrow().retry_thumbnail();
        }
    }

    /// The first article, last article: not the widgets, the store.
    pub fn last_position(&self) -> Option<usize> {
        self.len().checked_sub(1)
    }
}

fn position(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

/// Whether there are less than two screens left below what is shown.
fn is_near_end(adjustment: &gtk::Adjustment) -> bool {
    adjustment.upper() - (adjustment.value() + adjustment.page_size())
        < adjustment.page_size() * 2.0
}
