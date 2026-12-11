// SPDX-FileCopyrightText: 2019 Bilal Elmoussaoui
// SPDX-FileCopyrightText: 2024-2026 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: X11 AND Apache-2.0 AND GPL-3.0-or-later

use gtk::prelude::GtkApplicationExt;
use relm4::{
    adw, adw::prelude::AdwDialogExt, gtk, ComponentParts, ComponentSender, SimpleComponent,
};

use gettextrs::gettext;

use crate::config::{APP_ID, VERSION};

/// Cauldron's author, with a link to Cauldron, the app Lectern is based on.
const CAULDRON_AUTHOR: &str = "Alessio Biancalana https://github.com/dottorblaster/cauldron";

// The REUSE tool reads lines like these as copyright notices of this file.
// REUSE-IgnoreStart
/// One line per author: Cauldron's (2024 to 2026), then Lectern's.
const COPYRIGHT: &str = "© 2024–2026 Alessio Biancalana\n© 2026 Ricardo Paiva";
/// Cauldron's own line, for its section on the Legal page.
const CAULDRON_COPYRIGHT: &str = "© 2024–2026 Alessio Biancalana";
/// The GTK Rust template's line, for its section on the Legal page.
const TEMPLATE_COPYRIGHT: &str = "© 2019 Bilal Elmoussaoui";
// REUSE-IgnoreEnd

/// The GTK Rust template's license (X11), the same file the app installs in
/// `share/licenses/`.
const TEMPLATE_LICENSE_FILE: &str = include_str!("../../../../LICENSES/X11.txt");

/// The template's license without the file's first line, its copyright,
/// which the section shows on its own.
fn template_license_text() -> &'static str {
    TEMPLATE_LICENSE_FILE
        .split_once('\n')
        .map_or(TEMPLATE_LICENSE_FILE, |(_, rest)| rest)
        .trim()
}

pub struct AboutDialog {}

impl SimpleComponent for AboutDialog {
    type Init = ();
    type Widgets = adw::AboutDialog;
    type Input = ();
    type Output = ();
    type Root = adw::AboutDialog;

    fn init_root() -> Self::Root {
        let dialog = adw::AboutDialog::builder()
            .application_icon(APP_ID)
            .license_type(gtk::License::Gpl30)
            .website("https://github.com/paivaricardo/lectern")
            .issue_url("https://github.com/paivaricardo/lectern/issues")
            .application_name(&gettext("Lectern"))
            .developer_name("Ricardo Paiva")
            .version(VERSION)
            .translator_credits(&gettext("translator-credits"))
            .copyright(COPYRIGHT)
            .developers(vec!["Ricardo Paiva"])
            .can_close(true)
            .build();
        // Translators: heading of a credits section, followed by the name of
        // Cauldron's author
        dialog.add_credit_section(Some(&gettext("Based on Cauldron by")), &[CAULDRON_AUTHOR]);
        // Cauldron's code keeps its own license, the Apache-2.0
        dialog.add_legal_section(
            "Cauldron",
            Some(CAULDRON_COPYRIGHT),
            gtk::License::Apache20,
            None,
        );
        // Cauldron started from the GTK Rust template, under the X11 license,
        // which asks for its notice in every copy
        dialog.add_legal_section(
            "GTK Rust Template",
            Some(TEMPLATE_COPYRIGHT),
            gtk::License::Custom,
            Some(template_license_text()),
        );
        dialog
    }

    fn init(
        _init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {};

        let widgets = root.clone();
        // Only present the dialog if we're not in a test environment
        if !cfg!(test) {
            // The first window, if any: an index panics on an empty list.
            widgets.present(relm4::main_application().windows().first());
        }

        ComponentParts { model, widgets }
    }

    fn update_view(&self, _dialog: &mut Self::Widgets, _sender: ComponentSender<Self>) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::widget_inspection::{find_all_descendants_by_type, find_label_with_text};
    use crate::testing::ComponentTester;

    #[gtk::test]
    fn test_init_component() {
        let tester = ComponentTester::<AboutDialog>::launch(());
        tester.process_events();

        // The component should initialize successfully
        // We can't test much state since AboutDialog has no fields
        assert!(true, "Component initialized successfully");
    }

    #[gtk::test]
    fn test_dialog_properties() {
        let tester = ComponentTester::<AboutDialog>::launch(());
        tester.process_events();

        // Access the root widget (which is an adw::AboutDialog)
        let root = tester.widget();

        // Verify the about dialog properties
        assert_eq!(root.application_icon(), APP_ID);
        assert_eq!(root.application_name(), gettext("Lectern"));
        assert_eq!(root.developer_name(), "Ricardo Paiva");
        assert_eq!(root.version(), VERSION);
        assert_eq!(root.website(), "https://github.com/paivaricardo/lectern");
        assert_eq!(
            root.issue_url(),
            "https://github.com/paivaricardo/lectern/issues"
        );
    }

