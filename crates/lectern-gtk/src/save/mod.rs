// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Save an Article (TAR-072): the "+" button of the list's header, and the
//! popover behind it and behind Ctrl+N (`preferences.md`, "The Save popover").
//!
//! What the screen does, and nothing more:
//!
//! - It reads where a save goes from `core.status()` when the popover opens
//!   and from `Event::Status` after that, and draws one of three forms: a
//!   split button with "Also goes to Instapaper", the same with "Goes to
//!   Instapaper once it is connected again", or a plain Save with no caption.
//!   Whether a save really goes to Instapaper is the core's to decide: the
//!   screen only says `SaveTo::Synced` (Save) or `SaveTo::LecternOnly` (Save
//!   Only in Lectern), and the toast follows the `residence` of the answer.
//! - The address is completed and checked by the core's own `Address::parse`:
//!   what it refuses leaves Save dimmed, and Enter on it says "Enter a web
//!   address".
//! - Save closes the popover at once, and the toast comes with the answer. The
//!   new article reaches the list by the core's event; this screen never
//!   changes the selection. An address that is already in the library is not
//!   moved: the toast says where it is and offers Show.
//! - Closing the popover drops what was typed. The clipboard is never read.
//!   What the core could not save is not dropped: it is in the entry when the
//!   popover opens again.
//! - Closed, the popover gives the keyboard back to where Ctrl+N took it from.

mod notices;

use std::collections::VecDeque;

use gettextrs::gettext;
use lectern_core::facade::answer::Saved;
use lectern_core::facade::input::{Address, SaveTo};
use lectern_core::facade::state::{Standing, Status};
use lectern_core::facade::{Event, FacadeError};
use relm4::gtk::{gio, glib};
use relm4::{adw, gtk, ComponentParts, ComponentSender, RelmWidgetExt, SimpleComponent};

use gtk::prelude::*;

use crate::actions::catalog::Id;
use crate::contract::Services;
use crate::core::{ask, listen};
use crate::status::announce;

/// Where a save goes, as the popover has to say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// No account, or the switch is off: nowhere else to save to.
    Plain,
    /// "Also goes to Instapaper".
    Also,
    /// The token stopped (or the keyring cannot be read): the save waits.
    Waits,
}

impl Mode {
    fn of(status: &Status) -> Self {
        match status.standing() {
            Standing::NoAccount | Standing::NotSyncing => Self::Plain,
            Standing::TokenStopped { .. } | Standing::KeyringUnavailable(_) => Self::Waits,
            Standing::Syncing { .. }
            | Standing::InSync { .. }
            | Standing::NeverSynced
            | Standing::Offline { .. } => Self::Also,
        }
    }
}

/// The button and its popover.
pub struct Save {
    services: Services,
    /// The "+" button, to open and close its popover.
    button: gtk::MenuButton,
    /// The address, which the model clears when the popover closes.
    entry: gtk::Entry,
    mode: Mode,
    /// What is typed, when it is a web address.
    address: Option<Address>,
    /// Enter was pressed on something that is not an address.
    refused: bool,
    /// A save went out since the popover opened: a second Enter is not
    /// another save.
    sent: bool,
    /// The addresses that the core could not save, the oldest first: the
    /// popover gives one back each time it opens.
    unsaved: VecDeque<(Address, SaveTo)>,
    /// The address that came back from a "Save Only in Lectern" that failed.
    /// While it is the one in the entry, the popover keeps the form of "nowhere
    /// else to save to" and sends it only to Lectern again. It goes by the
    /// address and not by the changes of the text, whose word (`Typed`) may
    /// come after a later one; closing the popover forgets it.
    local_only: Option<Address>,
    /// What had the keyboard when Ctrl+N was pressed.
    came_from: Option<glib::WeakRef<gtk::Widget>>,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// An action of this screen's was fired: Save an Article… opens the
    /// popover.
    Action(Id),
    /// The popover opened (the screen's own wiring, as the inputs below).
    Opened,
    /// The popover closed, by Esc, a click outside, or a save.
    Closed,
    /// The entry changed: the address it holds, if it holds one.
    Typed(Option<Address>),
    /// Save, Enter, or Save Only in Lectern.
    Submit(SaveTo),
    /// The core's answer to the save of this address.
    Saved(Address, SaveTo, Result<Saved, FacadeError>),
    /// What the core says.
    Core(Event),
}

impl Save {
    /// Whether the address in the entry is the one that must stay in Lectern.
    fn stays_here(&self) -> bool {
        self.local_only.is_some() && self.local_only == self.address
    }

    /// The form that is drawn: the state of the account, except for an address
    /// that must stay in Lectern.
    fn shown(&self) -> Mode {
        if self.stays_here() {
            Mode::Plain
        } else {
            self.mode
        }
    }

