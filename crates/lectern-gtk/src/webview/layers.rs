// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The layers of the secure page that are made of WebKit's own objects: the
//! session, the settings, the content manager with its scripts and its message
//! handler, and the content filter. `plans/TAR-083.md`, "The final table", is
//! the list; the owner approved it layer by layer (DEC-072) and nothing here is
//! left out or loosened. [`crate::webview::view`] puts them together and holds
//! the ones that need a signal (the policy, the downloads, the menu, the time
//! limit); `plans/TAR-100.md` has the table of each layer, where it lives and
//! the test that fails when it is taken out.
//!
//! A layer that cannot be built is a [`Failure`], and the view never loads the
//! shell without all of them: the reader says so and the article is not opened.

use std::fmt;
use std::path::Path;

use relm4::gtk::glib;
use webkit6::{
    NetworkProxyMode, NetworkProxySettings, NetworkSession, UserContentFilter,
    UserContentFilterStore, UserContentInjectedFrames, UserContentManager, UserScript,
    UserScriptInjectionTime,
};

/// The page of the shell: the one address that the view loads by itself, and
/// that the policy lets in whenever it comes.
pub const SHELL_URL: &str = "lectern://reader/index.html";

/// The name of the message handler: `webkit.messageHandlers.lectern` in the
/// world below, nowhere else.
/// What the click guard puts before an address that it tells the app.
pub const GUARD_PREFIX: &str = "lectern-guard:";

pub const HANDLER: &str = "lectern";

/// The isolated world of the app (layer L3b). The shell's logic, its state, the
/// handler and the guard live here, so that a script of the article, which runs
/// in the page's own world if it runs at all, cannot see them or forge a
/// message: its `window.webkit` is not ours.
pub const WORLD: &str = "lectern-app";

/// The proxy of the session (layer L5): a scheme that nothing speaks, so that
/// whatever escapes the filter is sent to a place that does not answer. It does
/// dial `127.0.0.1:1` and is refused; nothing reaches a listener and nothing
/// goes direct (`plans/TAR-083.md`, "DNS: what stops a lookup").
pub const DEAD_PROXY: &str = "x-lectern-none://127.0.0.1:1";

/// The name of the filter in its store.
pub const FILTER_ID: &str = "lectern-block-net";

/// The rules of the filter (layer L4): the network is not reachable from the
/// page, over any of the schemes that reach out. Nothing of the reader is on
/// these, since it travels by `lectern:`.
pub const FILTER_RULES: &str = r#"[{"trigger":{"url-filter":"^https?://"},"action":{"type":"block"}},{"trigger":{"url-filter":"^wss?://"},"action":{"type":"block"}},{"trigger":{"url-filter":"^ftp://"},"action":{"type":"block"}}]"#;

/// The click guard (layer L7).
pub const GUARD: &str = include_str!("guard.js");

/// The entry of the shell, a user script of the isolated world at the end of
/// the shell's own document: JavaScript markup is off (layer L3), so the shell's
/// `<script>` tags do not run and its code arrives by `import()`
/// (`plans/TAR-083.md`, part 3, "What this changes", point 4). The module is
/// TAR-096's: its address is the one thing here that is theirs.
pub const ENTRY: &str = "if (window === window.top && location.href === 'lectern://reader/index.html') { import('lectern://reader/js/main.js'); }";

/// Why a layer could not be built. It holds a number or a name, never a path,
/// an address or the words of a library: the reader says only that it did not
/// start, and the log has the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The folder of the filter could not be made, or is not text.
    FilterFolder,
    /// The filter did not compile or could not be stored; the code is
    /// WebKit's, an integer.
    Filter(i32),
    /// The message handler could not be registered in the isolated world.
    Handler,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FilterFolder => f.write_str("the folder of the content filter cannot be used"),
            Self::Filter(code) => write!(f, "the content filter could not be built (code {code})"),
            Self::Handler => f.write_str("the message handler could not be registered"),
        }
    }
}

impl std::error::Error for Failure {}

/// The session (layers L5 and the ephemeral session): it writes nothing to
/// `$HOME` or `XDG_*`, goes through the dead proxy, and cancels every download.
pub fn session() -> NetworkSession {
    let session = NetworkSession::new_ephemeral();
    let proxy = NetworkProxySettings::new(Some(DEAD_PROXY), &[]);
    session.set_proxy_settings(NetworkProxyMode::Custom, Some(&proxy));
    // A download is never wanted: a click on "Download Link" and a response
    // that is not a page both arrive here (`plans/TAR-083.md`, L6).
    session.connect_download_started(|_, download| download.cancel());
    session
}

/// Whether the developer tools are on for `profile`: the profile of
/// development builds is `Devel`, and nothing else (the release has none).
pub fn developer_tools(profile: &str) -> bool {
    profile == "Devel"
}

