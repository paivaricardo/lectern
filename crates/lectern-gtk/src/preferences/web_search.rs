// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Web Search group of the Reading page (TAR-106): Search Engine, and
//! Search Address when it is Custom (`design/spec/preferences.md`, "Reading").
//!
//! The group takes the engine that is stored ([`Input::Show`]) and says the
//! engine that the person chose ([`Output::Chosen`]); whoever hosts it reads
//! and writes the setting, as for every row of the page.
//!
//! What a valid address is, is [`SearchAddress::new`], the core's: the group
//! asks it at every change of the text and has no rule of its own. While the
//! text is not valid the entry row is in `.error` and has no Apply button
//! (`AdwEntryRow` cannot make Apply insensitive: the group hides the button of
//! the row, and Enter does nothing).
//!
//! The row keeps `show-apply-button` on while it is on screen, and hides the
//! button itself. Turning the property off and on does not do: `AdwEntryRow`
//! counts a change of the text only while the property is on, so the character
//! that made the address valid would not bring the button until the next one.
//!
//! Custom needs an address, and a stored `Custom` always has one: choosing it
//! with none to use puts the row on screen and stores nothing until the
//! address is applied, so that "Search the Web" keeps the engine it had. An
//! address that the person applied in this session comes back with Custom.

use std::cell::Cell;
use std::rc::Rc;

use gettextrs::gettext;
use lectern_core::reader::engine::{SearchAddress, SearchEngine};
use relm4::adw::prelude::*;
use relm4::{adw, gtk, ComponentParts, ComponentSender, SimpleComponent};

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    /// The engine that is stored.
    pub engine: SearchEngine,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// The engine that is stored now.
    Show(SearchEngine),
    /// The combo moved (the group's own wiring).
    Picked(u32),
    /// The text of the address changed (the group's own wiring).
    Typed,
    /// Apply, or Enter in a valid address (the group's own wiring).
    Apply,
}

/// What it says.
#[derive(Debug, PartialEq, Eq)]
pub enum Output {
    /// The person chose this engine: it is to be stored.
    Chosen(SearchEngine),
}

/// The index of Custom in the combo, after the five engines that need no
/// address.
const CUSTOM: u32 = 5;

/// The names in the combo, in the order of [`SearchEngine::PRESETS`] and then
/// Custom. The brands are not translated.
fn names() -> [String; 6] {
    [
        "DuckDuckGo".to_owned(),
        "Startpage".to_owned(),
        "Ecosia".to_owned(),
        "Google".to_owned(),
        "Bing".to_owned(),
        gettext("Custom"),
    ]
}

/// The row of the combo that shows `engine`.
fn index_of(engine: &SearchEngine) -> u32 {
    SearchEngine::PRESETS
        .iter()
        .position(|preset| preset == engine)
        .and_then(|at| u32::try_from(at).ok())
        .unwrap_or(CUSTOM)
}

/// What the group shows, as plain values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    /// The row of the combo.
    pub choice: u32,
    /// The row of the address, only with Custom.
    pub address: Option<AddressShape>,
    /// The description of the group, as markup.
    pub description: String,
}

/// The row of the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddressShape {
    /// The text can be used: Apply is there.
    pub valid: bool,
    /// The row is red and the group says why. Not for an empty row, which has
    /// nothing wrong yet: it only has nothing.
    pub error: bool,
}

impl Shape {
    /// What shows for the row `chosen` of the combo and the text `typed`.
    pub fn of(chosen: u32, typed: &str) -> Self {
        let custom = chosen == CUSTOM;
        let mut description = gtk::glib::markup_escape_text(&gettext(
            "Where Search the Web sends the text you select.",
        ))
        .to_string();
        let address = custom.then(|| {
            let valid = SearchAddress::new(typed).is_some();
            AddressShape {
                valid,
                error: !valid && !typed.trim().is_empty(),
            }
        });
        if custom {
            description.push(' ');
            description.push_str(&with_code(&gettext(
                "In the address, {} stands for that text.",
            )));
        }
        if address.is_some_and(|row| row.error) {
            description.push('\n');
            description.push_str(&with_code(&error_text()));
        }
        Self {
            choice: chosen,
            address,
            description,
        }
    }
}

/// The sentence of the error, with `{}` where `%s` goes.
fn error_text() -> String {
    gettext("Use a web address that starts with http:// or https:// and has {} in it.")
}

