// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The app's resources for the tests: its icons, its CSS and its base path,
//! registered as the app does, so that a screen on the headless display looks
//! as it does on the person's.
//!
//! `make test` runs no Meson build, so there is no gresource file to load: the
//! resources are compiled here from `data/resources/`.

use std::path::{Path, PathBuf};
use std::process::Command;

use relm4::gtk::prelude::ApplicationExt;
use relm4::gtk::{self, gio, glib};

/// `data/resources/`, in the repository.
pub fn resources_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/resources")
}

/// The app's resources, compiled from `data/resources/`.
pub fn compile_resources() -> gio::Resource {
    // A folder of its own in /tmp, which the sandboxes of the SDK share.
    let folder = glib::mkdtemp(std::env::temp_dir().join("lectern-icons.XXXXXX"))
        .expect("a temporary folder");
    let target = folder.join("resources.gresource");

    let status = Command::new("glib-compile-resources")
        .current_dir(resources_folder())
        .arg(format!("--target={}", target.display()))
        .arg("resources.gresource.xml")
        .status();
    let resource = gio::Resource::load(&target);
    std::fs::remove_dir_all(&folder).expect("remove the temporary folder");

    assert!(status.expect("run glib-compile-resources").success());
    resource.expect("load the compiled resources")
}

/// Registers the resources, tells the application where they start and loads
/// the CSS of the app. Once for each process: the second call does nothing.
pub fn register(app: &gtk::Application) {
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if DONE.replace(true) {
        return;
    }
    let resources = compile_resources();
    gio::resources_register(&resources);
    app.set_resource_base_path(Some(crate::RESOURCE_BASE_PATH));
    let css = crate::styles::css(&resources).expect("the CSS of the app");
    relm4::set_global_css(&css);
}
