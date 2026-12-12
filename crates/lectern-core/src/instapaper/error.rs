// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Why a request to the Instapaper API failed.
//!
//! The reference (<https://www.instapaper.com/developers/v2/reference/errors>)
//! sends an error with its HTTP status and a body
//! `{"error": {"code": ..., "message": ...}}`, where `code` repeats the
//! status and `message` may be reworded at any time. So the caller decides
//! by the status, never by the message, which only goes to the log.
//!
//! The transport (TAR-039) turns a status into a variant. Three variants say
//! what a status means on one endpoint, and only that endpoint's task sets
//! them: [`ApiError::PremiumRequired`], [`ApiError::ContentUnavailable`] and
//! [`ApiError::HighlightLimit`]. Two refuse an upload before it is sent:
//! [`ApiError::UnsupportedUpload`] and [`ApiError::UploadTooLarge`]; any
//! other request the client refuses itself is an [`ApiError::BadRequest`].
//!
//! No variant holds the token, a URL or a part of one. `Display` is for the
//! log; the interface writes its own sentence from the variant.

use std::time::Duration;

use crate::net::RequestFailure;

/// Why a request to the Instapaper API failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApiError {
    /// The HTTP client or a request could not be built: the base URL is not
    /// one the client accepts, the token cannot be an HTTP header value, or
    /// the request's query or body could not be written. What could not be
    /// built was not sent.
    #[error("could not set up the Instapaper client")]
    Setup,
    /// The request did not reach the server, or its answer did not arrive.
    #[error("the request to Instapaper failed: {0}")]
    Network(RequestFailure),
    /// 400: the request was malformed, or an argument was missing or
    /// invalid; on a bookmark, also "no such bookmark". `message` is the
    /// server's, for the log only (empty when the body had none).
    ///
    /// The client gives it too, for a request it refuses and does not send,
    /// since it breaks a rule of the reference (a `limit` over 500, say).
    /// `message` then begins with `not sent:` and names the rule, never the
    /// value.
    #[error("the request to Instapaper was refused as invalid: {message}")]
    BadRequest { message: String },
    /// 401: the token is missing, unknown or revoked.
    #[error("Instapaper refused the token (401)")]
    Unauthorized,
    /// 402: an external content quota (Instaparser's) is exhausted.
    #[error("an external content quota is exhausted (402)")]
    QuotaExhausted,
    /// 403: authenticated, but not allowed (the application is suspended or
    /// not approved, or the feature is for subscribers). `message` is the
    /// server's, for the log only.
    #[error("Instapaper does not allow this (403): {message}")]
    Forbidden { message: String },
    /// 404: no such endpoint.
    #[error("no such Instapaper endpoint (404)")]
    NotFound,
    /// 429: rate limited, after the transport's own retries;
    /// `retry_after` is the wait the server asked for, when it asked.
    #[error("Instapaper is rate limiting the requests (429)")]
    RateLimited { retry_after: Option<Duration> },
    /// 5xx: the server failed, after the transport's own retries;
    /// `retry_after` is the wait the server asked for, when it asked (a 503
    /// often does).
    #[error("Instapaper failed ({status})")]
    Server {
        status: u16,
        retry_after: Option<Duration>,
    },
    /// A status the reference does not list.
    #[error("Instapaper answered an unexpected status ({status})")]
    UnexpectedStatus { status: u16 },
    /// The answer's body is not what the endpoint returns.
    #[error("the answer from Instapaper could not be read")]
    InvalidResponse,
    /// 403 on an upload: the account has no Premium subscription.
    #[error("the upload needs a Premium account (403)")]
    PremiumRequired,
    /// 400 on a parse: Instapaper could not produce readable text for the
    /// article, so the prefetch does not try again on every cycle.
    #[error("Instapaper has no readable text for the article (400)")]
    ContentUnavailable,
    /// 403 on a new highlight: a free account's five highlights of the month
    /// are used up.
    #[error("the monthly highlight limit of a free account is reached (403)")]
    HighlightLimit,
    /// An upload's file name does not end in `.txt`, `.md` or `.markdown`;
    /// it was not sent.
    #[error("only plain text and Markdown files can be uploaded")]
    UnsupportedUpload,
    /// An upload's file is larger than the API's limit of `limit` bytes; it
    /// was not sent.
    #[error("the file is larger than the upload limit of {limit} bytes")]
    UploadTooLarge { limit: u64 },
}
