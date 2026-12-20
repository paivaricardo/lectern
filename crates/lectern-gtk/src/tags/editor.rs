// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The popover of Edit Tags, as `shell.md` and the mockup draw it: the tags of
//! the article as chips with their "x", the entry, a hint and the suggestions.
//! It only shows what the screen tells it and says what the person did; the
//! rules are in `suggest.rs` and the asking is in `mod.rs`.

use gettextrs::gettext;
use lectern_core::facade::input::Name;
use lectern_core::library::types::Tag;
use relm4::gtk::glib::Propagation;
use relm4::gtk::prelude::*;
use relm4::{gtk, ComponentSender, Sender};

use super::chip;
use super::suggest::{Entry, Offer};
use super::{EditTags, Input};

/// How wide the content of the popover is, in sp: the mockup's 280, which have
/// its `MARGIN` on each side.
const WIDTH: i32 = 272;

/// The margin of the content, besides the 8 that a `GtkPopover` has.
const MARGIN: i32 = 4;

/// How tall the chips of the article may grow before they scroll: four rows of
/// the large chip and its gap. The entry stays below, in view.
const CHIPS_HEIGHT: i32 = 4 * 34 + 3 * 6;

/// The widgets of the popover.
pub struct Editor {
    input: Sender<Input>,
    pub popover: gtk::Popover,
    pub entry: gtk::Entry,
    pub(super) scroll: gtk::ScrolledWindow,
    pub(super) have: gtk::FlowBox,
    pub(super) none: gtk::Label,
    pub(super) hint: gtk::Label,
    pub(super) offered: gtk::FlowBox,
    /// What holds `offered`, which is shown and hidden in its place.
    pub(super) offered_view: gtk::ScrolledWindow,
    /// What the two flow boxes show, so that an event that changes nothing
    /// touches nothing, and the keyboard is found again in what did change.
    shown_have: Vec<Tag>,
    shown_offer: Vec<Entry>,
}

fn flow() -> gtk::FlowBox {
    let flow = gtk::FlowBox::new();
    flow.set_selection_mode(gtk::SelectionMode::None);
    flow.set_homogeneous(false);
    flow.set_max_children_per_line(100);
    flow.set_column_spacing(6);
    flow.set_row_spacing(6);
    flow.set_halign(gtk::Align::Start);
    flow.set_valign(gtk::Align::Start);
    flow.add_css_class("tags-chips");
    flow
}

/// A flow box asks for the width of a full row of its chips, however few it has,
/// and would make the popover as wide as the window; and a scrolled window
/// asks for the height of the chips at the narrowest width, not at the one it
/// gets. So the flow box is `WIDTH` wide at the least, and in a scrolled window
/// that never scrolls sideways, which asks for no more: the popover is as wide
/// as its column, and the chips wrap in it.
fn fixed_width(flow: &gtk::FlowBox) -> gtk::ScrolledWindow {
    flow.set_width_request(WIDTH);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
    scroll.set_propagate_natural_height(true);
    scroll.add_css_class("tags-scroll");
    scroll.set_child(Some(flow));
    scroll
}

/// The place of the chip that has the keyboard.
fn focused_at(flow: &gtk::FlowBox) -> Option<usize> {
    let focused = flow.focus_child()?.downcast::<gtk::FlowBoxChild>().ok()?;
    usize::try_from(focused.index()).ok()
}

/// Empties a flow box.
fn clear(flow: &gtk::FlowBox) {
    while let Some(child) = flow.first_child() {
        flow.remove(&child);
    }
}

/// Puts a chip in a flow box, with no stop of its own for the keyboard: the
/// chip's button is the stop. A flow box gives every chip of a column the width
/// of the widest, and one long name would stretch them all: each keeps its own.
fn put(flow: &gtk::FlowBox, chip: &gtk::Button) {
    chip.set_halign(gtk::Align::Start);
    flow.append(chip);
    if let Some(child) = chip.parent() {
        child.set_focusable(false);
    }
}

impl Editor {
    /// Builds the popover and wires what the person does to the screen's
    /// inputs. Nothing is sent from here that the screen did not ask for.
    pub fn new(sender: &ComponentSender<EditTags>) -> Self {
        let input = sender.input_sender().clone();

        let have = flow();
        let scroll = fixed_width(&have);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_max_content_height(CHIPS_HEIGHT);

        let none = gtk::Label::new(Some(&gettext("No tags yet")));
        none.add_css_class("tags-none");
        none.set_xalign(0.0);

        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some(&gettext("Add a tag")));
        entry.set_primary_icon_name(Some("tag-symbolic"));
        entry.update_property(&[gtk::accessible::Property::Label(&gettext("Add a tag"))]);
        entry.connect_changed({
            let input = input.clone();
            move |entry| {
                let _ = input.send(Input::Typed(entry.text().to_string()));
            }
        });
        entry.connect_activate({
            let input = input.clone();
            // The entry is emptied here and not with the answer, which may take
            // long: what is typed after Enter is the next tag. A text that is
            // no name stays, to be mended.
            move |entry| {
                let text = entry.text().to_string();
                let taken = text.trim().is_empty() || Name::new(&text).is_some();
                let _ = input.send(Input::Submit(text));
                if taken {
                    entry.set_text("");
                }
            }
        });
        // Up and Down walk the suggestions without leaving the entry.
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed({
            let input = input.clone();
            move |_, key, _, _| {
                let step = match key {
                    gtk::gdk::Key::Down => 1,
                    gtk::gdk::Key::Up => -1,
                    _ => return Propagation::Proceed,
                };
                let _ = input.send(Input::Choose(step));
                Propagation::Stop
            }
        });
        entry.add_controller(keys);

