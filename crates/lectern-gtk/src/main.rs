// SPDX-FileCopyrightText: 2019 Bilal Elmoussaoui
// SPDX-FileCopyrightText: 2024-2026 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: X11 AND Apache-2.0 AND GPL-3.0-or-later

#[rustfmt::skip]
mod config;
#[allow(
    dead_code,
    reason = "the old bridge, which nothing uses since TAR-101: TAR-102 removes it"
)]
mod article;
mod modals;
mod styles;

// The modules of the reader of Stage 4 (TAR-090): each folder starts as a
// skeleton with an `attach` hook that the article column or the window calls,
// and the task that owns it writes the body.
pub mod findbar;
pub mod fullscreen;
pub mod lookup;
pub mod reading;
pub mod selection;
pub mod webview;
pub mod zen;

// The screens of the new interface (TAR-064), each built on its own with the
// tests of its folder, and the window (TAR-065) that puts them together and
// that `run` opens.
pub mod actions;
pub mod contract;
pub mod core;
#[cfg(test)]
pub mod example;
pub mod folders;
pub mod list;
pub mod preferences;
pub mod reader;
pub mod save;
pub mod sections;
pub mod status;
pub mod tags;
pub mod window;

#[cfg(test)]
mod icons;
#[cfg(test)]
pub mod testing;

use anyhow::Context;
use config::{APP_ID, GETTEXT_PACKAGE, LOCALEDIR, RESOURCES_FILE};
use gettextrs::gettext;
use gtk::prelude::{ApplicationExt, NetworkMonitorExt, ObjectExt};
use gtk::{gio, glib};
use relm4::{gtk, main_application, RelmApp};
use std::env::VarError;
use std::ffi::OsStr;
use std::fmt;
use std::io::IsTerminal;
use std::process::ExitCode;
use tracing_subscriber::filter::{filter_fn, EnvFilter, ParseError};
use tracing_subscriber::fmt::{format::FmtSpan, MakeWriter};
use tracing_subscriber::prelude::*;

use crate::core::backend::Backend;
use lectern_core::facade::paths::Paths;
use window::launch::{self, Claim, Failure, FailureInit};
use window::restore::Restore;
use window::Window;

/// Where the app's resources start, inside the gresource file. GTK adds the
/// `icons/` below it to the icon theme, so the app's own icons are named like
/// the system's.
const RESOURCE_BASE_PATH: &str = "/io/github/paivaricardo/Lectern/";

/// The log filter when `RUST_LOG` is unset: Lectern's own events from INFO up
/// (the interface logs under the binary's name, `lectern`), only warnings
/// from the libraries, and nothing from `article_scraper`, whose warnings and
/// errors carry full article and image URLs.
///
/// A `RUST_LOG` replaces this whole filter. A blanket `RUST_LOG=debug` or
/// `trace` turns every dependency up as well: html5ever logs the article's
/// tokens, its text, at `debug` (through the `log` bridge), `article_scraper`
/// logs page URLs and titles at `debug` and the whole page HTML at `trace`,
/// and the HTTP stack logs hosts and connections. Such a log is never shared.
/// To debug Lectern, use `RUST_LOG=lectern=debug,lectern_core=debug`.
const DEFAULT_LOG_FILTER: &str = "lectern=info,lectern_core=info,article_scraper=off,warn";

/// The log filter for a value of `RUST_LOG`: that value when it is set and not
/// blank, else [`DEFAULT_LOG_FILTER`].
fn log_filter(rust_log: Option<&str>) -> Result<EnvFilter, ParseError> {
    let directives = rust_log
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_LOG_FILTER);
    EnvFilter::try_new(directives)
}

/// Why a `RUST_LOG` value gave way to [`DEFAULT_LOG_FILTER`].
#[derive(Debug)]
enum RustLogError {
    /// The value is not valid UTF-8 (the value is left out of the message).
    NotUnicode,
    /// The value is not a valid filter.
    Parse(ParseError),
}

impl fmt::Display for RustLogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotUnicode => f.write_str("not valid UTF-8"),
            Self::Parse(error) => error.fmt(f),
        }
    }
}

