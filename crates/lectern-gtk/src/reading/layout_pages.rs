// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The two other pages of the reading settings: Text Layout (Line Height to
//! Hyphenate, and Reset to Defaults) and Advanced (Heading Font, Code Font,
//! Preferences) (`design/spec/reader.md`, "Reading settings").
//!
//! Each of the six numbers has a row with its name, its value and two round
//! buttons, Decrease and Increase. A button that is held repeats, and goes off
//! at the end of the range; every step is a function of what is stored, as the
//! rest of the popover (see [`super::popover::Live`]).
//!
//! A page here is an `AdwNavigationPage` with its title and its content and no
//! header: [`super::popover::push`] puts the back button around it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gettextrs::{gettext, ngettext};
use lectern_core::reader::settings::ReaderSettings;
use relm4::gtk::{gdk, glib};
use relm4::{adw, gtk};

use gtk::prelude::*;

use super::popover::{
    command_row, font_family, font_name, page_row, push, set_face, system_monospace_family, Live,
};
use super::Role;
use crate::actions::catalog;
use crate::contract::Services;

/// How long a button that is held waits before it repeats, and how often it
/// repeats after that.
const FIRST_REPEAT: Duration = Duration::from_millis(400);
const REPEAT: Duration = Duration::from_millis(100);

// --- Text Layout -------------------------------------------------------------------

/// One of the six numbers.
struct Spin {
    name: String,
    decrease: String,
    increase: String,
    value: fn(&ReaderSettings) -> String,
    can_decrease: fn(&ReaderSettings) -> bool,
    can_increase: fn(&ReaderSettings) -> bool,
    decrease_by_a_step: fn(&mut ReaderSettings),
    increase_by_a_step: fn(&mut ReaderSettings),
}

/// A `Spin` of the setting `$field`, a stepped number of the core.
macro_rules! spin {
    ($field:ident, $name:expr, $decrease:expr, $increase:expr, $value:expr) => {
        Spin {
            name: $name,
            decrease: $decrease,
            increase: $increase,
            value: $value,
            can_decrease: |settings| settings.$field.down().is_some(),
            can_increase: |settings| settings.$field.up().is_some(),
            decrease_by_a_step: |settings| {
                if let Some(next) = settings.$field.down() {
                    settings.$field = next;
                }
            },
            increase_by_a_step: |settings| {
                if let Some(next) = settings.$field.up() {
                    settings.$field = next;
                }
            },
        }
    };
}

/// The six rows, in the order of the design.
fn spins() -> Vec<Spin> {
    vec![
        spin!(
            line_height,
            gettext("Line Height"),
            gettext("Decrease Line Height"),
            gettext("Increase Line Height"),
            |settings| format!("{:.1}", settings.line_height.get())
        ),
        spin!(
            paragraph_spacing,
            gettext("Paragraph Spacing"),
            gettext("Decrease Paragraph Spacing"),
            gettext("Increase Paragraph Spacing"),
            |settings| paragraph_spacing(settings.paragraph_spacing.get())
        ),
        spin!(
            word_spacing,
            gettext("Word Spacing"),
            gettext("Decrease Word Spacing"),
            gettext("Increase Word Spacing"),
            |settings| signed_percent(settings.word_spacing.get())
        ),
        spin!(
            letter_spacing,
            gettext("Letter Spacing"),
            gettext("Decrease Letter Spacing"),
            gettext("Increase Letter Spacing"),
            |settings| signed_percent(settings.letter_spacing.get())
        ),
        spin!(
            column_width,
            gettext("Column Width"),
            gettext("Decrease Column Width"),
            gettext("Increase Column Width"),
            |settings| characters(settings.column_width.get())
        ),
        spin!(
            margins,
            gettext("Margins"),
            gettext("Decrease Margins"),
            gettext("Increase Margins"),
            |settings| pixels(settings.margins.get())
        ),
    ]
}

/// "1.0", "1.25", "0.5"; 0 is "Indent", the first line of a paragraph.
fn paragraph_spacing(em: f64) -> String {
    if em == 0.0 {
        return gettext("Indent");
    }
    let text = format!("{em:.2}");
    // One decimal at least: "1.0", and "1.25" keeps its two.
    match text.strip_suffix('0') {
        Some(short) => short.to_owned(),
        None => text,
    }
}

/// "Normal" at 0, otherwise the share with its sign: "+15%", "−10%".
fn signed_percent(percent: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the setting is a whole number from -10 to 50"
    )]
    let percent = percent as i32;
    match percent {
        0 => gettext("Normal"),
        1.. => format!("+{percent}%"),
        _ => format!("\u{2212}{}%", percent.abs()),
    }
}

/// "65 characters".
fn characters(count: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the setting is a whole number from 45 to 90"
    )]
    let count = count as u32;
    ngettext("{count} character", "{count} characters", count)
        .replace("{count}", &count.to_string())
}

/// "24 px".
fn pixels(count: f64) -> String {
    gettext("{count} px").replace("{count}", &format!("{count}"))
}

