// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The way out of the page: an address that the person clicked, in the browser
//! of the system, and never in the view (`plans/TAR-083.md`, "The final table",
//! layer L7).
//!
//! The page never reaches the browser by itself. The click guard in every frame
//! of the article tells the app which address was clicked by a person, the view
//! asks [`allowed`] and calls an [`Opener`] once. The navigation policy of the
//! view does not do it: it sees the navigation, it does not hold the connection
//! that a click on a link with a `target` starts.

use relm4::gtk;

use gtk::glib;
use gtk::prelude::*;

/// The schemes of an address that leaves the app. Everything else (`file:`,
/// `javascript:`, `data:`, `lectern:`, another app's own scheme) stays where it is.
const SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// Whether `address` may be handed to the system: an address that parses, with
/// one of [`SCHEMES`], and a host when it is a web address.
pub fn allowed(address: &str) -> bool {
    let Ok(parsed) = url::Url::parse(address) else {
        return false;
    };
    if !SCHEMES.contains(&parsed.scheme()) {
        return false;
    }
    parsed.scheme() == "mailto" || parsed.host_str().is_some_and(|host| !host.is_empty())
}

/// Whoever opens an address for the person: the system in the app, a list in
/// a test.
pub trait Opener {
    /// Opens `address`, which [`allowed`] has said is one of the three kinds.
    fn open(&self, address: &str);
}

/// The browser of the system, through `GtkUriLauncher` and the portal.
pub struct System {
    /// The widget whose window the launcher is made a child of.
    parent: glib::WeakRef<gtk::Widget>,
}

impl System {
    /// An opener that asks the window that holds `parent`.
    pub fn new(parent: &impl IsA<gtk::Widget>) -> Self {
        Self {
            parent: parent.upcast_ref::<gtk::Widget>().downgrade(),
        }
    }
}

impl Opener for System {
    fn open(&self, address: &str) {
        let window = self
            .parent
            .upgrade()
            .and_then(|widget| widget.root())
            .and_then(|root| root.downcast::<gtk::Window>().ok());
        let launcher = gtk::UriLauncher::new(address);
        launcher.launch(window.as_ref(), gtk::gio::Cancellable::NONE, |result| {
            if let Err(error) = result {
                // Not the address: it is the person's, and not for a log.
                tracing::warn!(%error, "the browser could not be opened");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_web_and_mail_leave_the_app() {
        for address in [
            "http://example.org/a?b=c#d",
            "https://example.org/",
            "mailto:somebody@example.org",
            "HTTPS://EXAMPLE.ORG/",
        ] {
            assert!(allowed(address), "{address}");
        }
        for address in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<p>x</p>",
            "lectern://reader/shell.html",
            "ftp://example.org/",
            "blob:https://example.org/uuid",
            "about:blank",
            "https://",
            "not an address",
            "",
            "//example.org/",
            "/relative",
        ] {
            assert!(!allowed(address), "{address}");
        }
    }
}
