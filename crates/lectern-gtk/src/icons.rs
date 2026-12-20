// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The names of the icons, looked up in the icon theme of the app.
//!
//! GTK does not fail on a name that it cannot find: it draws a broken image
//! in the place of the icon. So these tests look up the icons that the app
//! brings in its resources, and the ones that it takes from the system.

use crate::testing::resources::{compile_resources, resources_folder};
use crate::RESOURCE_BASE_PATH;
use gtk::gio;
use gtk::prelude::*;
use relm4::{adw, gtk};
use std::collections::BTreeSet;
use std::path::Path;

/// The folder of the app's icons, in `data/resources/` and in the resources.
const APP_ICONS: &str = "icons/scalable/actions";

/// The icons that the screens of Stage 3 take from Adwaita and libadwaita,
/// the ones that a widget draws by itself included. They follow the tables of
/// `design/spec/icons.md`.
const SYSTEM_ICONS: &[&str] = &[
    // Shell
    "sidebar-show-symbolic",
    "go-previous-symbolic",
    "edit-find-symbolic",
    "open-menu-symbolic",
    "sidebar-show-right-symbolic",
    "font-x-generic-symbolic",
    "view-more-symbolic",
    "view-refresh-symbolic",
    "user-bookmarks-symbolic",
    "text-x-generic-symbolic",
    "object-select-symbolic",
    "system-search-symbolic",
    "edit-clear-symbolic",
    "pan-down-symbolic",
    "go-next-symbolic",
    "window-close-symbolic",
    "window-minimize-symbolic",
    "window-maximize-symbolic",
    // To Read
    "list-add-symbolic",
    "starred-symbolic",
    "dialog-warning-symbolic",
    "folder-symbolic",
    "folder-download-symbolic",
    // Open in Browser, in the table Discover
    "adw-external-link-symbolic",
    // Preferences, up to the Instapaper account
    "avatar-default-symbolic",
    "preferences-system-symbolic",
    "view-reveal-symbolic",
    "view-conceal-symbolic",
    "adw-avatar-default-symbolic",
    "adw-entry-edit-symbolic",
];

/// The twins (design/spec/icons.md, rule 4): the Icon Library's copies of two
/// of Adwaita's legacy icons, saved under the same names. GTK asks the system's
/// theme first, so the file of the app shows only if Adwaita drops its own, and
/// until then the theme finds Adwaita's: the test asks only that the name has an
/// icon, from whichever of the two.
const TWINS: &[&str] = &["web-browser-symbolic", "accessories-dictionary-symbolic"];

/// The icon theme of the running app. As in `run`, the app has the resources
/// and its base path, and GTK does the rest when the app starts.
fn icon_theme(resource: &gio::Resource) -> gtk::IconTheme {
    gio::resources_register(resource);
    adw::init().expect("start libadwaita");
    gtk::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .resource_base_path(RESOURCE_BASE_PATH)
        .build()
        .register(gio::Cancellable::NONE)
        .expect("start the app");

    let display = gtk::gdk::Display::default().expect("a display");
    gtk::IconTheme::for_display(&display)
}

/// Where the theme finds an icon, or `None` when it has no such name.
fn source(theme: &gtk::IconTheme, name: &str) -> Option<String> {
    if !theme.has_icon(name) {
        return None;
    }
    let icon = theme.lookup_icon(
        name,
        &[],
        16,
        1,
        gtk::TextDirection::Ltr,
        gtk::IconLookupFlags::empty(),
    );
    icon.file().map(|file| file.uri().to_string())
}

#[gtk::test]
fn every_icon_of_the_resources_is_the_one_the_theme_finds() {
    let resource = compile_resources();
    let folder = format!("{RESOURCE_BASE_PATH}{APP_ICONS}/");
    let files: BTreeSet<String> = resource
        .enumerate_children(&folder, gio::ResourceLookupFlags::NONE)
        .expect("the folder of the icons")
        .iter()
        .map(ToString::to_string)
        .collect();

    // A file that the list of the resources forgets never reaches the app
    let in_the_repository: BTreeSet<String> = resources_folder()
        .join(APP_ICONS)
        .read_dir()
        .expect("the folder of the icons")
        .map(|entry| entry.expect("an icon").file_name().into_string().unwrap())
        .collect();
    assert_eq!(files, in_the_repository);

    let theme = icon_theme(&resource);
    for file in files {
        let name = file.strip_suffix(".svg").expect("an SVG file");
        if TWINS.contains(&name) {
            // Adwaita's own icon, or the twin if Adwaita has dropped it
            let found = source(&theme, name).unwrap_or_default();
            assert!(!found.is_empty(), "{name} has no icon at all");
            continue;
        }
        // GTK asks the system's theme first, which may have the same name
        assert_eq!(
            source(&theme, name),
            Some(format!("resource://{folder}{file}")),
            "{name}"
        );
    }
}

#[gtk::test]
fn the_system_has_every_icon_that_the_app_takes_from_it() {
    let theme = icon_theme(&compile_resources());
    let own = format!("resource://{RESOURCE_BASE_PATH}");

    let missing: Vec<&str> = SYSTEM_ICONS
        .iter()
        .copied()
        .filter(|name| source(&theme, name).is_none_or(|uri| uri.starts_with(&own)))
        .collect();

    assert!(missing.is_empty(), "not in the system: {missing:?}");
}

/// Every name between quotes that ends in `-symbolic`, in the source of the
/// screens: whatever icon a screen names must be one that the app has.
fn symbolic_names_in_the_source() -> BTreeSet<String> {
    fn walk(folder: &std::path::Path, found: &mut BTreeSet<String>) {
        for entry in folder.read_dir().expect("a folder of the source") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                walk(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let text = std::fs::read_to_string(&path).expect("a source file");
                for part in text.split('"') {
                    let is_name = part.ends_with("-symbolic")
                        && part.len() > "-symbolic".len()
                        && part
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                    if is_name {
                        found.insert(part.to_owned());
                    }
                }
            }
        }
    }
    let mut found = BTreeSet::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    found
}

#[gtk::test]
fn every_icon_that_a_screen_names_exists_and_the_catalog_names_only_those() {
    let theme = icon_theme(&compile_resources());

    let mut named = symbolic_names_in_the_source();
    for def in crate::actions::catalog::ALL {
        named.extend(def.icon.map(str::to_owned));
        named.extend(def.alternate.map(|alternate| alternate.icon.to_owned()));
    }
    assert!(named.len() > 20, "the scan found {} names", named.len());

    // An icon that does not exist is drawn as a broken image, with no error.
    let missing: Vec<&String> = named.iter().filter(|name| !theme.has_icon(name)).collect();
    assert!(missing.is_empty(), "no such icon: {missing:?}");
}
