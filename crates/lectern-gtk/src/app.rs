// SPDX-FileCopyrightText: 2019 Bilal Elmoussaoui
// SPDX-FileCopyrightText: 2024-2026 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: X11 AND Apache-2.0 AND GPL-3.0-or-later

//! The main window. Until the new screens arrive (Stage 3), it is the empty
//! page "No Article Open" and the menu: nothing talks to Instapaper from here.

use relm4::{
    actions::{RelmAction, RelmActionGroup},
    adw::{self, prelude::AdwDialogExt},
    gtk, main_application, Component, ComponentParts, ComponentSender,
};

use gtk::prelude::{
    AccessibleExtManual, ApplicationExt, GtkApplicationExt, GtkWindowExt, SettingsExt, WidgetExt,
};
use gtk::{gio, glib};

use gettextrs::{gettext, pgettext};

use crate::config::{APP_ID, PROFILE};
use crate::modals::about::AboutDialog;
use url::Url;

pub(super) struct App;

#[derive(Debug)]
pub(super) enum AppMsg {
    Quit,
}

relm4::new_action_group!(pub(super) WindowActionGroup, "win");
relm4::new_stateless_action!(PreferencesAction, WindowActionGroup, "preferences");
relm4::new_stateless_action!(pub(super) ShortcutsAction, WindowActionGroup, "show-help-overlay");
relm4::new_stateless_action!(AboutAction, WindowActionGroup, "about");

#[relm4::component(pub)]
impl Component for App {
    type Init = ();
    type Input = AppMsg;
    type Output = ();
    type CommandOutput = ();
    type Widgets = AppWidgets;

    menu! {
        primary_menu: {
            section! {
                &gettext("_Preferences") => PreferencesAction,
                &gettext("_Keyboard") => ShortcutsAction,
                &gettext("_About Lectern") => AboutAction,
            }
        }
    }

    view! {
        main_window = adw::ApplicationWindow::new(&main_application()) {
            set_visible: true,
            set_title: Some(&gettext("Lectern")),

            connect_close_request[sender] => move |_| {
                sender.input(AppMsg::Quit);
                glib::Propagation::Stop
            },

            add_css_class?: if PROFILE == "Devel" {
                    Some("devel")
                } else {
                    None
                },

            adw::ToolbarView {
                add_top_bar = &adw::HeaderBar {
                    pack_end = &gtk::MenuButton {
                        set_icon_name: "open-menu-symbolic",
                        set_primary: true,
                        // The name and its shortcut, as shell.md's "Tooltips"
                        // has it; the name alone is the accessible label.
                        set_tooltip_markup: Some(&format!(
                            "{} <span alpha=\"60%\">F10</span>",
                            glib::markup_escape_text(&gettext("Main Menu"))
                        )),
                        update_property: &[gtk::accessible::Property::Label(&gettext("Main Menu"))],
                        set_menu_model: Some(&primary_menu),
                    },
                },

                // The reader's quiet empty state (shell.md, "Empty states"):
                // the icon of the To Read area, no description while there is
                // no list to choose from.
                #[wrap(Some)]
                set_content = &adw::StatusPage {
                    set_icon_name: Some("user-bookmarks-symbolic"),
                    set_title: &gettext("No Article Open"),
                },
            },
        }
    }

    fn init(
        _init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self;

        let widgets = view_output!();

        let mut actions = RelmActionGroup::<WindowActionGroup>::new();

        let shortcuts_action = {
            let main_window = widgets.main_window.clone();
            RelmAction::<ShortcutsAction>::new_stateless(move |_| {
                build_shortcuts_dialog().present(Some(&main_window));
            })
        };

        let about_action = {
            RelmAction::<AboutAction>::new_stateless(move |_| {
                AboutDialog::builder().launch(()).detach();
            })
        };

        actions.add_action(shortcuts_action);
        actions.add_action(about_action);
        actions.register_for_widget(&widgets.main_window);

        main_application().set_accels_for_action("win.show-help-overlay", &["<Control>question"]);

        widgets.load_window_size();

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, _sender: ComponentSender<Self>, _root: &Self::Root) {
        match message {
            AppMsg::Quit => main_application().quit(),
        }
    }

