// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the core's HTTP clients share: the API v2 client (TAR-039), the
//! download of a page (TAR-041) and the image cache (TAR-042).
//!
//! No error of the core holds a URL or a part of it (host, port, path or
//! query): the errors go to the log, and a URL may carry a token. A reqwest
//! error prints its URL, and its sources sometimes name the host (a TLS
//! certificate issued for another name, say), so only its kind is kept, as a
//! [`RequestFailure`].
//!
//! The classification is the one TAR-035 wrote and tested in
//! `lectern-gtk/src/network/page.rs`, copied as it is; its tests come into
//! the core with the download, in TAR-041.

use std::error::Error as _;
use std::fmt;
use std::io;

/// The User-Agent of every request the core makes: some sites refuse a
/// request that has none.
pub const USER_AGENT: &str = concat!(
    "Lectern/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/paivaricardo/lectern)"
);

/// How a request failed, without the URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestFailure {
    /// The server's name did not resolve.
    Dns,
    /// The connection failed; the kind of the I/O error underneath, when
    /// there is one.
    Connect(Option<io::ErrorKind>),
    /// The TLS handshake failed: a certificate refused, say, or a server
    /// that does not speak TLS.
    Tls,
    /// The connection or the whole request took too long.
    Timeout,
    /// The server redirected past reqwest's limit.
    Redirects,
    /// The connection broke while the body came.
    Body,
    /// Any other failure.
    Other,
}

impl RequestFailure {
    /// The kind of a failed request; the error itself, which may name the
    /// URL, is dropped.
    pub fn of(error: &reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else if error.is_redirect() {
            Self::Redirects
        } else if error.is_dns() {
            Self::Dns
        } else if error.is_connect() {
            // The TLS stack (tokio-rustls) reports its errors, a refused
            // certificate among them, as invalid data; their message may name
            // the host.
            let kinds = io_error_kinds(error);
            if kinds.contains(&io::ErrorKind::InvalidData) {
                Self::Tls
            } else {
                Self::Connect(kinds.last().copied())
            }
        } else if error.is_body() || error.is_decode() {
            Self::Body
        } else {
            Self::Other
        }
    }
}

/// The kinds of the I/O errors among the sources of `error`, outermost
/// first, with those an I/O error wraps: its `source` skips them, and
/// hyper-rustls wraps the TLS stack's error in one of its own.
fn io_error_kinds(error: &reqwest::Error) -> Vec<io::ErrorKind> {
    let mut kinds = Vec::new();
    let mut source = error.source();
    while let Some(cause) = source {
        let mut io_error = cause.downcast_ref::<io::Error>();
        while let Some(current) = io_error {
            kinds.push(current.kind());
            io_error = current
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<io::Error>());
        }
        source = cause.source();
    }
    kinds
}

impl fmt::Display for RequestFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dns => f.write_str("could not find the server's address"),
            Self::Connect(Some(kind)) => write!(f, "could not connect to the server ({kind})"),
            Self::Connect(None) => f.write_str("could not connect to the server"),
            Self::Tls => f.write_str("could not make a secure connection to the server"),
            Self::Timeout => f.write_str("the server did not answer in time"),
            Self::Redirects => f.write_str("the server redirected too many times"),
            Self::Body => f.write_str("the connection broke while the answer came"),
            Self::Other => f.write_str("the request failed"),
        }
    }
}