    /// The line under the entry, if there is one.
    fn caption(&self) -> Option<String> {
        if self.refused {
            return Some(gettext("Enter a web address"));
        }
        match self.shown() {
            Mode::Plain => None,
            Mode::Also => Some(gettext("Also goes to Instapaper")),
            Mode::Waits => Some(gettext("Goes to Instapaper once it is connected again")),
        }
    }
}

/// Gives the arrow of a split button its name: `set_dropdown_tooltip` gives it
/// a tooltip, and a screen reader meets the toggle inside the menu button that
/// the arrow is, which has no name of its own.
fn name_the_arrow(split: &adw::SplitButton, name: &str) {
    let mut child = split.first_child();
    while let Some(widget) = child {
        if widget.is::<gtk::MenuButton>() {
            for part in [Some(widget.clone()), widget.first_child()]
                .into_iter()
                .flatten()
            {
                part.update_property(&[gtk::accessible::Property::Label(name)]);
            }
        }
        child = widget.next_sibling();
    }
}

#[relm4::component(pub)]
impl SimpleComponent for Save {
    type Init = Init;
    type Input = Input;
    type Output = ();

    view! {
        gtk::MenuButton {
            set_icon_name: "list-add-symbolic",

            #[wrap(Some)]
            set_popover = &gtk::Popover {
                connect_map[sender] => move |_| {
                    let _ = sender.input_sender().send(Input::Opened);
                },
                connect_closed[sender] => move |_| {
                    let _ = sender.input_sender().send(Input::Closed);
                },

                gtk::Box {
                    set_orientation: gtk::Orientation::Vertical,
                    set_spacing: 10,
                    add_css_class: "save-form",

                    gtk::Label {
                        set_label: &gettext("Save an Article"),
                        set_xalign: 0.0,
                        add_css_class: "save-heading",
                    },

                    #[local_ref]
                    entry -> gtk::Entry {
                        set_placeholder_text: Some(&gettext("Paste a link")),
                        set_primary_icon_name: Some("globe-equator-symbolic"),
                        set_input_purpose: gtk::InputPurpose::Url,
                        set_input_hints: gtk::InputHints::NO_SPELLCHECK,
                        set_enable_emoji_completion: false,
                        update_property: &[gtk::accessible::Property::Label(&gettext("Link"))],
                        #[watch]
                        set_class_active: ("error", model.refused),
                        connect_changed[sender] => move |entry| {
                            let _ = sender
                                .input_sender()
                                .send(Input::Typed(Address::parse(&entry.text()).ok()));
                        },
                        connect_activate[sender] => move |_| {
                            let _ = sender.input_sender().send(Input::Submit(SaveTo::Synced));
                        },
                    },

                    #[local_ref]
                    caption -> gtk::Label {
                        set_xalign: 0.0,
                        set_wrap: true,
                        add_css_class: "save-caption",
                        #[watch]
                        set_label: &model.caption().unwrap_or_default(),
                        #[watch]
                        set_visible: model.caption().is_some(),
                        #[watch]
                        set_class_active: ("error", model.refused),
                    },

                    gtk::Box {
                        set_halign: gtk::Align::End,

                        #[name = "split"]
                        adw::SplitButton {
                            set_label: &gettext("Save"),
                            set_menu_model: Some(&menu),
                            set_dropdown_tooltip: &gettext("More Save Options"),
                            add_css_class: "suggested-action",
                            #[watch]
                            set_visible: model.shown() != Mode::Plain,
                            #[watch]
                            set_sensitive: model.address.is_some(),
                            connect_clicked[sender] => move |_| {
                                let _ = sender.input_sender().send(Input::Submit(SaveTo::Synced));
                            },
                        },

                        gtk::Button {
                            set_label: &gettext("Save"),
                            add_css_class: "suggested-action",
                            #[watch]
                            set_visible: model.shown() == Mode::Plain,
                            #[watch]
                            set_sensitive: model.address.is_some(),
                            connect_clicked[sender] => move |_| {
                                let _ = sender.input_sender().send(Input::Submit(SaveTo::Synced));
                            },
                        },
                    },
                },
            },
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        listen(&init.services.core, &sender, Input::Core);

        let entry = gtk::Entry::new();
        let caption = gtk::Label::new(None);
        // A screen reader says where the article goes when it says the entry.
        entry.update_relation(&[gtk::accessible::Relation::DescribedBy(&[
            caption.upcast_ref()
        ])]);
        let menu = gio::Menu::new();
        menu.append(
            Some(&gettext("Save Only in Lectern")),
            Some("save.only-in-lectern"),
        );
        let only_here = gio::SimpleAction::new("only-in-lectern", None);
        only_here.connect_activate({
            let input = sender.input_sender().clone();
            move |_, _| {
                let _ = input.send(Input::Submit(SaveTo::LecternOnly));
            }
        });
        let actions = gio::SimpleActionGroup::new();
        actions.add_action(&only_here);
        root.insert_action_group("save", Some(&actions));
        Id::SaveArticle.set_tooltip(&root, false);

        let model = Self {
            mode: Mode::of(&init.services.core.status()),
            services: init.services,
            button: root.clone(),
            entry: entry.clone(),
            address: None,
            refused: false,
            sent: false,
            unsaved: VecDeque::new(),
            local_only: None,
            came_from: None,
        };
        let widgets = view_output!();
        name_the_arrow(&widgets.split, &gettext("More Save Options"));
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Action(Id::SaveArticle) => {
                if !self.button.is_active() {
                    // A popover that has just closed left the keyboard on "+",
                    // and what it came from is still held.
                    let focus = self.button.root().and_then(|root| root.focus());
                    if let Some(focus) = focus.filter(|focus| !focus.is_ancestor(&self.button)) {
                        self.came_from = Some(focus.downgrade());
                    }
                }
                self.button.popup();
            }
            Input::Opened => {
                self.sent = false;
                self.mode = Mode::of(&self.services.core.status());
                self.give_back_unsaved();
            }
            Input::Closed => {
                self.entry.set_text("");
                self.address = None;
                self.local_only = None;
                self.set_refused(false);
                self.give_back_keyboard();
            }
            Input::Typed(address) => {
                self.address = address;
                self.set_refused(false);
            }
            Input::Submit(to) => self.submit(to, &sender),
            Input::Saved(_, _, Ok(saved)) => self.services.toasts.show(notices::of(&saved)),
            Input::Saved(address, to, Err(error)) => {
                self.services.toasts.error(&error);
                self.unsaved.push_back((address, to));
                if self.button.is_active() {
                    self.give_back_unsaved();
                }
            }
            Input::Core(Event::Status(status)) => self.mode = Mode::of(&status),
            Input::Core(Event::Reload) => self.mode = Mode::of(&self.services.core.status()),
            // Not this screen's action, nor its event.
            Input::Action(_) | Input::Core(_) => {}
        }
    }
}

