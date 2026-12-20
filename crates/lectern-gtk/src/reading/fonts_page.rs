// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page of the fonts inside the reading settings: the seven embedded fonts
//! and System Font, the custom ones with a button to remove each, Choose an
//! Installed Font… and Import a Font File… (`design/spec/reader.md`,
//! "Reading settings").
//!
//! One page for each [`Role`]: Font (the text), Heading Font (Same as Text
//! first, then the same fonts) and Code Font (System Monospace, then the custom
//! ones). The popover puts the header and the Back button around it, so the
//! page is a title and a body only. What the lists share with the subpage of
//! Preferences is in [`super::font_actions`].

use gettextrs::gettext;
use relm4::adw::prelude::*;
use relm4::{adw, gtk};

use std::rc::Rc;

use super::font_actions::{
    choose_lines, read_failed, Dialogs, FontList, Fonts, Load, Machine, Mode,
};
use super::Role;
use crate::contract::Services;

/// The title of the page of `role`, and its tag in the navigation view.
pub fn title(role: Role) -> (String, &'static str) {
    match role {
        Role::Text => (gettext("Font"), "font"),
        Role::Heading => (gettext("Heading Font"), "heading"),
        Role::Code => (gettext("Code Font"), "code"),
    }
}

/// The widgets of a page, for the code that fills them and for the tests.
pub struct Parts {
    pub page: adw::NavigationPage,
    pub list: Rc<FontList>,
    /// Choose an Installed Font…: on the pages of the text and of the code.
    pub choose: Option<gtk::Button>,
    /// Import a Font File…: on the page of the text only, as in the mockup.
    pub import: Option<gtk::Button>,
}

/// A flat line of the kind that a menu has, for the two ways to add a font.
fn menu_button(label: &str) -> gtk::Button {
    let line = gtk::Label::builder()
        .label(label)
        .xalign(0.0)
        .css_classes(["body"])
        .build();
    gtk::Button::builder()
        .child(&line)
        .css_classes(["flat"])
        .build()
}

/// The page of `role`, empty: the lines come with
/// [`FontList::set_lines`](super::font_actions::FontList::set_lines).
pub fn build(role: Role) -> Parts {
    let (title, tag) = title(role);
    let list = Rc::new(FontList::new(Mode::Choose));
    list.view()
        .update_property(&[gtk::accessible::Property::Label(&title)]);
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .build();
    body.append(list.widget());
    let choose =
        (role != Role::Heading).then(|| menu_button(&gettext("Choose an Installed Font…")));
    let import = (role == Role::Text).then(|| menu_button(&gettext("Import a Font File…")));
    if choose.is_some() {
        body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }
    for button in choose.iter().chain(&import) {
        body.append(button);
    }
    let page = adw::NavigationPage::builder()
        .title(&title)
        .tag(tag)
        .child(&body)
        .build();
    Parts {
        page,
        list,
        choose,
        import,
    }
}

/// The page for one role, with its list and its actions alive: the list shows
/// what the core says, a choice is written through the core, and the buttons
/// add a font. The page owns its actions, and they go with it when it is
/// closed.
pub fn page(role: Role, services: &Services) -> adw::NavigationPage {
    assemble(role, Fonts::of(services), &Dialogs::system()).page
}

/// The page of `role` on `fonts`, with `dialogs` for the two buttons.
pub fn assemble(role: Role, fonts: Rc<Fonts>, dialogs: &Dialogs) -> Parts {
    let parts = build(role);
    let list = Rc::clone(&parts.list);
    fonts.watch({
        let list = Rc::clone(&list);
        move |state| {
            list.set_lines(choose_lines(role, state, &Machine::detect()));
            list.set_problem((state.load == Load::Failed).then(read_failed).as_deref());
        }
    });
    // The list holds the actions weakly: they hold the list (to show it), and
    // the page holds both.
    list.connect_pick({
        let fonts = Rc::downgrade(&fonts);
        move |pick| {
            if let Some(fonts) = fonts.upgrade() {
                fonts.pick(role, pick);
            }
        }
    });
    list.connect_remove({
        let fonts = Rc::downgrade(&fonts);
        move |family| {
            if let Some(fonts) = fonts.upgrade() {
                fonts.remove(family);
            }
        }
    });
    if let Some(button) = &parts.choose {
        let (fonts, open) = (Rc::clone(&fonts), Rc::clone(&dialogs.choose));
        button.connect_clicked(move |button| {
            let fonts = Rc::clone(&fonts);
            open(
                button.upcast_ref(),
                Box::new(move |family| fonts.add_installed(Some(role), family)),
            );
        });
    }
    if let Some(button) = &parts.import {
        let (fonts, open) = (Rc::clone(&fonts), Rc::clone(&dialogs.import));
        button.connect_clicked(move |button| {
            let fonts = Rc::clone(&fonts);
            open(
                button.upcast_ref(),
                Box::new(move |path| fonts.import(Some(role), path)),
            );
        });
    }
    keep_with(&parts.page, fonts, list);
    parts
}

/// Makes the page the owner of its actions and its list: they live as long as
/// the page does, whichever buttons it has.
pub fn keep_with(page: &adw::NavigationPage, fonts: Rc<Fonts>, list: Rc<FontList>) {
    page.connect_realize(move |_| {
        let _ = (&fonts, &list);
    });
}