    fn shutdown(&mut self, widgets: &mut Self::Widgets, _output: relm4::Sender<Self::Output>) {
        if let Err(error) = widgets.save_window_size() {
            tracing::warn!(%error, "could not save the window size");
        }
    }
}

/// The app's settings, or `None` when its schema is not installed: opening
/// them then aborts the process, as the tests (which install no schema) would
/// see.
fn window_settings() -> Option<gio::Settings> {
    let installed = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup(APP_ID, true))
        .is_some();
    if !installed {
        tracing::warn!("the settings schema is not installed; the window size is not kept");
    }
    installed.then(|| gio::Settings::new(APP_ID))
}

impl AppWidgets {
    fn save_window_size(&self) -> Result<(), glib::BoolError> {
        let Some(settings) = window_settings() else {
            return Ok(());
        };
        let (width, height) = self.main_window.default_size();

        settings.set_int("window-width", width)?;
        settings.set_int("window-height", height)?;

        settings.set_boolean("is-maximized", self.main_window.is_maximized())?;

        Ok(())
    }

    fn load_window_size(&self) {
        let Some(settings) = window_settings() else {
            return;
        };

        let width = settings.int("window-width");
        let height = settings.int("window-height");
        let is_maximized = settings.boolean("is-maximized");

        self.main_window.set_default_size(width, height);

        if is_maximized {
            self.main_window.maximize();
        }
    }
}

fn build_shortcuts_dialog() -> adw::ShortcutsDialog {
    let dialog = adw::ShortcutsDialog::new();

    let general = adw::ShortcutsSection::new(Some(&pgettext("shortcut window", "General")));
    general.add(adw::ShortcutsItem::from_action(
        &pgettext("shortcut window", "Show Shortcuts"),
        "win.show-help-overlay",
    ));
    general.add(adw::ShortcutsItem::from_action(
        &pgettext("shortcut window", "Quit"),
        "app.quit",
    ));
    dialog.add(general);

    dialog
}

/// Checks that `uri` is a web address (`http` or `https`) before the browser
/// gets it: Instapaper keeps whatever address was saved. The error is the
/// scheme, or "none" when `uri` does not parse, the only part of it a log
/// line holds.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the open-in-browser action comes back with the new reader (TAR-075)"
    )
)]
fn check_web_address(uri: &str) -> Result<(), String> {
    match Url::parse(uri) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => Ok(()),
        // Name only well-known schemes: what precedes the colon of an address
        // saved without a scheme could be anything, a user name included.
        Ok(url) => Err(match url.scheme() {
            known @ ("file" | "javascript" | "data" | "ftp" | "mailto") => known.to_string(),
            _ => "other".to_string(),
        }),
        Err(_) => Err("none".to_string()),
    }
}

