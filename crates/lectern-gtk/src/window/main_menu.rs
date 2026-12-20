// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Main Menu (TAR-065): the three styles at the top, then Sync Now, and below
//! a line, Preferences, Keyboard Shortcuts and About Lectern (`shell.md`,
//! "Menus"). The button hangs in the header of the list, which gives it its
//! place and opens it with F10, and knows nothing more of it.
//!
//! Every item is an action of the catalog, so that the menu says what the
//! buttons and the shortcuts window say, and shows the key that the
//! application gave the action. The style is not an action: the switcher reads
//! and sets `AdwStyleManager`, and the window writes what it says in the
//! settings (`style::keep`), so the menu needs no settings of its own.

use gettextrs::gettext;
use relm4::adw;
use relm4::gtk::{self, gio};

use adw::prelude::*;

use super::style::Style;
use crate::actions::catalog::Id;

/// The name that the switcher has in the menu's model: a menu item with this
/// `custom` attribute is where `add_child` puts it.
const STYLE: &str = "style";

thread_local! {
    /// Where the keyboard was when F10 opened the menu: GTK leaves it on the
    /// button when the menu closes, and the person goes on from where they
    /// were, as after Save and Edit Tags.
    static CAME_FROM: std::cell::RefCell<gtk::glib::WeakRef<gtk::Widget>> =
        std::cell::RefCell::new(gtk::glib::WeakRef::new());
}

/// Opens the menu from the keyboard (F10), remembering where the keyboard is.
pub fn open_from_the_keyboard(button: &gtk::MenuButton) {
    if !button.is_active() {
        let focus = button.root().and_then(|root| root.focus());
        if let Some(focus) = focus.filter(|focus| !focus.is_ancestor(button)) {
            CAME_FROM.with(|from| from.borrow().set(Some(&focus)));
        }
    }
    button.popup();
}

/// The menu closed: the keyboard goes back to where F10 took it from, if it
/// was left on the button and that place is still on screen.
fn give_back_the_keyboard(button: &gtk::MenuButton) {
    let from = CAME_FROM.with(|from| from.replace(gtk::glib::WeakRef::new()).upgrade());
    let on_the_button = button
        .root()
        .and_then(|root| root.focus())
        .is_some_and(|focus| focus.is_ancestor(button));
    if let Some(from) = from.filter(|from| on_the_button && from.is_mapped()) {
        // Not `grab_focus`: it selects the text of an entry, and the next
        // letter would replace the search that the person was typing.
        super::focus::give(&from);
    }
}

/// The button, with its menu.
pub fn button() -> gtk::MenuButton {
    let button = gtk::MenuButton::new();
    if let Some(icon) = Id::MainMenu.icon(false) {
        button.set_icon_name(icon);
    }
    Id::MainMenu.set_tooltip(&button, false);
    let popover = popover();
    let weak = button.downgrade();
    popover.connect_closed(move |_| {
        // GTK gives the keyboard to the button after this signal. It goes back
        // before the message of the line that was chosen is heard: a dialog
        // returns the keyboard to whoever had it when it opened.
        let weak = weak.clone();
        gtk::glib::idle_add_local_full(gtk::glib::Priority::HIGH, move || {
            if let Some(button) = weak.upgrade() {
                give_back_the_keyboard(&button);
            }
            gtk::glib::ControlFlow::Break
        });
    });
    button.set_popover(Some(&popover));
    button
}

/// The menu: the switcher of the style, the content and the app.
fn popover() -> gtk::PopoverMenu {
    let popover = gtk::PopoverMenu::from_model(Some(&model()));
    popover.add_child(&switcher(), STYLE);
    popover
}

/// What the menu holds. The switcher and Sync Now are one group, as in Text
/// Editor and Ptyxis; the actions of the app itself are the other.
fn model() -> gio::Menu {
    let menu = gio::Menu::new();

    let content = gio::Menu::new();
    let switcher = gio::MenuItem::new(None, None);
    switcher.set_attribute_value("custom", Some(&STYLE.to_variant()));
    content.append_item(&switcher);
    content.append_item(&Id::SyncNow.menu_item());
    menu.append_section(None, &content);

    let lectern = gio::Menu::new();
    for id in [Id::Preferences, Id::KeyboardShortcuts, Id::About] {
        lectern.append_item(&id.menu_item());
    }
    menu.append_section(None, &lectern);
    menu
}

