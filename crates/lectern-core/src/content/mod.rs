// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The text of an article, to read offline (ARC-10): HTML cleaned and turned
//! into Markdown (`markdown.rs`, TAR-040), the page downloaded and its
//! article extracted when Instapaper does not parse it (`fetch.rs` and
//! `extract.rs`, TAR-041), the images kept on disk (`images.rs`, TAR-042)
//! and the language and length of the text (`metrics.rs`, TAR-043).

mod download;
pub mod extract;
pub mod fetch;
pub mod images;
pub mod markdown;
pub mod metrics;

use std::io;

use crate::net::RequestFailure;

/// Why a page, an article or an image could not be had. No variant holds
/// the URL or a part of it (see [`crate::net`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContentError {
    /// The HTTP client could not be built.
    #[error("could not set up the download")]
    Setup,
    /// The address is not an `http` or `https` one.
    #[error("the address is not a web address")]
    NotWebAddress,
    /// The request failed, before the answer or while its body came.
    #[error("{0}")]
    Request(RequestFailure),
    /// The server answered with a status other than a success, or with only a
    /// part of what was asked (206).
    #[error("the server answered {0}")]
    Status(u16),
    /// The page is not HTML; its media type, when it is a well-formed one.
    #[error("the server sent {}, not HTML", .0.as_deref().unwrap_or("another type"))]
    NotHtml(Option<String>),
    /// The file is not an image; its media type, when it is a well-formed
    /// one.
    #[error("the server sent {}, not an image", .0.as_deref().unwrap_or("another type"))]
    NotImage(Option<String>),
    /// The answer is larger than `limit` bytes; `announced` is the size its
    /// Content-Length announced, when that showed it before the download.
    #[error("the answer is larger than the limit of {limit} bytes")]
    TooLarge {
        limit: usize,
        announced: Option<u64>,
    },
    /// The image has more than `limit` pixels (its width times its height, as
    /// its header says), which cannot be drawn without taking the memory of
    /// the computer. The file was not kept.
    #[error("the image has more than {limit} pixels")]
    TooManyPixels { limit: u64 },
    /// The page has more than `limit` elements, too many to look for the
    /// article among them.
    #[error("the page has more than {limit} elements")]
    TooManyElements { limit: usize },
    /// The page has no text.
    #[error("the page is empty")]
    Empty,
    /// The extraction found no article in the page.
    #[error("no article was found in the page")]
    NoArticle,
    /// The HTML could not be turned into Markdown.
    #[error("the HTML could not be turned into Markdown")]
    Conversion,
    /// The image cache's folder could not be read or written.
    #[error("the image cache failed ({0})")]
    Io(io::ErrorKind),
}