/// The page of Text Layout.
pub fn text_layout(live: &Rc<Live>) -> adw::NavigationPage {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.add_css_class("reading-page");

    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for spin in spins() {
        rows.append(&spin_row(live, &spin));
    }
    page.append(&rows);

    let switches = gtk::Box::new(gtk::Orientation::Vertical, 0);
    switches.add_css_class("reading-switches");
    switches.append(&switch_row(
        live,
        &gettext("Justify"),
        |settings| settings.justify,
        |settings, on| settings.justify = on,
    ));
    switches.append(&switch_row(
        live,
        &gettext("Hyphenate"),
        |settings| settings.hyphenate,
        |settings, on| settings.hyphenate = on,
    ));
    page.append(&switches);

    let reset = gtk::Button::builder()
        .label(gettext("Reset to Defaults"))
        .css_classes(["flat", "reading-reset"])
        .halign(gtk::Align::Center)
        .build();
    reset.connect_clicked({
        let live = Rc::clone(live);
        move |_| live.change(ReaderSettings::reset_text_layout)
    });
    page.append(&reset);

    adw::NavigationPage::new(&page, &gettext("Text Layout"))
}

/// A row with a number: its name, its value and Decrease and Increase.
fn spin_row(live: &Rc<Live>, spin: &Spin) -> gtk::Box {
    let row = gtk::Box::builder()
        .spacing(4)
        .css_classes(["reading-spin"])
        .build();
    let name = gtk::Label::builder()
        .label(&spin.name)
        .hexpand(true)
        .halign(gtk::Align::Start)
        .build();
    let value = gtk::Label::builder()
        .css_classes(["dim-label", "numeric", "reading-value"])
        .halign(gtk::Align::End)
        .xalign(1.0)
        // The width of the widest value, so that the page does not lay itself
        // out again, and take the press from the button, when a value changes.
        .width_chars(14)
        .margin_start(12)
        .build();
    let decrease = round_button("value-decrease-symbolic", &spin.decrease);
    let increase = round_button("value-increase-symbolic", &spin.increase);
    repeat(&decrease, {
        let (live, step) = (Rc::clone(live), spin.decrease_by_a_step);
        move || live.change(step)
    });
    repeat(&increase, {
        let (live, step) = (Rc::clone(live), spin.increase_by_a_step);
        move || live.change(step)
    });
    row.append(&name);
    row.append(&value);
    row.append(&decrease);
    row.append(&increase);

    let show = {
        let (value, decrease, increase) = (
            value.downgrade(),
            decrease.downgrade(),
            increase.downgrade(),
        );
        let (text, can_decrease, can_increase) = (spin.value, spin.can_decrease, spin.can_increase);
        move |settings: &ReaderSettings| {
            let (Some(value), Some(decrease), Some(increase)) =
                (value.upgrade(), decrease.upgrade(), increase.upgrade())
            else {
                return;
            };
            let said = text(settings);
            value.set_label(&said);
            // The value is read with each of the buttons that change it.
            for button in [&decrease, &increase] {
                button.update_property(&[gtk::accessible::Property::Description(&said)]);
            }
            // A button that goes off with the focus in it leaves the focus
            // nowhere, and the keys (Esc) go nowhere: it goes to the other.
            // Not to the other button: a key that is held (Space, Enter) would
            // press it, and the value would go to the other end. To the row.
            if (decrease.has_focus() && !can_decrease(settings))
                || (increase.has_focus() && !can_increase(settings))
            {
                if let Some(row) = decrease.parent() {
                    row.set_focusable(true);
                    row.grab_focus();
                }
            }
            decrease.set_sensitive(can_decrease(settings));
            increase.set_sensitive(can_increase(settings));
        }
    };
    show(&live.settings());
    live.subscribe_for(&row, show);
    row
}

fn round_button(icon: &str, name: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .css_classes(["circular", "reading-step"])
        .tooltip_text(name)
        .valign(gtk::Align::Center)
        .build();
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    button
}