/// The three round swatches: follow the system, light, dark. Each is a radio
/// button with its own name, and the one of the style that the application
/// has is on. Choosing one gives the application that style at once.
fn switcher() -> gtk::Box {
    let switcher = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(18)
        .halign(gtk::Align::Center)
        .css_classes(["style-switcher"])
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    switcher.update_property(&[gtk::accessible::Property::Label(&gettext("Style"))]);

    let mut group: Option<gtk::CheckButton> = None;
    let mut swatches = Vec::new();
    for style in Style::ALL {
        let swatch = swatch(style);
        swatch.set_group(group.as_ref());
        swatch.set_active(Style::current() == style);
        swatch.connect_toggled(move |swatch| {
            if swatch.is_active() {
                style.apply();
            }
        });
        switcher.append(&swatch);
        swatches.push((style, swatch.downgrade()));
        group.get_or_insert(swatch);
    }

    // The style changes by other ways too (the saved one, another window, a
    // test): the swatch that is on follows. The manager outlives the menu, so
    // the closure holds the swatches weakly and ends with the switcher.
    let manager = adw::StyleManager::default();
    let handler = manager.connect_color_scheme_notify(move |manager| {
        let now = Style::of_scheme(manager.color_scheme());
        for (style, swatch) in &swatches {
            if let Some(swatch) = swatch.upgrade() {
                swatch.set_active(*style == now);
            }
        }
    });
    let manager = manager.downgrade();
    let handler = std::cell::Cell::new(Some(handler));
    switcher.connect_destroy(move |_| {
        if let (Some(manager), Some(handler)) = (manager.upgrade(), handler.take()) {
            manager.disconnect(handler);
        }
    });
    switcher
}

