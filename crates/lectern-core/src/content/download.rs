// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the downloads of a page (`fetch.rs`) and of an image (`images.rs`)
//! have in common: the client, the answer that counts as one, its type and
//! its body up to a limit. Nothing here tries again, and no error names the
//! address. Most of the tests are those of the two callers.

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ACCEPT_ENCODING, CONTENT_TYPE};
use reqwest::{Client, ClientBuilder, Response, StatusCode};
use url::Url;

use super::ContentError;
use crate::net::{RequestFailure, USER_AGENT};

/// How long the connection to a server may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a whole download may take, its body included.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(60);

/// The settings of a download client that asks for the types in `accept`:
/// Lectern's User-Agent, no compression, which this client would not undo,
/// reqwest's redirect policy (it follows up to ten) with no `Referer`, which
/// would tell each server where the last one sent it from, and the timeouts
/// above.
pub(super) fn builder(accept: &'static str) -> ClientBuilder {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static(accept));
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    Client::builder()
        .user_agent(USER_AGENT)
        .default_headers(headers)
        .referer(false)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
}

/// Asks for `url` and returns the answer, with its body still to come, when
/// it is a success that brings the whole.
pub(super) async fn get(http: &Client, url: Url) -> Result<Response, ContentError> {
    let response = http.get(url).send().await.map_err(failed)?;
    let status = response.status();
    // A part is a success that nobody asked for.
    if !status.is_success() || status == StatusCode::PARTIAL_CONTENT {
        return Err(ContentError::Status(status.as_u16()));
    }
    Ok(response)
}

/// The body of `response`, of at most `limit` bytes.
pub(super) async fn body(mut response: Response, limit: usize) -> Result<Vec<u8>, ContentError> {
    let announced = response.content_length();
    if announced.is_some_and(|announced| announced > u64::try_from(limit).unwrap_or(u64::MAX)) {
        return Err(ContentError::TooLarge { limit, announced });
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if body.len().saturating_add(chunk.len()) > limit {
            return Err(ContentError::TooLarge {
                limit,
                announced: None,
            });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// The media type of the Content-Type, in lower case and without its
/// parameters; `None` when there is none, or it is not a well-formed one
/// (RFC 6838): an error never repeats just any text a server sends.
pub(super) fn declared_type(headers: &HeaderMap) -> Option<String> {
    let is_name = |name: &str| {
        (1..=127).contains(&name.len())
            && name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "!#$&-^_.+".contains(c))
    };
    let media_type = headers
        .get(CONTENT_TYPE)?
        .to_str()
        .ok()?
        .split(';')
        .next()?
        .trim()
        .to_ascii_lowercase();
    let (kind, subtype) = media_type.split_once('/')?;
    (is_name(kind) && is_name(subtype)).then_some(media_type)
}

/// A failed request. The error may name the URL: only its kind stays.
#[expect(
    clippy::needless_pass_by_value,
    reason = "map_err gives the error away"
)]
fn failed(error: reqwest::Error) -> ContentError {
    ContentError::Request(RequestFailure::of(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_well_formed_type_is_told() {
        let declared = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, value.parse().unwrap());
            declared_type(&headers)
        };
        let longest = format!("text/{}", "a".repeat(127));

        for media_type in ["image/svg+xml", "application/vnd.ms-excel", &longest] {
            assert_eq!(declared(media_type).as_deref(), Some(media_type));
        }
        assert_eq!(
            declared(" Text/HTML ; charset=utf-8").as_deref(),
            Some("text/html")
        );
        for other in [
            "",
            "text",
            "text/",
            "/html",
            "text/+html",
            "text/a b",
            "text/html/x",
            "example.com:80/x",
            &format!("{longest}a"),
        ] {
            assert_eq!(declared(other), None, "{other}");
        }
        assert_eq!(declared_type(&HeaderMap::new()), None);
    }
}