/// Makes `act` what the button does when it is pressed, and again and again
/// while it is held. A key (Space, Enter) acts once, as a button does.
///
/// The press takes the sequence, so the button's own click, which comes with
/// the release, does not act a second time.
fn repeat(button: &gtk::Button, act: impl Fn() + 'static) {
    let act = Rc::new(act);
    button.connect_clicked({
        let act = Rc::clone(&act);
        move |_| act()
    });
    // The hold that counts: a release, or another press, ends the one before.
    let hold = Rc::new(Cell::new(0_u32));
    let press = gtk::GestureClick::builder()
        .button(gdk::BUTTON_PRIMARY)
        .propagation_phase(gtk::PropagationPhase::Capture)
        .build();
    press.connect_pressed({
        let (act, hold, button) = (Rc::clone(&act), Rc::clone(&hold), button.downgrade());
        move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let this = hold.get().wrapping_add(1);
            hold.set(this);
            act();
            let (act, hold, button) = (Rc::clone(&act), Rc::clone(&hold), button.clone());
            glib::timeout_add_local_once(FIRST_REPEAT, move || {
                if hold.get() != this {
                    return;
                }
                glib::timeout_add_local(REPEAT, move || {
                    // It goes off at the end of the range: nothing to repeat.
                    let pressed = hold.get() == this;
                    let enabled = button.upgrade().is_some_and(|button| button.is_sensitive());
                    if pressed && enabled {
                        act();
                        glib::ControlFlow::Continue
                    } else {
                        glib::ControlFlow::Break
                    }
                });
            });
        }
    });
    let release = {
        let hold = Rc::clone(&hold);
        Rc::new(move || hold.set(hold.get().wrapping_add(1)))
    };
    press.connect_released({
        let release = Rc::clone(&release);
        move |_, _, _, _| release()
    });
    press.connect_cancel({
        let release = Rc::clone(&release);
        move |_, _| release()
    });
    // No `stopped`: it comes when the time of a double click is over, at about
    // the time the repeat begins, and the button is still held.
    button.add_controller(press);
}

/// A row with a switch.
fn switch_row(
    live: &Rc<Live>,
    name: &str,
    get: fn(&ReaderSettings) -> bool,
    set: fn(&mut ReaderSettings, bool),
) -> gtk::Box {
    let label = gtk::Label::builder()
        .label(name)
        .halign(gtk::Align::Start)
        .hexpand(true)
        .xalign(0.0)
        .build();
    let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
    switch.update_relation(&[gtk::accessible::Relation::LabelledBy(&[label.upcast_ref()])]);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("reading-switch");
    row.append(&label);
    row.append(&switch);

    let syncing = Rc::new(Cell::new(false));
    switch.connect_active_notify({
        let (live, syncing) = (Rc::clone(live), Rc::clone(&syncing));
        move |switch| {
            if syncing.get() {
                return;
            }
            let on = switch.is_active();
            live.change(move |settings| set(settings, on));
        }
    });

    let show = {
        let (switch, syncing) = (switch.downgrade(), Rc::clone(&syncing));
        move |settings: &ReaderSettings| {
            let Some(switch) = switch.upgrade() else {
                return;
            };
            syncing.set(true);
            switch.set_active(get(settings));
            syncing.set(false);
        }
    };
    show(&live.settings());
    live.subscribe_for(&row, show);
    row
}

// --- Advanced ------------------------------------------------------------------------

/// The page of Advanced: the fonts of the headings and of the code, and
/// Preferences.
pub fn advanced(live: &Rc<Live>, services: &Services, fonts: bool) -> adw::NavigationPage {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 6);
    page.add_css_class("reading-page");

    // The rows of the fonts open the pages of the fonts: `fonts` is whether
    // they are in the build (`popover::FONT_ROW`).
    let (heading, heading_value) = page_row(&gettext("Heading Font"));
    let (code, code_value) = page_row(&gettext("Code Font"));
    for (row, role) in [(&heading, Role::Heading), (&code, Role::Code)] {
        let services = services.clone();
        row.connect_clicked(move |row| push(row, &super::fonts_page::page(role, &services)));
    }
    let group = gtk::Box::new(gtk::Orientation::Vertical, 0);
    group.add_css_class("reading-group");
    group.append(&heading);
    group.append(&code);
    if fonts {
        page.append(&group);
    }

    let show = {
        let (heading, code) = (heading_value.downgrade(), code_value.downgrade());
        move |settings: &ReaderSettings| {
            if let Some(heading) = heading.upgrade() {
                if let Some(font) = &settings.heading_font {
                    heading.set_label(&font_name(font));
                    set_face(&heading, font_family(font).as_deref());
                } else {
                    heading.set_label(&gettext("Same as Text"));
                    set_face(&heading, None);
                }
            }
            if let Some(code) = code.upgrade() {
                if let Some(family) = &settings.code_font {
                    code.set_label(family.as_str());
                    set_face(&code, Some(family.as_str()));
                } else {
                    code.set_label(&gettext("System Monospace"));
                    set_face(&code, system_monospace_family().as_deref());
                }
            }
        }
    };
    show(&live.settings());
    live.subscribe_for(&page, show);

    if fonts {
        page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }
    let preferences = command_row(
        &catalog::Id::Preferences.label(),
        catalog::Id::Preferences.accels().first().copied(),
    );
    preferences.set_action_name(Some(&catalog::Id::Preferences.detailed_name()));
    preferences.connect_clicked(|row| {
        if let Some(popover) = row
            .ancestor(gtk::Popover::static_type())
            .and_then(|popover| popover.downcast::<gtk::Popover>().ok())
        {
            popover.popdown();
        }
    });
    let group = gtk::Box::new(gtk::Orientation::Vertical, 0);
    group.add_css_class("reading-group");
    group.append(&preferences);
    page.append(&group);

    adw::NavigationPage::new(&page, &gettext("Advanced"))
}

#[cfg(test)]
mod tests;