/// The log filter for `RUST_LOG` as [`std::env::var`] reads it: the
/// [`log_filter`] of its value, or [`DEFAULT_LOG_FILTER`] and the reason when
/// the value is not UTF-8 or does not parse.
fn env_log_filter(rust_log: Result<String, VarError>) -> (EnvFilter, Option<RustLogError>) {
    let filter = match rust_log {
        Ok(value) => log_filter(Some(&value)).map_err(RustLogError::Parse),
        Err(VarError::NotPresent) => log_filter(None).map_err(RustLogError::Parse),
        Err(VarError::NotUnicode(_)) => Err(RustLogError::NotUnicode),
    };
    match filter {
        Ok(filter) => (filter, None),
        Err(error) => (EnvFilter::new(DEFAULT_LOG_FILTER), Some(error)),
    }
}

/// The subscriber the logs go through: `filter` picks the events and spans,
/// and the lines go to `writer`.
///
/// relm4 opens an INFO span for every component message and records the
/// message's `Debug` output in it: a password typed in a dialog, a token
/// pair, the article HTML. Its spans are dropped whatever the
/// filter says; its events still pass.
fn log_subscriber<W>(
    filter: EnvFilter,
    writer: W,
    ansi: bool,
) -> impl tracing::Subscriber + Send + Sync + 'static
where
    W: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    let no_relm4_spans =
        filter_fn(|metadata| !(metadata.is_span() && metadata.target().starts_with("relm4")));

    tracing_subscriber::registry()
        .with(no_relm4_spans)
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_span_events(FmtSpan::FULL)
                .with_writer(writer)
                .with_ansi(ansi),
        )
}

/// Whether the log lines carry ANSI colors: only when stderr is a terminal
/// (not the journal) and `NO_COLOR` is unset or empty (<https://no-color.org>).
fn ansi_colors(stderr_is_terminal: bool, no_color: Option<&OsStr>) -> bool {
    stderr_is_terminal && no_color.is_none_or(OsStr::is_empty)
}

/// Sends the `tracing` events to stderr, filtered by `RUST_LOG`. A `RUST_LOG`
/// that is not UTF-8 or does not parse falls back to the default filter, with
/// a warning.
fn init_logging() {
    let (filter, invalid) = env_log_filter(std::env::var("RUST_LOG"));

    let ansi = ansi_colors(
        std::io::stderr().is_terminal(),
        std::env::var_os("NO_COLOR").as_deref(),
    );
    log_subscriber(filter, std::io::stderr, ansi).init();

    if let Some(error) = invalid {
        tracing::warn!(%error, "RUST_LOG is invalid; using the default log filter");
    }
}

fn main() -> ExitCode {
    init_logging();
    tracing::info!(
        version = config::VERSION,
        profile = config::PROFILE,
        "starting Lectern"
    );

    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error = %format!("{error:#}"), "Lectern could not start");
            ExitCode::FAILURE
        }
    }
}