/// `text`, a sentence of the interface with `{}` where `%s` goes, as markup:
/// the sentence is escaped and the `%s` is code.
fn with_code(text: &str) -> String {
    gtk::glib::markup_escape_text(text).replace("{}", "<tt>%s</tt>")
}

/// The button of Apply of an entry row: the row has no way to reach it.
fn apply_button(row: &adw::EntryRow) -> Option<gtk::Button> {
    fn find(widget: &gtk::Widget) -> Option<gtk::Button> {
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            if button.has_css_class("apply-button") {
                return Some(button.clone());
            }
        }
        let mut child = widget.first_child();
        while let Some(each) = child {
            if let Some(found) = find(&each) {
                return Some(found);
            }
            child = each.next_sibling();
        }
        None
    }
    find(row.upcast_ref())
}

/// Scrolls the page that holds `row`, if it scrolls, until the whole row is in
/// it: the focus brings the entry into sight, and not always its padding.
fn bring_into_sight(row: &adw::EntryRow) {
    let Some(scrolled) = row
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
    else {
        return;
    };
    let Some(bounds) = row.compute_bounds(&scrolled) else {
        return;
    };
    let adjustment = scrolled.vadjustment();
    let (top, bottom) = (
        f64::from(bounds.y()),
        f64::from(bounds.y() + bounds.height()),
    );
    let page = f64::from(scrolled.height());
    if bottom > page {
        adjustment.set_value(adjustment.value() + bottom - page);
    } else if top < 0.0 {
        adjustment.set_value(adjustment.value() + top);
    }
}

/// The group.
pub struct WebSearch {
    /// The engine that is stored.
    pub(super) stored: SearchEngine,
    /// Custom is chosen and, as it has no address yet, not stored.
    custom_chosen: bool,
    /// The last address that was stored, so that choosing Custom again brings
    /// it back.
    last_custom: Option<SearchAddress>,
    shape: Shape,
    group: adw::PreferencesGroup,
    engine: adw::ComboRow,
    pub(super) address: adw::EntryRow,
    /// The group is moving its own widgets: that is not the person.
    syncing: Rc<Cell<bool>>,
}

#[relm4::component(pub)]
impl SimpleComponent for WebSearch {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        #[root]
        adw::PreferencesGroup {
            set_title: &gettext("Web Search"),
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let syncing = Rc::new(Cell::new(false));
        let names = names();
        let engine = adw::ComboRow::builder()
            .title(gettext("Search Engine"))
            .model(&gtk::StringList::new(
                &names.iter().map(String::as_str).collect::<Vec<_>>(),
            ))
            .build();
        let address = adw::EntryRow::builder()
            .title(gettext("Search Address"))
            .input_purpose(gtk::InputPurpose::Url)
            .input_hints(gtk::InputHints::NO_SPELLCHECK)
            .show_apply_button(true)
            .build();
        root.add(&engine);
        root.add(&address);

        let input = sender.input_sender().clone();
        engine.connect_selected_notify({
            let (input, syncing) = (input.clone(), Rc::clone(&syncing));
            move |row| {
                if !syncing.get() {
                    let _ = input.send(Input::Picked(row.selected()));
                }
            }
        });
        address.connect_changed({
            let (input, syncing) = (input.clone(), Rc::clone(&syncing));
            move |_| {
                if !syncing.get() {
                    let _ = input.send(Input::Typed);
                }
            }
        });
        address.connect_apply({
            let input = input.clone();
            move |_| {
                let _ = input.send(Input::Apply);
            }
        });

        let last_custom = match &init.engine {
            SearchEngine::Custom(address) => Some(address.clone()),
            _ => None,
        };
        let mut model = Self {
            stored: init.engine,
            custom_chosen: false,
            last_custom,
            shape: Shape::of(0, ""),
            group: root.clone(),
            engine,
            address,
            syncing,
        };
        model.show(&model.stored.clone(), true);
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Show(engine) => {
                // An engine that this group did not ask for comes from
                // somewhere else, and an address is complete: what was half
                // chosen here is let go.
                if engine != self.stored || matches!(engine, SearchEngine::Custom(_)) {
                    self.custom_chosen = false;
                }
                self.show(&engine, false);
            }
            Input::Picked(at) => self.picked(at, &sender),
            Input::Typed => self.reshape(),
            Input::Apply => {
                if let Some(address) = SearchAddress::new(self.address.text().as_str()) {
                    let _ = sender.output(Output::Chosen(SearchEngine::Custom(address)));
                }
            }
        }
    }
}