/// What to report of a failed launch of the browser: its error domain, or
/// `None` when the user dismissed or cancelled it themselves. The message is
/// left out, since it may hold the URL.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the open-in-browser action comes back with the new reader (TAR-075)"
    )
)]
fn launch_failure(error: &glib::Error) -> Option<String> {
    let by_the_user = error.matches(gtk::DialogError::Dismissed)
        || error.matches(gtk::DialogError::Cancelled)
        || error.matches(gio::IOErrorEnum::Cancelled);
    (!by_the_user).then(|| error.domain().as_str().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::widget_inspection::{
        find_all_descendants_by_type, find_descendant_by_type, find_label_with_text,
    };
    use crate::testing::ComponentTester;
    use glib::prelude::ObjectExt;
    use gtk::gio::prelude::MenuModelExt;
    use gtk::prelude::WidgetExt;
    use relm4::adw::prelude::AdwApplicationWindowExt;

    /// Starts the window, on an application that has started: GTK refuses a
    /// window before the `startup` signal.
    fn launch_window() -> ComponentTester<App> {
        main_application()
            .register(gio::Cancellable::NONE)
            .expect("the test application registers");
        let tester = ComponentTester::<App>::launch(());
        tester.process_events();
        tester
    }

    #[gtk::test]
    fn test_the_window_opens_on_the_empty_page() {
        let tester = launch_window();

        let page: adw::StatusPage =
            find_descendant_by_type(tester.widget()).expect("the window has a status page");
        assert_eq!(page.title(), "No Article Open");
        assert_eq!(page.icon_name().as_deref(), Some("user-bookmarks-symbolic"));
        assert!(page.description().is_none_or(|text| text.is_empty()));
        assert!(page.child().is_none(), "the empty page has no action");
    }

    #[gtk::test]
    fn test_the_window_has_the_menu_of_the_app() {
        let tester = launch_window();

        let menu_buttons: Vec<gtk::MenuButton> = find_all_descendants_by_type(tester.widget());
        assert_eq!(menu_buttons.len(), 1);
        let menu_button = &menu_buttons[0];
        assert_eq!(
            menu_button.icon_name().as_deref(),
            Some("open-menu-symbolic")
        );
        assert!(menu_button.is_primary(), "F10 opens the menu");
        let tooltip = menu_button
            .tooltip_markup()
            .expect("the button has a tooltip");
        assert!(tooltip.starts_with("Main Menu "), "{tooltip}");
        assert!(tooltip.contains("F10"), "{tooltip}");
        assert!(
            gtk::test_accessible_has_property(menu_button, gtk::AccessibleProperty::Label),
            "the button has an accessible name"
        );

        let model = menu_button.menu_model().expect("the button has a menu");
        let section = model
            .item_link(0, "section")
            .expect("the menu has one section");
        let labels: Vec<String> = (0..section.n_items())
            .filter_map(|position| {
                section
                    .item_attribute_value(position, "label", None)
                    .and_then(|label| label.get::<String>())
            })
            .collect();
        assert_eq!(labels, ["_Preferences", "_Keyboard", "_About Lectern"]);

        // The sidebar and its login button left with the Instapaper client.
        assert!(find_descendant_by_type::<adw::Sidebar>(tester.widget()).is_none());
        assert!(find_label_with_text(tester.widget(), "Login").is_none());
    }

    #[gtk::test]
    fn test_the_menu_items_have_their_actions() {
        let tester = launch_window();
        let window = tester.widget();

        window
            .activate_action("win.about", None)
            .expect("the About action is on the window");

        assert!(window.visible_dialog().is_none());
        window
            .activate_action("win.show-help-overlay", None)
            .expect("the shortcuts action is on the window");
        let dialog = window.visible_dialog().expect("the shortcuts dialog opens");
        assert!(dialog.is::<adw::ShortcutsDialog>());
        assert_eq!(
            main_application().accels_for_action("win.show-help-overlay"),
            ["<Control>question"]
        );
    }

    #[gtk::test]
    fn test_the_window_is_titled_with_the_name_of_the_app() {
        let tester = launch_window();

        assert_eq!(tester.widget().title().as_deref(), Some("Lectern"));
    }

    #[test]
    fn test_only_web_addresses_go_to_the_browser() {
        assert_eq!(check_web_address("https://example.com/article"), Ok(()));
        assert_eq!(check_web_address("HTTP://example.com/article"), Ok(()));
        assert_eq!(
            check_web_address("file:///home/user/.ssh/id_ed25519"),
            Err("file".to_string())
        );
        assert_eq!(
            check_web_address("javascript:alert(1)"),
            Err("javascript".to_string())
        );
        assert_eq!(check_web_address("not a url"), Err("none".to_string()));
        assert_eq!(
            check_web_address("alice:secret@example.com"),
            Err("other".to_string())
        );
    }

    #[test]
    fn test_a_dismissed_or_cancelled_launch_is_not_a_failure() {
        let dismissed = glib::Error::new(gtk::DialogError::Dismissed, "dismissed");
        let cancelled = glib::Error::new(gtk::DialogError::Cancelled, "cancelled");
        let io_cancelled = glib::Error::new(gio::IOErrorEnum::Cancelled, "cancelled");

        assert_eq!(launch_failure(&dismissed), None);
        assert_eq!(launch_failure(&cancelled), None);
        assert_eq!(launch_failure(&io_cancelled), None);
    }

    #[test]
    fn test_a_failed_launch_reports_the_error_domain_only() {
        let failed = glib::Error::new(
            gtk::DialogError::Failed,
            "could not open https://example.com/private/article",
        );

        assert_eq!(
            launch_failure(&failed).as_deref(),
            Some("gtk-dialog-error-quark")
        );
    }
}