/// Sets up GTK, the translations and the resources, then runs the app. It
/// fails only when the app cannot start at all.
fn run() -> anyhow::Result<()> {
    // No explicit setlocale() here: GTK4's gtk::init() calls
    // setlocale(LC_ALL, "") internally, and since gettext-rs 0.8 that call
    // is `unsafe` (global state, not thread-safe).
    gtk::init().context("could not initialize GTK")?;

    set_up_translations();

    glib::set_application_name(&gettext("Lectern"));

    let res = gio::Resource::load(RESOURCES_FILE).context("could not load the resources")?;
    gio::resources_register(&res);

    gtk::Window::set_default_icon_name(APP_ID);

    let app = main_application();
    app.set_resource_base_path(Some(RESOURCE_BASE_PATH));
    app.set_application_id(Some(APP_ID));
    app.set_flags(gio::ApplicationFlags::HANDLES_OPEN);

    // The library is one Lectern's at a time, from before its core opens until
    // the core is closed. Another Lectern that is running, or about to run,
    // shows its own window: this one only asks it to, and the core opens once.
    let library = loop {
        match launch::claim_library(APP_ID) {
            Claim::Mine(library) => break library,
            Claim::Other if launch::ask_the_other(APP_ID, app.flags()) => return Ok(()),
            // It was closing when it was asked: the library is free in a moment.
            Claim::Other => {}
            Claim::Hung => {
                RelmApp::from_app(app).run::<Failure>(FailureInit {
                    message: crate::core::words::library_held(),
                    settings: launch::settings(APP_ID),
                });
                anyhow::bail!("another Lectern holds the library and does not answer");
            }
        }
    };

    match styles::css(&res) {
        Ok(css) => relm4::set_global_css(&css),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "running without the app's CSS");
        }
    }

    let settings = launch::settings(APP_ID);
    let restore = settings
        .as_ref()
        .map_or_else(Restore::default, Restore::load);
    let monitor = gio::NetworkMonitor::default();
    let network = launch::network_of(monitor.is_network_available());

    // The reader and the fonts that ship are where the package installs them.
    let paths =
        Paths::xdg().map(|paths| paths.with_pkgdatadir(std::path::Path::new(config::PKGDATADIR)));
    // Pango knows the fonts that ship from the start, so that the list of the
    // Font page and its row draw each name in its own face.
    if let Ok(paths) = &paths {
        reading::font_actions::register_folder(&paths.shipped_fonts);
    }
    let backend = match paths.and_then(|paths| Backend::start(paths, network)) {
        Ok(backend) => backend,
        Err(error) => {
            // The person is told in a window of its own, and the app ends with
            // it, since nothing else can be shown without the library.
            RelmApp::from_app(app).run::<Failure>(FailureInit {
                message: crate::core::words::sentence(&error),
                settings,
            });
            return Err(anyhow::Error::new(error).context("the core did not start"));
        }
    };

    // The window closes first, and saves where it was; then the core, within a
    // limit of time, with no window left to freeze.
    let core = backend.core();
    let watching = launch::watch_network(&core, &monitor);
    RelmApp::from_app(app).run::<Window>(window::Init {
        area: restore.area,
        view: restore.view,
        core,
        settings,
    });
    monitor.disconnect(watching);
    backend.close();
    // The core is closed: the next Lectern may open the library.
    library.release();

    Ok(())
}

