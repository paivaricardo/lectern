// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the window remembers between runs: the area, the section and the size
//! (`shell.md`, "What the window restores"). Settings that the person sets in
//! Preferences live in the core's SQLite; only the state of the window is
//! `GSettings` (AGENTS.md), and this is all of it.
//!
//! A section that no longer exists (a folder that was deleted since) is the
//! sidebar's to notice: it asks for the section, finds none and goes to Inbox.
//! A key that cannot be read goes to the default, never to an error.

use relm4::gtk::{self, glib};
use relm4::gtk::{gio, prelude::*};

use crate::contract::{Area, FolderId, TagId, View, INBOX};

/// The size the window opens at when nothing was saved: the wide arrangement.
pub const DEFAULT_SIZE: (i32, i32) = (1400, 900);

/// Where the person was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Restore {
    pub area: Area,
    pub view: View,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

impl Default for Restore {
    fn default() -> Self {
        Self {
            area: Area::ToRead,
            view: INBOX,
            width: DEFAULT_SIZE.0,
            height: DEFAULT_SIZE.1,
            maximized: false,
        }
    }
}

impl Restore {
    /// What `settings` holds, with the default for what it does not.
    pub fn load(settings: &gio::Settings) -> Self {
        let defaults = Self::default();
        let size = |key: &str, default: i32| match settings.int(key) {
            size if size > 0 => size,
            _ => default,
        };
        Self {
            area: area_from_key(&settings.string("area")).unwrap_or(defaults.area),
            view: view_from_key(&settings.string("section")).unwrap_or(defaults.view),
            width: size("window-width", defaults.width),
            height: size("window-height", defaults.height),
            maximized: settings.boolean("is-maximized"),
        }
    }

    /// Writes what the window is.
    ///
    /// # Errors
    ///
    /// A key could not be written (the schema is not the one of this app).
    pub fn save(&self, settings: &gio::Settings) -> Result<(), glib::BoolError> {
        settings.set_string("area", area_key(self.area))?;
        settings.set_string("section", &view_key(self.view))?;
        settings.set_int("window-width", self.width)?;
        settings.set_int("window-height", self.height)?;
        settings.set_boolean("is-maximized", self.maximized)
    }

    /// The size and the maximized state, for the window that opens.
    pub fn apply_size(&self, window: &impl IsA<gtk::Window>) {
        window.set_default_size(self.width, self.height);
        if self.maximized {
            window.maximize();
        }
    }
}

/// The name of an area in the settings.
pub fn area_key(area: Area) -> &'static str {
    match area {
        Area::Discover => "discover",
        Area::ToRead => "to-read",
        Area::Documents => "documents",
        Area::Books => "books",
    }
}

/// The area that a name in the settings stands for.
pub fn area_from_key(key: &str) -> Option<Area> {
    Area::ALL.into_iter().find(|area| area_key(*area) == key)
}

/// The name of a section in the settings: `inbox`, `favorites`, `archive`,
/// `folder:12`, `tag:3`.
pub fn view_key(view: View) -> String {
    match view {
        View::Inbox => "inbox".to_owned(),
        View::Liked => "favorites".to_owned(),
        View::Archive => "archive".to_owned(),
        View::Folder(folder) => format!("folder:{}", folder.0),
        View::Tag(tag) => format!("tag:{}", tag.0),
    }
}

/// The section that a name in the settings stands for.
pub fn view_from_key(key: &str) -> Option<View> {
    match key {
        "inbox" => Some(INBOX),
        "favorites" => Some(View::Liked),
        "archive" => Some(View::Archive),
        _ => {
            let (kind, id) = key.split_once(':')?;
            let id: i64 = id.parse().ok()?;
            match kind {
                "folder" => Some(View::Folder(FolderId(id))),
                "tag" => Some(View::Tag(TagId(id))),
                _ => None,
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::process::Command;

    use super::*;

    /// The settings of the app on a keyfile in memory, from the schema of
    /// `data/`, compiled for the test: nothing of the person's is read or
    /// written.
    pub fn settings_in_memory() -> gio::Settings {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/io.github.paivaricardo.Lectern.gschema.xml.in");
        let schema = std::fs::read_to_string(source)
            .expect("the schema")
            .replace("@app-id@", crate::config::APP_ID)
            .replace("@gettext-package@", crate::config::GETTEXT_PACKAGE);
        let folder = glib::mkdtemp(std::env::temp_dir().join("lectern-schema.XXXXXX"))
            .expect("a temporary folder");
        std::fs::write(
            folder.join(format!("{}.gschema.xml", crate::config::APP_ID)),
            schema,
        )
        .expect("write the schema");
        let status = Command::new("glib-compile-schemas")
            .arg(&folder)
            .status()
            .expect("run glib-compile-schemas");
        assert!(status.success());
        let source = gio::SettingsSchemaSource::from_directory(&folder, None, false)
            .expect("the compiled schemas");
        let schema = source
            .lookup(crate::config::APP_ID, false)
            .expect("the schema of the app");
        let settings = gio::Settings::new_full(
            &schema,
            Some(&gio::functions::memory_settings_backend_new()),
            None,
        );
        std::fs::remove_dir_all(&folder).expect("remove the temporary folder");
        settings
    }

    #[test]
    fn every_section_and_area_has_a_name_that_comes_back() {
        for view in [
            INBOX,
            View::Liked,
            View::Archive,
            View::Folder(FolderId(12)),
            View::Tag(TagId(3)),
        ] {
            assert_eq!(view_from_key(&view_key(view)), Some(view), "{view:?}");
        }
        for area in Area::ALL {
            assert_eq!(area_from_key(area_key(area)), Some(area), "{area:?}");
        }
    }

    #[test]
    fn a_name_that_means_nothing_is_none_and_the_default_takes_its_place() {
        for key in ["", "folder", "folder:x", "shelf:1", "folder:1:2", "Inbox"] {
            assert_eq!(view_from_key(key), None, "{key:?}");
        }
        assert_eq!(area_from_key("elsewhere"), None);

        let settings = settings_in_memory();
        settings.set_string("area", "elsewhere").expect("set");
        settings.set_string("section", "folder:x").expect("set");
        assert_eq!(Restore::load(&settings).area, Area::ToRead);
        assert_eq!(Restore::load(&settings).view, INBOX);
    }

    #[test]
    fn a_new_installation_opens_wide_in_the_inbox_of_to_read() {
        let settings = settings_in_memory();

        assert_eq!(Restore::load(&settings), Restore::default());
        assert_eq!(
            (Restore::default().width, Restore::default().height),
            (1400, 900)
        );
    }

    #[test]
    fn what_is_saved_is_what_is_loaded() {
        let settings = settings_in_memory();
        let restore = Restore {
            area: Area::Documents,
            view: View::Folder(FolderId(7)),
            width: 1024,
            height: 700,
            maximized: true,
        };

        restore.save(&settings).expect("saved");

        assert_eq!(Restore::load(&settings), restore);
    }

    #[test]
    fn a_size_that_is_not_positive_goes_to_the_default() {
        let settings = settings_in_memory();
        settings.set_int("window-width", 0).expect("set");
        settings.set_int("window-height", -5).expect("set");

        let restored = Restore::load(&settings);

        assert_eq!((restored.width, restored.height), DEFAULT_SIZE);
    }
}