impl WebSearch {
    /// Shows the engine `stored`. The text of the address is put in the row
    /// only when the stored address is not the one that was shown (or at the
    /// start): what the person is typing is not taken from under the cursor
    /// by a change of another setting.
    fn show(&mut self, stored: &SearchEngine, first: bool) {
        let new_address = match stored {
            SearchEngine::Custom(address) => {
                let changed = self.last_custom.as_ref() != Some(address);
                self.last_custom = Some(address.clone());
                changed || first || !matches!(self.stored, SearchEngine::Custom(_))
            }
            _ => false,
        };
        self.stored = stored.clone();
        let chosen = if self.custom_chosen {
            CUSTOM
        } else {
            index_of(stored)
        };
        self.syncing.set(true);
        if self.engine.selected() != chosen {
            self.engine.set_selected(chosen);
        }
        self.syncing.set(false);
        if new_address {
            if let SearchEngine::Custom(address) = stored {
                self.set_text(address.as_str());
            }
        }
        self.reshape();
    }

    /// The combo moved: a preset is stored at once; Custom is stored when it
    /// has an address to be stored with.
    fn picked(&mut self, at: u32, sender: &ComponentSender<Self>) {
        // Nothing here compares with `stored`: it is what the core said last,
        // and a choice that was made while an answer is on its way (this
        // engine, then another, then this one again) is the person's last
        // word. The combo cannot move to the row that it shows.
        if at == CUSTOM {
            self.custom_chosen = true;
            if let Some(address) = self.last_custom.clone() {
                self.set_text(address.as_str());
                self.reshape();
                let _ = sender.output(Output::Chosen(SearchEngine::Custom(address)));
            } else {
                self.set_text("");
                self.reshape();
                self.focus_address_when_it_has_a_size();
            }
            return;
        }
        let Some(engine) = usize::try_from(at)
            .ok()
            .and_then(|at| SearchEngine::PRESETS.get(at))
        else {
            return;
        };
        self.custom_chosen = false;
        self.reshape();
        let _ = sender.output(Output::Chosen(engine.clone()));
    }

    /// The row has just come on screen and has no size yet: the focus goes to
    /// it when it has one, so that the page scrolls to the place where it is
    /// and not to the place where it was to be.
    fn focus_address_when_it_has_a_size(&self) {
        self.address.add_tick_callback(|row, _| {
            if row.height() > 0 && row.is_mapped() {
                row.grab_focus();
                bring_into_sight(row);
                gtk::glib::ControlFlow::Break
            } else if !row.is_visible() {
                gtk::glib::ControlFlow::Break
            } else {
                gtk::glib::ControlFlow::Continue
            }
        });
    }

    /// Puts `text` in the row, as the group's own and not the person's.
    fn set_text(&self, text: &str) {
        let was = self.syncing.replace(true);
        // The button is for what the person types: the text that the group
        // puts in does not call for it, and the row does not count it while
        // the property is off.
        self.address.set_show_apply_button(false);
        self.address.set_text(text);
        self.address.set_show_apply_button(true);
        self.syncing.set(was);
    }

    /// Copies the shape to the widgets.
    fn reshape(&mut self) {
        self.shape = Shape::of(self.engine.selected(), self.address.text().as_str());
        self.group.set_description(Some(&self.shape.description));
        let Some(row) = self.shape.address else {
            self.address.set_visible(false);
            return;
        };
        self.address.set_visible(true);
        match apply_button(&self.address) {
            Some(button) => {
                self.address.set_show_apply_button(true);
                button.set_visible(row.valid);
            }
            // A row that has none to hide: the property is all there is.
            None => self.address.set_show_apply_button(row.valid),
        }
        let widget = self.address.upcast_ref::<gtk::Widget>();
        if row.error {
            self.address.add_css_class("error");
            // A screen reader hears the same as the eye reads.
            widget.update_state(&[gtk::accessible::State::Invalid(
                gtk::AccessibleInvalidState::True,
            )]);
            widget.update_property(&[gtk::accessible::Property::Description(
                &error_text().replace("{}", "%s"),
            )]);
        } else {
            self.address.remove_css_class("error");
            widget.update_state(&[gtk::accessible::State::Invalid(
                gtk::AccessibleInvalidState::False,
            )]);
            widget.reset_property(gtk::AccessibleProperty::Description);
        }
    }
}

#[cfg(test)]
mod tests;