impl Save {
    /// Saves what is typed, once. Something that is not an address is not
    /// saved: the entry says so.
    fn submit(&mut self, to: SaveTo, sender: &ComponentSender<Self>) {
        if self.sent {
            return;
        }
        let Some(address) = self.address.clone() else {
            self.set_refused(true);
            // From the button: with an entry, GTK 4.24 crashed in the tests (a
            // SIGSEGV on the headless display).
            announce::say(
                &self.button,
                &gettext("Enter a web address"),
                gtk::AccessibleAnnouncementPriority::Medium,
            );
            return;
        };
        // What failed under "Save Only in Lectern" does not go further than it.
        let to = if self.stays_here() {
            SaveTo::LecternOnly
        } else {
            to
        };
        self.sent = true;
        // The popover closes at once; the toast comes with the answer.
        self.button.popdown();
        let task = self.services.core.save_url(address.clone(), to);
        ask(sender, async move { Input::Saved(address, to, task.await) });
    }

    /// Marks the entry as refused, or takes the mark away: red to the eye and
    /// invalid to a screen reader.
    fn set_refused(&mut self, refused: bool) {
        self.refused = refused;
        if refused {
            self.entry.update_state(&[gtk::accessible::State::Invalid(
                gtk::AccessibleInvalidState::True,
            )]);
        } else {
            self.entry.reset_state(gtk::AccessibleState::Invalid);
        }
    }

    /// Puts an address that was not saved in the entry again, chosen whole:
    /// Enter tries it once more, and typing takes its place. It waits when the
    /// person is already writing another.
    fn give_back_unsaved(&mut self) {
        if !self.entry.text().is_empty() {
            return;
        }
        if let Some((address, to)) = self.unsaved.pop_front() {
            self.local_only = (to == SaveTo::LecternOnly).then(|| address.clone());
            self.entry.set_text(address.as_str());
            self.entry.select_region(0, -1);
        }
    }

    /// GTK leaves the keyboard on "+" when the popover closes. With Ctrl+N it
    /// was elsewhere, as on a row of the list, and it goes back there.
    fn give_back_keyboard(&mut self) {
        // It opened again in the meantime: the keyboard is the entry's.
        if self.button.is_active() {
            return;
        }
        let Some(widget) = self.came_from.take().and_then(|from| from.upgrade()) else {
            return;
        };
        let on_the_button = self
            .button
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| focus.is_ancestor(&self.button));
        if on_the_button && widget.is_mapped() {
            widget.grab_focus();
        }
    }
}

#[cfg(test)]
mod neighbours;
#[cfg(test)]
mod pictures;
#[cfg(test)]
mod tests;
