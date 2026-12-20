// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The subpage of Custom Fonts: the fonts the owner added, each with a button
//! to remove it (with Undo), Choose an Installed Font… and Import a Font File…
//! (`design/spec/preferences.md`, "Reading").
//!
//! It shows the same list as the Font page of the reading popover and does the
//! same things: both are made by [`crate::reading::font_actions`]. The dialog
//! pushes it as a subpage, so it brings the header that a subpage has; its
//! sizes and widths are those of the standard `AdwPreferencesPage`. What it
//! says (Undo, the failures) goes to the window, which shows it in the dialog
//! while the dialog is open.

use gettextrs::gettext;
use relm4::adw::prelude::*;
use relm4::{adw, gtk};

use std::rc::Rc;

use crate::contract::Services;
use crate::reading::font_actions::{
    manage_lines, read_failed, Dialogs, FontList, Fonts, Load, Machine, Mode,
};
use crate::reading::fonts_page::keep_with;

/// The widgets of the subpage, for the code that fills them and for the tests.
pub struct Parts {
    pub page: adw::NavigationPage,
    pub list: Rc<FontList>,
    pub choose: adw::ButtonRow,
    pub import: adw::ButtonRow,
}

/// The subpage, empty: the lines come with
/// [`FontList::set_lines`](crate::reading::font_actions::FontList::set_lines).
pub fn build() -> Parts {
    let list = Rc::new(FontList::new(Mode::Manage));
    list.view()
        .update_property(&[gtk::accessible::Property::Label(&gettext("Custom Fonts"))]);
    let choose = adw::ButtonRow::builder()
        .title(gettext("Choose an Installed Font…"))
        .build();
    let import = adw::ButtonRow::builder()
        .title(gettext("Import a Font File…"))
        .build();
    let add = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    add.append(&choose);
    add.append(&import);
    let fonts = adw::PreferencesGroup::builder()
        .description(gettext(
            "These fonts join the list in Reading. Lectern copies the files you import, so the originals can move.",
        ))
        .build();
    fonts.add(list.widget());
    let buttons = adw::PreferencesGroup::new();
    buttons.add(&add);
    let content = adw::PreferencesPage::new();
    content.add(&fonts);
    content.add(&buttons);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&content));
    let page = adw::NavigationPage::builder()
        .title(gettext("Custom Fonts"))
        .tag("custom-fonts")
        .child(&toolbar)
        .build();
    Parts {
        page,
        list,
        choose,
        import,
    }
}

/// The subpage, with its list and its actions alive: the same fonts as the
/// Font page of the popover, to remove, and the two ways to add one.
pub fn page(services: &Services) -> adw::NavigationPage {
    assemble(build(), Fonts::of(services), &Dialogs::system()).page
}

/// The subpage `parts` on `fonts`, with `dialogs` for the two buttons.
pub fn assemble(parts: Parts, fonts: Rc<Fonts>, dialogs: &Dialogs) -> Parts {
    let list = Rc::clone(&parts.list);
    fonts.watch({
        let list = Rc::clone(&list);
        move |state| {
            // With nothing added the list is not drawn, only the two buttons.
            list.set_lines(manage_lines(&state.customs, &Machine::detect()));
            list.set_problem((state.load == Load::Failed).then(read_failed).as_deref());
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
    // The font that is added here joins the list of Reading and is not chosen:
    // "These fonts join the list in Reading".
    parts.choose.connect_activated({
        let (fonts, open) = (Rc::clone(&fonts), Rc::clone(&dialogs.choose));
        let page = parts.page.downgrade();
        move |_| {
            let (Some(page), fonts) = (page.upgrade(), Rc::clone(&fonts)) else {
                return;
            };
            open(
                page.upcast_ref(),
                Box::new(move |family| fonts.add_installed(None, family)),
            );
        }
    });
    parts.import.connect_activated({
        let (fonts, open) = (Rc::clone(&fonts), Rc::clone(&dialogs.import));
        let page = parts.page.downgrade();
        move |_| {
            let (Some(page), fonts) = (page.upgrade(), Rc::clone(&fonts)) else {
                return;
            };
            open(
                page.upcast_ref(),
                Box::new(move |path| fonts.import(None, path)),
            );
        }
    });
    keep_with(&parts.page, fonts, list);
    parts
}
