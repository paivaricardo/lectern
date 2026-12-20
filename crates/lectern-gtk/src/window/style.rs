// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The style of the windows: follow the system, light or dark (`shell.md`,
//! "Menus").
//!
//! The style is the look of every window of Lectern on this machine, so it is
//! the application's, not a window's: `AdwStyleManager` is one for the whole
//! process. This module reads the key `style` before the first frame, applies
//! it there, and writes the key back whenever the manager's scheme changes,
//! whoever changed it (the switcher of Main Menu, a test, the key itself).

use gettextrs::gettext;
use relm4::adw;
use relm4::gtk::{self, gio, glib};

use adw::prelude::*;

/// One of the three looks that Main Menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// What the system says, light or dark, and the changes it makes.
    System,
    Light,
    Dark,
}

impl Style {
    /// The three, in the order of the switcher.
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    /// Its value in the key `style`, one of the choices of the schema.
    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// The style that a value of the key stands for.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.key() == key)
    }

    /// What the switcher calls it: its tooltip and its accessible name
    /// (`shell.md`, "Tooltips": the same words everywhere).
    pub fn label(self) -> String {
        match self {
            Self::System => gettext("Follow System Style"),
            Self::Light => gettext("Light Style"),
            Self::Dark => gettext("Dark Style"),
        }
    }

    /// The scheme of `AdwStyleManager` that gives this look.
    pub fn scheme(self) -> adw::ColorScheme {
        match self {
            Self::System => adw::ColorScheme::Default,
            Self::Light => adw::ColorScheme::ForceLight,
            Self::Dark => adw::ColorScheme::ForceDark,
        }
    }

    /// The style that a scheme comes from. A scheme that only prefers a look
    /// still follows the system.
    pub fn of_scheme(scheme: adw::ColorScheme) -> Self {
        match scheme {
            adw::ColorScheme::ForceLight => Self::Light,
            adw::ColorScheme::ForceDark => Self::Dark,
            _ => Self::System,
        }
    }

    /// The style that the application has now.
    pub fn current() -> Self {
        Self::of_scheme(adw::StyleManager::default().color_scheme())
    }

    /// Gives the application this style.
    pub fn apply(self) {
        adw::StyleManager::default().set_color_scheme(self.scheme());
    }

    /// What `settings` holds. A value that means nothing, or no settings at
    /// all, is the system's.
    pub fn load(settings: Option<&gio::Settings>) -> Self {
        settings
            .and_then(|settings| Self::from_key(&settings.string("style")))
            .unwrap_or(Self::System)
    }

    /// Writes this style in the key.
    ///
    /// # Errors
    ///
    /// The key could not be written (the schema is not the one of this app).
    pub fn save(self, settings: &gio::Settings) -> Result<(), glib::BoolError> {
        settings.set_string("style", self.key())
    }
}

/// Applies the saved style, before the first frame, and from then on writes
/// the key whenever the application's scheme changes. The connection ends with
/// `window`: the manager outlives every window.
pub fn keep(window: &impl IsA<gtk::Widget>, settings: Option<gio::Settings>) {
    Style::load(settings.as_ref()).apply();
    let Some(settings) = settings else {
        return;
    };
    let manager = adw::StyleManager::default();
    let handler = manager.connect_color_scheme_notify(move |manager| {
        // A style that cannot be saved is not worth a message to the person:
        // the look has changed all the same, and the next run is the system's.
        if let Err(error) = Style::of_scheme(manager.color_scheme()).save(&settings) {
            tracing::warn!("the style was not saved: {error}");
        }
    });
    let manager = manager.downgrade();
    let handler = std::cell::Cell::new(Some(handler));
    window.connect_destroy(move |_| {
        if let (Some(manager), Some(handler)) = (manager.upgrade(), handler.take()) {
            manager.disconnect(handler);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::restore::tests::settings_in_memory;

    #[test]
    fn each_style_has_its_own_value_in_the_key_and_it_comes_back() {
        let keys: Vec<_> = Style::ALL.into_iter().map(Style::key).collect();
        assert_eq!(keys, ["system", "light", "dark"]);
        for style in Style::ALL {
            assert_eq!(Style::from_key(style.key()), Some(style));
        }
        assert_eq!(Style::from_key("Dark"), None);
        assert_eq!(Style::from_key(""), None);
    }

    #[test]
    fn each_style_has_a_name_that_says_it_and_a_scheme_that_gives_it() {
        assert_eq!(Style::System.label(), "Follow System Style");
        assert_eq!(Style::Light.label(), "Light Style");
        assert_eq!(Style::Dark.label(), "Dark Style");
        assert_eq!(Style::System.scheme(), adw::ColorScheme::Default);
        assert_eq!(Style::Light.scheme(), adw::ColorScheme::ForceLight);
        assert_eq!(Style::Dark.scheme(), adw::ColorScheme::ForceDark);
        for style in Style::ALL {
            assert_eq!(Style::of_scheme(style.scheme()), style);
        }
        // A scheme that only prefers a look follows the system.
        assert_eq!(
            Style::of_scheme(adw::ColorScheme::PreferDark),
            Style::System
        );
        assert_eq!(
            Style::of_scheme(adw::ColorScheme::PreferLight),
            Style::System
        );
    }

    #[test]
    fn a_new_installation_follows_the_system_and_so_does_a_key_that_means_nothing() {
        assert_eq!(Style::load(None), Style::System);
        let settings = settings_in_memory();
        assert_eq!(Style::load(Some(&settings)), Style::System);
    }

    #[test]
    fn what_is_saved_is_what_is_loaded() {
        let settings = settings_in_memory();
        for style in Style::ALL {
            style.save(&settings).expect("saved");
            assert_eq!(Style::load(Some(&settings)), style);
        }
    }

    #[gtk::test]
    fn applying_a_style_gives_it_to_the_whole_application() {
        crate::testing::display::start_application();
        for style in Style::ALL {
            style.apply();
            assert_eq!(Style::current(), style);
            assert_eq!(adw::StyleManager::default().color_scheme(), style.scheme());
        }
    }

    #[gtk::test]
    fn the_saved_style_is_applied_at_once_and_a_change_of_it_is_saved() {
        crate::testing::display::start_application();
        let settings = settings_in_memory();
        Style::Dark.save(&settings).expect("saved");
        let window = gtk::Window::new();

        keep(&window, Some(settings.clone()));

        assert_eq!(Style::current(), Style::Dark, "before the first frame");
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceLight);
        assert_eq!(Style::load(Some(&settings)), Style::Light);
        Style::System.apply();
        assert_eq!(Style::load(Some(&settings)), Style::System);

        // Once the window is gone (GTK says "destroy" when the last hold on it
        // lets go), the manager no longer writes to its settings.
        window.destroy();
        drop(window);
        Style::Dark.apply();
        assert_eq!(Style::load(Some(&settings)), Style::System);
    }

    #[gtk::test]
    fn with_no_settings_the_style_is_applied_and_nothing_is_written() {
        crate::testing::display::start_application();
        let window = gtk::Window::new();

        keep(&window, None);

        assert_eq!(Style::current(), Style::System);
        window.destroy();
    }
}