        let hint = gtk::Label::new(Some(&gettext("Recent")));
        hint.add_css_class("tags-hint");
        hint.set_xalign(0.0);
        let offered = flow();
        let offered_view = fixed_width(&offered);

        let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
        column.set_width_request(WIDTH);
        column.set_margin_top(MARGIN);
        column.set_margin_bottom(MARGIN);
        column.set_margin_start(MARGIN);
        column.set_margin_end(MARGIN);
        column.append(&scroll);
        column.append(&none);
        column.append(&entry);
        column.append(&hint);
        column.append(&offered_view);

        let popover = gtk::Popover::new();
        popover.add_css_class("tags-popover");
        popover.set_child(Some(&column));
        popover.connect_show({
            let input = input.clone();
            move |_| {
                let _ = input.send(Input::Opened);
            }
        });
        popover.connect_closed(move |_| {
            let _ = input.send(Input::Closed);
        });

        let mut editor = Self {
            input: sender.input_sender().clone(),
            popover,
            entry,
            scroll,
            have,
            none,
            hint,
            offered,
            offered_view,
            shown_have: Vec::new(),
            shown_offer: Vec::new(),
        };
        editor.show_unread();
        editor.show_offer(&Offer::default(), None, true);
        editor
    }

    /// The tags of the article are not known yet: nothing is said of them.
    pub fn show_unread(&mut self) {
        clear(&self.have);
        self.shown_have.clear();
        self.scroll.set_visible(false);
        self.none.set_visible(false);
    }

    /// Gives the keyboard, which was on a chip that was drawn again, to the
    /// chip in `at`, or to the entry when there is none any more.
    fn refocus(&self, flow: &gtk::FlowBox, at: Option<usize>) {
        let chip = at
            .and_then(|at| i32::try_from(at).ok())
            .and_then(|at| flow.child_at_index(at))
            .and_then(|child| child.child());
        match chip {
            Some(chip) => chip.grab_focus(),
            None => self.entry.grab_focus_without_selecting(),
        };
    }

    /// The chips of the article: each with its "x". With none, a quiet line
    /// says so.
    pub fn show_have(&mut self, tags: &[Tag]) {
        self.scroll.set_visible(!tags.is_empty());
        self.none.set_visible(tags.is_empty());
        if self.shown_have == tags {
            return;
        }
        let focused = focused_at(&self.have).and_then(|at| self.shown_have.get(at));
        let focused = focused.map(|tag| tags.iter().position(|other| other.id == tag.id));
        clear(&self.have);
        for tag in tags {
            let chip = chip::removable(&tag.name);
            let (id, input) = (tag.id, self.input.clone());
            chip.connect_clicked(move |_| {
                let _ = input.send(Input::Remove(id));
            });
            put(&self.have, &chip);
        }
        self.shown_have = tags.to_vec();
        // A scrolled window that may scroll asks for a bar's height more than
        // the chips need, which shows as a gap: it may only when they do not
        // fit.
        let (_, natural, _, _) = self.have.measure(gtk::Orientation::Vertical, WIDTH);
        let scrolls = if natural > CHIPS_HEIGHT {
            gtk::PolicyType::Automatic
        } else {
            gtk::PolicyType::Never
        };
        self.scroll.set_policy(gtk::PolicyType::Never, scrolls);
        if let Some(at) = focused {
            self.refocus(&self.have, at);
        }
    }

    /// What is under the entry: the suggestions, with the one that the keys
    /// chose marked, and the hint "Recent" when the entry is empty.
    pub fn show_offer(&mut self, offer: &Offer, chosen: Option<usize>, entry_is_empty: bool) {
        self.offered_view.set_visible(!offer.entries.is_empty());
        self.hint
            .set_visible(entry_is_empty && !offer.entries.is_empty());
        if self.shown_offer != offer.entries {
            let focused = focused_at(&self.offered).and_then(|at| self.shown_offer.get(at));
            let focused = focused.map(|was| offer.entries.iter().position(|entry| entry == was));
            clear(&self.offered);
            for entry in &offer.entries {
                let text = match entry {
                    Entry::Tag(name) => name.clone(),
                    Entry::Create(name) => gettext("Create “{}”").replace("{}", name),
                };
                let chip = chip::suggestion(&text);
                let (name, input) = (entry.name().to_owned(), self.input.clone());
                chip.connect_clicked(move |_| {
                    let _ = input.send(Input::Add(name.clone()));
                });
                put(&self.offered, &chip);
            }
            self.shown_offer.clone_from(&offer.entries);
            if let Some(at) = focused {
                self.refocus(&self.offered, at);
            }
        }
        let mut told = false;
        for (at, _) in offer.entries.iter().enumerate() {
            let child = i32::try_from(at)
                .ok()
                .and_then(|at| self.offered.child_at_index(at));
            let Some(chip) = child.and_then(|child| child.child()) else {
                continue;
            };
            if chosen == Some(at) {
                chip.add_css_class("tags-chosen");
                // The keyboard stays in the entry: a screen reader is told which
                // suggestion Enter would take.
                chip.update_state(&[gtk::accessible::State::Selected(Some(true))]);
                self.entry
                    .update_relation(&[gtk::accessible::Relation::ActiveDescendant(
                        chip.upcast_ref::<gtk::Accessible>(),
                    )]);
                told = true;
            } else {
                chip.remove_css_class("tags-chosen");
                chip.reset_state(gtk::AccessibleState::Selected);
            }
        }
        if !told {
            self.entry
                .reset_relation(gtk::AccessibleRelation::ActiveDescendant);
        }
    }
}
