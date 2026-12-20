// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Opening a web address in the person's browser: a link of the article
//! (`reader::Output::Link`) and Open in Browser (`actions/`) come here. The
//! address is the text's own, and Instapaper keeps whatever was saved, so only
//! `http` and `https` go to the browser: a `file:` or a `javascript:` address
//! is not opened. When the browser does not open, a toast says so.

use gettextrs::gettext;
use relm4::gtk::glib::prelude::*;
use relm4::gtk::{self, gio, glib};
use url::Url;

use crate::contract::{Notice, Toasts};

/// Opens `address` in the browser, over `window`. A refusal, or an address
/// that is no web address, is told as a toast, in the same words: the person
/// pressed a link, and something has to say that nothing came of it. A browser
/// that the person closed or cancelled says nothing.
pub fn open(window: &impl IsA<gtk::Window>, address: &str, toasts: &Toasts) {
    let address = match web_address(address) {
        Ok(address) => address,
        Err(scheme) => {
            // Only the kind of address is told to the log: the rest may hold a
            // name or a token.
            tracing::warn!(
                scheme,
                "an address that is not a web address was not opened"
            );
            toasts.show(Notice::plain(not_opened()));
            return;
        }
    };
    let toasts = toasts.clone();
    // The address that was checked is the one that goes: written out in full,
    // with its spaces and quotes encoded.
    launch(window.upcast_ref(), address.as_str(), move |result| {
        if let Err(error) = result {
            if let Some(domain) = launch_failure(&error) {
                tracing::warn!(domain, "the browser did not open");
                toasts.show(Notice::plain(not_opened()));
            }
        }
    });
}

/// What the toast says.
fn not_opened() -> String {
    gettext("Lectern could not open the browser.")
}

/// The web address (`http` or `https`) that `uri` is, for the browser. The
/// error is the scheme, or "none" when `uri` does not parse, the only part of
/// it a log line holds.
fn web_address(uri: &str) -> Result<Url, String> {
    match Url::parse(uri) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => Ok(url),
        // Name only well-known schemes: what precedes the colon of an address
        // saved without a scheme could be anything, a user name included.
        Ok(url) => Err(match url.scheme() {
            known @ ("file" | "javascript" | "data" | "ftp" | "mailto") => known.to_string(),
            _ => "other".to_string(),
        }),
        Err(_) => Err("none".to_string()),
    }
}

/// What to report of a failed launch of the browser: its error domain, or
/// `None` when the person dismissed or cancelled it. The message is left out,
/// since it may hold the address.
fn launch_failure(error: &glib::Error) -> Option<String> {
    let by_the_user = error.matches(gtk::DialogError::Dismissed)
        || error.matches(gtk::DialogError::Cancelled)
        || error.matches(gio::IOErrorEnum::Cancelled);
    (!by_the_user).then(|| error.domain().as_str().to_string())
}

/// Starts the browser; `done` hears how it went.
#[cfg(not(test))]
fn launch(
    window: &gtk::Window,
    address: &str,
    done: impl FnOnce(Result<(), glib::Error>) + 'static,
) {
    gtk::UriLauncher::new(address).launch(Some(window), gio::Cancellable::NONE, done);
}

/// The tests do not start a browser: the launch is written down, and the
/// answer is the one the test chose.
#[cfg(test)]
fn launch(
    _window: &gtk::Window,
    address: &str,
    done: impl FnOnce(Result<(), glib::Error>) + 'static,
) {
    seam::LAUNCHED.with(|launched| launched.borrow_mut().push(address.to_owned()));
    done(seam::ANSWER.with(|answer| answer.borrow().clone()));
}

#[cfg(test)]
pub(super) mod seam {
    use std::cell::RefCell;

    use relm4::gtk::glib;

    thread_local! {
        /// The addresses that would have gone to the browser.
        pub static LAUNCHED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        /// How the browser answers.
        pub static ANSWER: RefCell<Result<(), glib::Error>> = const { RefCell::new(Ok(())) };
    }

    pub fn launched() -> Vec<String> {
        LAUNCHED.with(|launched| launched.borrow().clone())
    }