/// Points gettext at Lectern's translations. Without them the app still
/// runs, in English.
fn set_up_translations() {
    if let Err(error) = gettextrs::bindtextdomain(GETTEXT_PACKAGE, LOCALEDIR) {
        tracing::warn!(%error, "could not bind the text domain; running untranslated");
    }
    if let Err(error) = gettextrs::textdomain(GETTEXT_PACKAGE) {
        tracing::warn!(%error, "could not switch to the text domain; running untranslated");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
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

    /// The directives of [`DEFAULT_LOG_FILTER`], as [`directives`] gives them.
    const DEFAULT_DIRECTIVES: [&str; 4] = [
        "article_scraper=off",
        "lectern=info",
        "lectern_core=info",
        "warn",
    ];

    #[test]
    fn unset_rust_log_gives_the_default_filter() {
        let filter = log_filter(None).unwrap();
        assert_eq!(directives(&filter), DEFAULT_DIRECTIVES);
        assert_eq!(filter.max_level_hint(), Some(LevelFilter::INFO));
    }

    #[test]
    fn blank_rust_log_gives_the_default_filter() {
        let filter = log_filter(Some(" ")).unwrap();
        assert_eq!(directives(&filter), DEFAULT_DIRECTIVES);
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

    #[test]
    fn unset_rust_log_in_the_environment_gives_the_default_filter() {
        let (filter, error) = env_log_filter(Err(VarError::NotPresent));
        assert_eq!(directives(&filter), DEFAULT_DIRECTIVES);
        assert!(error.is_none(), "{error:?}");
    }

    #[test]
    fn rust_log_in_the_environment_replaces_the_default_filter() {
        let (filter, error) = env_log_filter(Ok("lectern=debug".to_string()));
        assert_eq!(directives(&filter), ["lectern=debug"]);
        assert!(error.is_none(), "{error:?}");
    }

    #[test]
    fn invalid_rust_log_in_the_environment_falls_back_with_an_error() {
        let (filter, error) = env_log_filter(Ok("lectern=loud".to_string()));
        assert_eq!(directives(&filter), DEFAULT_DIRECTIVES);
        assert!(matches!(error, Some(RustLogError::Parse(_))), "{error:?}");
    }

    #[test]
    fn non_utf8_rust_log_falls_back_with_an_error() {
        use std::os::unix::ffi::OsStringExt;

        let value = std::ffi::OsString::from_vec(b"lectern=debug\xff".to_vec());
        let (filter, error) = env_log_filter(Err(VarError::NotUnicode(value)));

        assert_eq!(directives(&filter), DEFAULT_DIRECTIVES);
        let error = error.expect("a RUST_LOG that is not UTF-8 is an error");
        assert!(matches!(error, RustLogError::NotUnicode), "{error:?}");
        assert_eq!(error.to_string(), "not valid UTF-8");
    }

    #[test]
    fn colors_only_on_a_terminal() {
        assert!(ansi_colors(true, None));
        assert!(!ansi_colors(false, None));
    }

    #[test]
    fn no_color_turns_the_colors_off() {
        assert!(!ansi_colors(true, Some(OsStr::new("1"))));
        assert!(!ansi_colors(false, Some(OsStr::new("1"))));
    }

    #[test]
    fn an_empty_no_color_is_ignored() {
        assert!(ansi_colors(true, Some(OsStr::new(""))));
    }

    /// Everything the log subscriber writes, kept in memory.
    #[derive(Clone, Default)]
    struct Output(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Output {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Output {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    /// Runs `log` with the app's subscriber and `filter`, and returns what it
    /// wrote.
    fn log_with(filter: EnvFilter, log: impl FnOnce()) -> String {
        let output = Output::default();
        let writer = output.clone();
        let subscriber = log_subscriber(filter, move || writer.clone(), false);
        tracing::subscriber::with_default(subscriber, log);
        output.text()
    }

    /// Runs `log` with the app's subscriber at the most verbose filter.
    fn log_everything(log: impl FnOnce()) -> String {
        log_with(EnvFilter::new("trace"), log)
    }

    /// Runs `log` with the app's subscriber and the default filter.
    fn log_by_default(log: impl FnOnce()) -> String {
        log_with(log_filter(None).unwrap(), log)
    }

    #[test]
    fn the_default_filter_keeps_article_scraper_out() {
        // article_scraper logs the full URL of a page it fails to download at
        // ERROR, and image URLs at WARN.
        let output = log_by_default(|| {
            tracing::error!(
                target: "article_scraper::full_text_parser",
                url = "https://example.com/private?token=not-a-token",
                "Downloading HTML failed: GET"
            );
            tracing::warn!(
                target: "article_scraper::images",
                url = "https://example.com/image.png?token=not-a-token",
                "Image is too large"
            );
        });

        assert!(!output.contains("not-a-token"), "{output}");
        assert!(output.is_empty(), "{output}");
    }

    #[test]
    fn the_default_filter_keeps_lectern_info_and_library_warnings() {
        let output = log_by_default(|| {
            tracing::info!(target: "lectern::app", "a Lectern info");
            tracing::debug!(target: "lectern::app", "a Lectern debug");
            tracing::warn!(target: "reqwest::connect", "a library warning");
            tracing::info!(target: "reqwest::connect", "a library info");
        });

        assert!(output.contains("a Lectern info"), "{output}");
        assert!(!output.contains("a Lectern debug"), "{output}");
        assert!(output.contains("a library warning"), "{output}");
        assert!(!output.contains("a library info"), "{output}");
    }

    #[test]
    fn relm4_spans_never_reach_the_log() {
        // relm4 opens a span like this one for every component message, with
        // the message's Debug output as a field: a password, a token pair, the
        // article HTML.
        let output = log_everything(|| {
            let span = tracing::info_span!(
                target: "relm4::component::sync::builder",
                "update_with_view",
                input = ?"SetPassword(\"not-a-password\")",
            );
            let _entered = span.enter();
            tracing::info!(target: "lectern::app", "an event inside a relm4 span");
        });

        assert!(output.contains("an event inside a relm4 span"), "{output}");
        assert!(!output.contains("not-a-password"), "{output}");
        assert!(!output.contains("update_with_view"), "{output}");
    }

    #[test]
    fn relm4_events_still_reach_the_log() {
        let output = log_everything(|| {
            tracing::error!(target: "relm4::app", "a relm4 error");
        });

        assert!(output.contains("a relm4 error"), "{output}");
    }

    #[test]
    fn lectern_spans_reach_the_log() {
        let output = log_everything(|| {
            let span = tracing::info_span!(target: "lectern::app", "refresh", articles = 3);
            let _entered = span.enter();
            tracing::info!(target: "lectern::app", "an event inside a Lectern span");
        });

        assert!(output.contains("refresh"), "{output}");
        assert!(output.contains("articles=3"), "{output}");
    }
}
