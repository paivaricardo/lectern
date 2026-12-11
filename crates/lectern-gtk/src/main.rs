// SPDX-FileCopyrightText: 2019 Bilal Elmoussaoui
// SPDX-FileCopyrightText: 2024-2026 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: X11 AND Apache-2.0 AND GPL-3.0-or-later

#[rustfmt::skip]
mod config;
mod app;
mod article;
mod date;
mod modals;
mod network;
mod persistence;

#[cfg(test)]
pub mod testing;

use config::{APP_ID, GETTEXT_PACKAGE, LOCALEDIR, RESOURCES_FILE};
use gettextrs::gettext;
use gtk::prelude::{ApplicationExt, GtkApplicationExt, GtkWindowExt};
use gtk::{gio, glib};
use relm4::{
    actions::{AccelsPlus, RelmAction, RelmActionGroup},
    gtk, main_application, RelmApp,
};
use std::io::IsTerminal;
use tracing_subscriber::filter::{EnvFilter, ParseError};

use app::App;

relm4::new_action_group!(AppActionGroup, "app");
relm4::new_stateless_action!(QuitAction, AppActionGroup, "quit");

/// The log filter when `RUST_LOG` is unset: Lectern's own events from INFO up
/// (the interface logs under the binary's name, `lectern`), and only warnings
/// from the libraries.
const DEFAULT_LOG_FILTER: &str = "lectern=info,lectern_core=info,warn";

/// The log filter for a value of `RUST_LOG`: that value when it is set and not
/// blank, else [`DEFAULT_LOG_FILTER`].
fn log_filter(rust_log: Option<&str>) -> Result<EnvFilter, ParseError> {
    let directives = rust_log
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_LOG_FILTER);
    EnvFilter::try_new(directives)
}

/// Sends the `tracing` events to stderr, filtered by `RUST_LOG`. A `RUST_LOG`
/// that does not parse falls back to the default filter, with a warning.
fn init_logging() {
    let rust_log = std::env::var("RUST_LOG").ok();
    let (filter, invalid) = match log_filter(rust_log.as_deref()) {
        Ok(filter) => (filter, None),
        Err(error) => (EnvFilter::new(DEFAULT_LOG_FILTER), Some(error)),
    };

    tracing_subscriber::fmt()
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::FULL)
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        // ANSI colors only on a terminal, not in the journal.
        .with_ansi(std::io::stderr().is_terminal())
        .init();

    if let Some(error) = invalid {
        tracing::warn!(%error, "RUST_LOG does not parse; using the default log filter");
    }
}

fn main() {
    init_logging();
    tracing::info!(
        version = config::VERSION,
        profile = config::PROFILE,
        "starting Lectern"
    );

    // No explicit setlocale() here: GTK4's gtk::init() calls
    // setlocale(LC_ALL, "") internally, and since gettext-rs 0.8 that call
    // is `unsafe` (global state, not thread-safe).
    gtk::init().unwrap();

    gettextrs::bindtextdomain(GETTEXT_PACKAGE, LOCALEDIR).expect("Unable to bind the text domain");
    gettextrs::textdomain(GETTEXT_PACKAGE).expect("Unable to switch to the text domain");

    glib::set_application_name(&gettext("Lectern"));

    let res = gio::Resource::load(RESOURCES_FILE).expect("Could not load gresource file");
    gio::resources_register(&res);

    gtk::Window::set_default_icon_name(APP_ID);

    let app = main_application();
    app.set_resource_base_path(Some("/io/github/paivaricardo/Lectern/"));
    app.set_application_id(Some(APP_ID));
    app.set_flags(gio::ApplicationFlags::HANDLES_OPEN);

    let mut actions = RelmActionGroup::<AppActionGroup>::new();

    let quit_action = {
        let app = app.clone();
        RelmAction::<QuitAction>::new_stateless(move |_| {
            app.quit();
        })
    };
    actions.add_action(quit_action);
    actions.register_for_main_application();

    app.set_accelerators_for_action::<QuitAction>(&["<Control>q"]);

    let app = RelmApp::from_app(app);

    let data = res
        .lookup_data(
            "/io/github/paivaricardo/Lectern/style.css",
            gio::ResourceLookupFlags::NONE,
        )
        .unwrap();
    relm4::set_global_css(&glib::GString::from_utf8_checked(data.to_vec()).unwrap());

    match main_application().windows().first() {
        None => {
            app.visible_on_activate(false).run::<App>(());
        }
        Some(window) => {
            window.present();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::filter::LevelFilter;

    /// The directives of a filter, lower-cased and sorted: `EnvFilter` keeps
    /// its own order.
    fn directives(filter: &EnvFilter) -> Vec<String> {
        let mut directives: Vec<String> = filter
            .to_string()
            .split(',')
            .map(str::to_lowercase)
            .collect();
        directives.sort();
        directives
    }

    #[test]
    fn unset_rust_log_gives_the_default_filter() {
        let filter = log_filter(None).unwrap();
        assert_eq!(
            directives(&filter),
            ["lectern=info", "lectern_core=info", "warn"]
        );
        assert_eq!(filter.max_level_hint(), Some(LevelFilter::INFO));
    }

    #[test]
    fn blank_rust_log_gives_the_default_filter() {
        let filter = log_filter(Some(" ")).unwrap();
        assert_eq!(
            directives(&filter),
            ["lectern=info", "lectern_core=info", "warn"]
        );
    }

    #[test]
    fn rust_log_replaces_the_default_filter() {
        let filter = log_filter(Some("lectern=debug,lectern_core=debug")).unwrap();
        assert_eq!(directives(&filter), ["lectern=debug", "lectern_core=debug"]);
        assert_eq!(filter.max_level_hint(), Some(LevelFilter::DEBUG));
    }

    #[test]
    fn invalid_rust_log_is_an_error() {
        assert!(log_filter(Some("lectern=loud")).is_err());
    }
}