    #[gtk::test]
    fn test_dialog_copyright() {
        let tester = ComponentTester::<AboutDialog>::launch(());
        tester.process_events();

        // One line per author: Cauldron's first, then Lectern's
        let copyright = tester.widget().copyright();
        let lines: Vec<&str> = copyright.lines().collect();
        assert_eq!(lines.len(), 2, "One copyright line per author");
        // Escaped, so that the REUSE tool does not read it as a notice
        assert!(
            lines.iter().all(|line| line.starts_with('\u{a9}')),
            "Each line starts with the copyright sign"
        );
        assert!(lines[0].ends_with(" 2024–2026 Alessio Biancalana"));
        assert!(lines[1].ends_with(" 2026 Ricardo Paiva"));
    }

    #[gtk::test]
    fn test_dialog_can_close() {
        let tester = ComponentTester::<AboutDialog>::launch(());
        tester.process_events();

        let root = tester.widget();
        assert!(root.can_close(), "Dialog should be closeable");
    }

    #[gtk::test]
    fn test_dialog_credits() {
        let tester = ComponentTester::<AboutDialog>::launch(());
        tester.process_events();

        let root = tester.widget();

        // Verify developers list
        let developers = root.developers();
        assert_eq!(developers.len(), 1);
        assert_eq!(developers[0].as_str(), "Ricardo Paiva");

        // Cauldron's author has a credit section of his own (next test)
        assert!(root.designers().is_empty());
        assert!(root.artists().is_empty());
    }

    #[gtk::test]
    fn test_dialog_credits_cauldron() {
        let tester = ComponentTester::<AboutDialog>::launch(());
        tester.process_events();

        // AdwAboutDialog has no getter for credit sections, but it renders
        // them as labels in its content widget (the Credits page)
        let content = tester.widget().child().expect("The dialog has content");
        assert!(
            find_label_with_text(&content, &gettext("Based on Cauldron by")).is_some(),
            "The credits should say Lectern is based on Cauldron"
        );
        assert!(
            find_label_with_text(&content, "Alessio Biancalana").is_some(),
            "The credits should name Cauldron's author"
        );
    }

    #[gtk::test]
    fn test_dialog_legal_cauldron() {
        let tester = ComponentTester::<AboutDialog>::launch(());
        tester.process_events();

        // Like the credits, the legal sections render as labels in the
        // dialog's content (the Legal page). The copyright sign is escaped,
        // so that the REUSE tool does not read it as a notice.
        let content = tester.widget().child().expect("The dialog has content");
        assert!(
            find_label_with_text(&content, "Cauldron").is_some(),
            "The legal page should have a section for Cauldron"
        );
        // The section's body holds its copyright, then its license, whose
        // name libadwaita translates (only "Apache" stays the same)
        let labels: Vec<gtk::Label> = find_all_descendants_by_type(&content);
        let body = labels
            .iter()
            .map(|label| label.text())
            .find(|text| text.contains("Apache"))
            .expect("Cauldron's section should name its license, the Apache-2.0");
        assert!(
            body.contains("\u{a9} 2024\u{2013}2026 Alessio Biancalana"),
            "Cauldron's section should carry its author's copyright"
        );
        assert!(
            !body.contains("Ricardo Paiva"),
            "Cauldron's section should hold Cauldron's copyright alone"
        );
    }

    #[gtk::test]
    fn test_dialog_legal_template() {
        let tester = ComponentTester::<AboutDialog>::launch(());
        tester.process_events();

        // Cauldron started from the GTK Rust template, whose code is still
        // in the binary, so its X11 notice belongs on the Legal page too
        let content = tester.widget().child().expect("The dialog has content");
        assert!(
            find_label_with_text(&content, "GTK Rust Template").is_some(),
            "The legal page should have a section for the GTK Rust template"
        );
        let labels: Vec<gtk::Label> = find_all_descendants_by_type(&content);
        let body = labels
            .iter()
            .map(|label| label.text())
            .find(|text| text.contains("Permission is hereby granted"))
            .expect("The template's section should hold the text of its license");
        assert!(
            body.contains("\u{a9} 2019 Bilal Elmoussaoui"),
            "The template's section should carry its author's copyright"
        );
        assert!(
            !body.contains("2019,"),
            "The license file's own copyright line should not repeat the section's"
        );
    }

    #[test]
    fn test_template_license_text() {
        let text = template_license_text();
        assert!(text.starts_with("Permission is hereby granted"));
        assert!(text.ends_with("from the Bilal Elmoussaoui."));
    }

    #[gtk::test]
    fn test_dialog_license() {
        let tester = ComponentTester::<AboutDialog>::launch(());
        tester.process_events();

        let root = tester.widget();
        assert_eq!(root.license_type(), gtk::License::Gpl30);
    }

    #[gtk::test]
    fn test_dialog_translator_credits() {
        let tester = ComponentTester::<AboutDialog>::launch(());
        tester.process_events();

        let root = tester.widget();
        assert_eq!(root.translator_credits(), gettext("translator-credits"));
    }
}