/// The settings of the view (layers L3 and the options of the table), one by
/// one; the tests of [`crate::webview::view`] read each of them back.
pub fn apply_settings(settings: &webkit6::Settings, profile: &str) {
    // L3: no markup JavaScript from day one. The scripts of an article are
    // dead even if both of its headers are lost; the shell's code and
    // foliate-js enter by user scripts and `import()`.
    settings.set_enable_javascript_markup(false);
    // JavaScript itself stays on: the app's scripts, `import()` and
    // `evaluate_javascript` need it.
    settings.set_enable_javascript(true);
    // A script that asks for a window gets none.
    settings.set_javascript_can_open_windows_automatically(false);
    // The tools of the developer: only in the Devel build.
    settings.set_enable_developer_extras(developer_tools(profile));
}

/// The family of a font as the system names it ("Adwaita Mono 11" is
/// "Adwaita Mono"): the size never leaves the description. `None` when the
/// description has no family.
pub fn family_of(description: &str) -> Option<String> {
    relm4::gtk::pango::FontDescription::from_string(description)
        .family()
        .map(|family| family.to_string())
        .filter(|family| !family.trim().is_empty())
}

/// Gives the generic families of the page their fonts: WebKit does not follow
/// the fonts of the system by itself, so the sheet of the settings says only
/// `monospace` and `sans-serif`, and here they get the monospace font of the
/// system and its document font. A description with no family leaves what the
/// view has (WebKit's own, or the last that was set). Nothing reloads: the
/// page takes the change as it is.
pub fn apply_fonts(settings: &webkit6::Settings, monospace: &str, document: &str) {
    if let Some(family) = family_of(monospace) {
        settings.set_monospace_font_family(&family);
    }
    if let Some(family) = family_of(document) {
        settings.set_sans_serif_font_family(&family);
    }
}

/// The fonts of the system, kept up to date in the settings of a view for as
/// long as it lives (the portal can change them while the app runs).
pub struct FontWatch {
    manager: relm4::adw::StyleManager,
    ids: Vec<glib::SignalHandlerId>,
}

impl FontWatch {
    /// Applies the fonts that `manager` has, and again at each change.
    pub fn new(settings: &webkit6::Settings, manager: &relm4::adw::StyleManager) -> Self {
        use relm4::adw::prelude::*;
        let read = |manager: &relm4::adw::StyleManager, settings: &webkit6::Settings| {
            apply_fonts(
                settings,
                manager.monospace_font_name().as_str(),
                manager.document_font_name().as_str(),
            );
        };
        read(manager, settings);
        let ids = ["monospace-font-name", "document-font-name"]
            .into_iter()
            .map(|property| {
                let settings = settings.downgrade();
                manager.connect_notify_local(Some(property), move |manager, _| {
                    if let Some(settings) = settings.upgrade() {
                        read(manager, &settings);
                    }
                })
            })
            .collect();
        Self {
            manager: manager.clone(),
            ids,
        }
    }
}

impl Drop for FontWatch {
    fn drop(&mut self) {
        use relm4::adw::prelude::*;
        for id in self.ids.drain(..) {
            self.manager.disconnect(id);
        }
    }
}

/// The content manager: the message handler and the scripts, all of the
/// isolated world. Fails when the handler cannot be registered, and then no
/// page is loaded.
pub fn content_manager() -> Result<UserContentManager, Failure> {
    content_manager_with(GUARD)
}

/// [`content_manager`], with the source of the guard that the caller gives:
/// the tests change one line of it, to look at what comes after.
pub fn content_manager_with(guard: &str) -> Result<UserContentManager, Failure> {
    let manager = UserContentManager::new();
    if !manager.register_script_message_handler(HANDLER, Some(WORLD)) {
        return Err(Failure::Handler);
    }
    // At document start in every frame, so that a click before `load` is held.
    manager.add_script(&UserScript::for_world(
        guard,
        UserContentInjectedFrames::AllFrames,
        UserScriptInjectionTime::Start,
        WORLD,
        &[],
        &[],
    ));
    manager.add_script(&UserScript::for_world(
        ENTRY,
        UserContentInjectedFrames::TopFrame,
        UserScriptInjectionTime::End,
        WORLD,
        &[],
        &[],
    ));
    Ok(manager)
}

/// The content filter (layer L4), compiled into `folder`, which this instance
/// alone uses: two instances that share a folder lose compiles (6 of 2400 in
/// the measurement, none with a folder each). It is ready before the first
/// load, or it is a [`Failure`].
pub async fn filter(folder: &Path) -> Result<UserContentFilter, Failure> {
    std::fs::create_dir_all(folder).map_err(|_| Failure::FilterFolder)?;
    let folder = folder.to_str().ok_or(Failure::FilterFolder)?;
    let store = UserContentFilterStore::new(folder);
    store
        .save_future(
            FILTER_ID,
            &glib::Bytes::from_static(FILTER_RULES.as_bytes()),
        )
        .await
        .map_err(|error| Failure::Filter(error.code()))
}