/// One swatch: a circle in the colors of its style, with the mark of the
/// chosen one in its corner.
fn swatch(style: Style) -> gtk::CheckButton {
    let circle = gtk::Box::builder()
        .css_classes(["style-circle", &format!("style-{}", style.key())])
        .build();
    let mark = gtk::Image::builder()
        .icon_name("object-select-symbolic")
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .css_classes(["style-mark"])
        .build();
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&circle));
    overlay.add_overlay(&mark);

    let swatch = gtk::CheckButton::builder()
        .child(&overlay)
        .tooltip_text(style.label())
        .css_classes(["style-swatch"])
        .build();
    swatch.update_property(&[gtk::accessible::Property::Label(&style.label())]);
    swatch
        .bind_property("active", &mark, "visible")
        .sync_create()
        .build();
    swatch
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::display::start_application;
    use crate::testing::widget_inspection::find_all_descendants_by_type;

    /// The popover of a new button, inside a window so that it has a display.
    fn menu() -> (gtk::MenuButton, gtk::PopoverMenu) {
        start_application();
        let button = button();
        let popover = button
            .popover()
            .and_downcast::<gtk::PopoverMenu>()
            .expect("the button holds a popover menu");
        (button, popover)
    }

    /// The label, action and `custom` attribute of each item of a section.
    fn items(section: &gio::MenuModel) -> Vec<(Option<String>, Option<String>, Option<String>)> {
        (0..section.n_items())
            .map(|position| {
                let text = |name: &str| {
                    section
                        .item_attribute_value(position, name, None)
                        .and_then(|value| value.get::<String>())
                };
                (text("label"), text("action"), text("custom"))
            })
            .collect()
    }

    #[gtk::test]
    fn the_button_has_its_icon_its_name_with_its_key_and_an_accessible_name() {
        let (button, _) = menu();

        assert_eq!(button.icon_name().as_deref(), Some("open-menu-symbolic"));
        let tooltip = button.tooltip_markup().expect("a tooltip");
        assert!(tooltip.starts_with("Main Menu "), "{tooltip}");
        assert!(tooltip.contains("F10"), "{tooltip}");
        assert!(gtk::test_accessible_has_property(
            &button,
            gtk::AccessibleProperty::Label
        ));
        // F10 is the action's, not GTK's: two ways to the same key would open
        // the menu and close it again.
        assert!(!button.is_primary());
    }

    #[gtk::test]
    fn the_menu_holds_the_style_and_sync_now_then_what_belongs_to_the_app() {
        let (_, popover) = menu();
        let model = popover.menu_model().expect("a model");

        assert_eq!(model.n_items(), 2, "two groups");
        let first = model.item_link(0, "section").expect("a section");
        assert_eq!(
            items(&first),
            [
                (None, None, Some("style".to_owned())),
                (
                    Some("Sync Now".to_owned()),
                    Some("win.sync-now".to_owned()),
                    None
                ),
            ]
        );
        let second = model.item_link(1, "section").expect("a section");
        assert_eq!(
            items(&second),
            [
                (
                    Some("Preferences".to_owned()),
                    Some("win.preferences".to_owned()),
                    None
                ),
                (
                    Some("Keyboard Shortcuts".to_owned()),
                    Some("app.shortcuts".to_owned()),
                    None
                ),
                (
                    Some("About Lectern".to_owned()),
                    Some("win.about".to_owned()),
                    None
                ),
            ]
        );
    }

    #[gtk::test]
    fn the_menu_names_the_actions_of_the_catalog_and_nothing_else() {
        let (_, popover) = menu();
        let model = popover.menu_model().expect("a model");

        for section in 0..model.n_items() {
            let section = model.item_link(section, "section").expect("a section");
            for (label, action, _) in items(&section) {
                let Some(action) = action else { continue };
                let id = Id::from_detailed_name(&action).expect("an action of the catalog");
                assert_eq!(label, Some(id.label()), "{action}");
            }
        }
    }

    #[gtk::test]
    fn the_switcher_has_three_swatches_each_with_a_name_and_one_of_them_on() {
        start_application();
        Style::Dark.apply();
        let switcher = switcher();

        let swatches: Vec<gtk::CheckButton> = find_all_descendants_by_type(&switcher);
        let names: Vec<_> = swatches
            .iter()
            .map(|swatch| swatch.tooltip_text().expect("a tooltip").to_string())
            .collect();
        assert_eq!(
            names,
            ["Follow System Style", "Light Style", "Dark Style"],
            "in the order of the mockup"
        );
        for swatch in &swatches {
            assert!(
                gtk::test_accessible_has_property(swatch, gtk::AccessibleProperty::Label),
                "{:?} has an accessible name",
                swatch.tooltip_text()
            );
            assert!(swatch.is_focusable());
        }
        assert!(gtk::test_accessible_has_property(
            &switcher,
            gtk::AccessibleProperty::Label
        ));
        let on: Vec<_> = swatches.iter().map(gtk::CheckButton::is_active).collect();
        assert_eq!(on, [false, false, true]);
        // The mark of the chosen one shows on it alone.
        let marks: Vec<gtk::Image> = find_all_descendants_by_type(&switcher);
        let shown: Vec<_> = marks.iter().map(WidgetExt::is_visible).collect();
        assert_eq!(shown, [false, false, true]);
    }

    #[gtk::test]
    fn choosing_a_swatch_gives_the_application_that_style_and_a_change_elsewhere_moves_the_mark() {
        start_application();
        Style::System.apply();
        let switcher = switcher();
        let swatches: Vec<gtk::CheckButton> = find_all_descendants_by_type(&switcher);
        assert!(swatches[0].is_active(), "the system's, as it was");

        swatches[2].set_active(true);
        assert_eq!(Style::current(), Style::Dark);
        swatches[1].set_active(true);
        assert_eq!(Style::current(), Style::Light);
        assert!(!swatches[2].is_active(), "one at a time");

        Style::System.apply();
        let on: Vec<_> = swatches.iter().map(gtk::CheckButton::is_active).collect();
        assert_eq!(on, [true, false, false], "the switcher follows the style");
    }

    #[gtk::test]
    fn a_menu_that_is_gone_is_not_held_by_the_manager() {
        start_application();
        let switcher = switcher();
        let swatch = find_all_descendants_by_type::<gtk::CheckButton>(&switcher)[0].downgrade();

        drop(switcher);

        Style::Dark.apply();
        assert!(
            swatch.upgrade().is_none(),
            "a style that changes later finds no swatch to hold on to"
        );
    }
    #[gtk::test]
    fn a_menu_that_is_gone_lets_the_manager_stop_listening_for_it() {
        start_application();
        let manager = adw::StyleManager::default();
        let notify =
            gtk::glib::subclass::SignalId::lookup("notify", adw::StyleManager::static_type())
                .expect("the notify signal");
        let detail = gtk::glib::Quark::from_str("color-scheme");
        let listened =
            || gtk::glib::signal::signal_has_handler_pending(&manager, notify, Some(detail), false);
        assert!(!listened(), "nothing else in this process listens to it");

        let switcher = switcher();
        assert!(listened(), "the switcher follows the style");

        drop(switcher);
        assert!(
            !listened(),
            "the manager is not left calling a menu that is gone"
        );
    }
}
