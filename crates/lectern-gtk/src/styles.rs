// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The app's CSS: the sheet of the app and one for each screen, all read from
//! the resources and loaded together, by the app and by the tests.
//!
//! A screen edits only its own sheet, `data/resources/css/<screen>.css`,
//! which already exists, is empty and is already listed in the resources, so
//! that twelve authors never meet in a file.

use anyhow::Context;
use relm4::gtk::gio;

/// Where the sheets start, inside the resources.
const BASE: &str = "/io/github/paivaricardo/Lectern/";

/// The sheets, the app's first: a screen's sheet may refine it.
pub const SHEETS: &[&str] = &[
    "style.css",
    "css/window.css",
    "css/sections.css",
    "css/status.css",
    "css/list.css",
    "css/search.css",
    "css/save.css",
    "css/actions.css",
    "css/tags.css",
    "css/folders.css",
    "css/preferences.css",
    "css/reader.css",
    "css/bridge.css",
];

/// Every sheet, one after the other.
pub fn css(resources: &gio::Resource) -> anyhow::Result<String> {
    let mut css = String::new();
    for sheet in SHEETS {
        let data = resources
            .lookup_data(&format!("{BASE}{sheet}"), gio::ResourceLookupFlags::NONE)
            .with_context(|| format!("{sheet} is not in the resources"))?;
        css.push_str(
            std::str::from_utf8(&data).with_context(|| format!("{sheet} is not valid UTF-8"))?,
        );
        css.push('\n');
    }
    Ok(css)
}