    pub fn answer_with(answer: Result<(), glib::Error>) {
        ANSWER.with(|current| *current.borrow_mut() = answer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testing::fixture::Notices;

    /// Opens `address` as the window would, and lets the main loop run until
    /// it has nothing to do: what was launched, and what the toasts said.
    fn open_with(address: &str) -> (Vec<String>, Vec<String>) {
        let (toasts, notices) = Notices::collect();
        let window = gtk::Window::new();
        open(&window, address, &toasts);
        while glib::MainContext::default().iteration(false) {}
        let said = notices
            .all()
            .into_iter()
            .map(|notice| notice.text)
            .collect();
        (seam::launched(), said)
    }

    #[test]
    fn only_http_and_https_are_web_addresses() {
        assert!(web_address("https://example.com/article").is_ok());
        assert!(web_address("HTTP://example.com/article").is_ok());
        for (address, scheme) in [
            ("file:///home/user/.ssh/id_ed25519", "file"),
            ("javascript:alert(1)", "javascript"),
            ("java\nscript:alert(1)", "javascript"),
            (" JavaScript:alert(1)", "javascript"),
            ("data:text/html,<p>x</p>", "data"),
            ("ftp://example.com/file", "ftp"),
            ("mailto:someone@example.com", "mailto"),
            ("alice:secret@example.com", "other"),
            ("not a url", "none"),
            ("", "none"),
        ] {
            assert_eq!(web_address(address), Err(scheme.to_owned()), "{address}");
        }
    }

    #[gtk::test]
    fn a_launch_that_the_person_closed_or_cancelled_is_not_a_failure() {
        for error in [
            glib::Error::new(gtk::DialogError::Dismissed, "dismissed"),
            glib::Error::new(gtk::DialogError::Cancelled, "cancelled"),
            glib::Error::new(gio::IOErrorEnum::Cancelled, "cancelled"),
        ] {
            assert_eq!(launch_failure(&error), None);
        }
        let failed = glib::Error::new(gio::IOErrorEnum::NotFound, "https://secret.example/x");
        let domain = launch_failure(&failed).expect("a failure");
        assert!(!domain.contains("secret"), "the log has no address");
    }

    #[gtk::test]
    fn a_web_address_goes_to_the_browser_and_says_nothing() {
        let (launched, said) = open_with("https://example.com/article");
        assert_eq!(launched, ["https://example.com/article"]);
        assert!(said.is_empty(), "{said:?}");
    }

    #[gtk::test]
    fn the_address_that_was_checked_is_the_one_that_goes_to_the_browser() {
        for (written, opened) in [
            (" https://example.com/a", "https://example.com/a"),
            (
                "https://example.com/my file",
                "https://example.com/my%20file",
            ),
            ("https://example.com/a\tb\nc", "https://example.com/abc"),
            (
                "https://example.com/?q=\"x\"",
                "https://example.com/?q=%22x%22",
            ),
        ] {
            let (launched, said) = open_with(written);
            assert_eq!(launched.last().map(String::as_str), Some(opened));
            assert!(said.is_empty(), "{written}: {said:?}");
        }
    }

    #[gtk::test]
    fn an_address_that_is_not_a_web_address_is_not_opened_and_the_toast_says_so() {
        let (launched, said) = open_with("file:///etc/passwd");
        assert!(launched.is_empty(), "{launched:?}");
        assert_eq!(said, ["Lectern could not open the browser."]);
    }

    #[gtk::test]
    fn a_browser_that_does_not_open_says_so_in_a_toast() {
        seam::answer_with(Err(glib::Error::new(
            gio::IOErrorEnum::NotSupported,
            "no browser",
        )));
        let (launched, said) = open_with("https://example.com/article");
        assert_eq!(launched, ["https://example.com/article"]);
        assert_eq!(said, ["Lectern could not open the browser."]);
    }

    #[gtk::test]
    fn a_browser_that_the_person_cancelled_says_nothing() {
        seam::answer_with(Err(glib::Error::new(gtk::DialogError::Dismissed, "")));
        let (launched, said) = open_with("https://example.com/article");
        assert_eq!(launched.len(), 1);
        assert!(said.is_empty(), "{said:?}");
    }
}
