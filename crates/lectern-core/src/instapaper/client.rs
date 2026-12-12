// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The HTTP transport of the API client: the base URL (the real one or a
//! test server's), the token as `Authorization: Bearer`, JSON both ways,
//! the User-Agent and the timeouts, the retries of a 429 and a 5xx, and the
//! status of an answer turned into an [`ApiError`](super::ApiError); and the
//! [`ApiConnector`](super::ApiConnector) of the real client, which keeps the
//! base URL and the HTTP client and builds a client for each token. The
//! connector needs no API trait of its client, so it compiles while the
//! client implements only [`AccountApi`](super::AccountApi); TAR-046 to
//! TAR-049 add the other four. Written by TAR-039.
//!
//! Each endpoint is a call to [`Client::json`], [`Client::get`],
//! [`Client::post`] or [`Client::empty`], with the request's [`Retry`]
//! policy; the policy of each endpoint, and why, is in `plans/TAR-039.md`.
//!
//! No error, `Debug` output or log line here holds the token or any part of
//! a URL: a failed request keeps only its kind ([`RequestFailure`]), and the
//! log names the method and the status, never the path.

use std::fmt;
use std::time::Duration;

use jiff::fmt::rfc2822::DateTimeParser;
use jiff::Timestamp;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, RETRY_AFTER};
use reqwest::redirect::Policy;
use reqwest::{ClientBuilder, Method, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use url::{Host, Url};
use zeroize::Zeroizing;

use super::{ApiConnector, ApiError};
use crate::net::{RequestFailure, USER_AGENT};
use crate::secrets::Secret;

/// The base URL of the Instapaper API v2.
pub const BASE_URL: &str = "https://www.instapaper.com/api/2";

/// How long the connection to the server may take (TAR-035's value).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a whole request may take, the sending of its body and its answer
/// included (TAR-035's value). An endpoint whose body is large gives its
/// request a limit of its own, in `prepare`: the upload of a file does.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(60);

/// How many times a request is sent at most: the first attempt and three
/// retries.
const MAX_ATTEMPTS: u32 = 4;

/// The shortest wait before the first retry; it doubles before each retry
/// after it. A longer `Retry-After` is waited instead.
const FIRST_WAIT: Duration = Duration::from_secs(1);

/// The longest `Retry-After` the transport waits itself. A longer one ends
/// the retries, and the error carries it, for the caller to schedule.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// The longest `Retry-After` an error reports. A server may send any
/// number: cut to a day, it can be added to an instant without overflow.
const LONGEST_RETRY_AFTER: Duration = Duration::from_hours(24);

/// The largest answer the client reads: 32 MiB. A page of 500 bookmarks, the
/// most the API lists at once, fits with 64 KiB for each. So does the parse
/// of the largest file it takes, 5 MB, even when the JSON writes each
/// character outside ASCII as `\uXXXX`, which at most triples the text.
const MAX_ANSWER_BYTES: usize = 32 * 1024 * 1024;

/// The largest error body the client reads for its message: 64 KiB.
const MAX_ERROR_BYTES: usize = 64 * 1024;

/// The scheme of the `Authorization` header.
const BEARER: &[u8] = b"Bearer ";

/// Which failed answers the transport sends a request again after. The
/// policy of each endpoint is in `plans/TAR-039.md`.
///
/// # After a create that failed
///
/// The error of a [`NotIdempotent`](Self::NotIdempotent) request says
/// whether the server stored the new thing:
///
/// - not stored: any 4xx, the 429 of [`ApiError::RateLimited`] included;
///   [`ApiError::Network`] with [`Dns`](RequestFailure::Dns),
///   [`Connect`](RequestFailure::Connect) or [`Tls`](RequestFailure::Tls);
///   and a request refused before it was sent, as with [`ApiError::Setup`];
/// - stored, but the answer could not be read:
///   [`ApiError::InvalidResponse`]. Sending it again is wrong: the next
///   pull brings it, and a highlight, which no pull brings, comes with the
///   list of its bookmark's highlights;
/// - unknown: [`ApiError::Server`]; [`ApiError::Network`] with
///   [`Timeout`](RequestFailure::Timeout), [`Body`](RequestFailure::Body) or
///   [`Other`](RequestFailure::Other); and an
///   [`ApiError::UnexpectedStatus`] that is not a 4xx. The caller looks for
///   it on the server before it sends it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// After a 429 and after a 5xx: the request does the same thing when it
    /// is sent twice (a read, an update, a move, a like, a delete).
    Idempotent,
    /// After a 429 only, which refuses the request before the server does
    /// anything: the request creates something. A 5xx may come after the
    /// server stored it, and a second send would then store private content
    /// twice, or get a 400 for a folder, a tag or a highlight that now
    /// exists. A URL or a file saved again makes no duplicate, but follows
    /// the same rule, so that every create has one.
    NotIdempotent,
}

/// Builds a [`Client`] for each token, with the base URL and the HTTP
/// client every client shares.
#[derive(Clone)]
pub struct Connector {
    base: Url,
    http: reqwest::Client,
}

impl Connector {
    /// A connector to the real API, at [`BASE_URL`].
    pub fn new() -> Result<Self, ApiError> {
        Self::with_base_url(BASE_URL)
    }

    /// A connector to the API at `base_url`, such as a test server's. The
    /// endpoints' paths go under it, so it names the API's root, with or
    /// without a final `/`. It is an `https` URL with no user, query or
    /// fragment; `http`, which would send the token in clear, is only for a
    /// loopback host. Any other is [`ApiError::Setup`].
    pub fn with_base_url(base_url: &str) -> Result<Self, ApiError> {
        Self::with_http(
            base_url,
            http_builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .timeout(TOTAL_TIMEOUT),
        )
    }

    /// A connector to `base_url` whose HTTP client `http` builds. A loopback
    /// host is reached without a proxy, the system's included: plain `http`
    /// would give the proxy the token in clear.
    fn with_http(base_url: &str, http: ClientBuilder) -> Result<Self, ApiError> {
        let base = Url::parse(base_url).map_err(|_| ApiError::Setup)?;
        let loopback = is_loopback(&base);
        let accepted = (base.scheme() == "https" || (base.scheme() == "http" && loopback))
            && base.username().is_empty()
            && base.password().is_none()
            && base.query().is_none()
            && base.fragment().is_none();
        if !accepted {
            return Err(ApiError::Setup);
        }
        let http = if loopback { http.no_proxy() } else { http };
        let http = http.build().map_err(|_| ApiError::Setup)?;
        Ok(Self { base, http })
    }
}

// The base URL stays out of the output, as every URL does (`net.rs`).
impl fmt::Debug for Connector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connector").finish_non_exhaustive()
    }
}

impl ApiConnector for Connector {
    type Api = Client;

    /// A client that sends `token`. A token that cannot be an HTTP header
    /// value (a line break in it, say) is [`ApiError::Setup`]; any other is
    /// left for [`AccountApi::me`](super::AccountApi::me) to check.
    fn connect(&self, token: Secret) -> Result<Client, ApiError> {
        // Built only to be checked, and dropped at once.
        drop(authorization(&token)?);
        Ok(Client {
            base: self.base.clone(),
            http: self.http.clone(),
            token,
        })
    }
}

/// Whether `url` names this machine, so that what is sent to it does not
/// leave it.
fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// The settings of the API's HTTP client, but for its timeouts: Lectern's
/// User-Agent, JSON in `Accept`, and no redirect, so that the token never
/// follows one (the API does not redirect, and a 3xx is
/// [`ApiError::UnexpectedStatus`]).
fn http_builder() -> ClientBuilder {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .default_headers(headers)
        .redirect(Policy::none())
}

/// A client of the API for one account: every request carries its token.
pub struct Client {
    base: Url,
    http: reqwest::Client,
    token: Secret,
}

// Neither the base URL nor the token goes into the output.
impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}

impl Client {
    /// Sends a request and reads its JSON answer as a `T`.
    ///
    /// `path` is the list of the path's segments under the base URL, each
    /// percent-encoded (`&["bookmarks", "42", "move"]`). `prepare` adds
    /// the query, the JSON body or the multipart form to the request; it
    /// runs again before each retry, since a multipart form cannot be
    /// cloned. Its error is returned as it is, and that attempt is not
    /// sent. `retry` says which failures the request is sent again after,
    /// and what a failed create leaves on the server. An answer that is not
    /// a `T`, or is larger than 32 MiB, is [`ApiError::InvalidResponse`].
    ///
    /// It can take up to 330 s: four attempts of 60 s each, and three waits
    /// of 30 s, the longest `Retry-After` it waits. Without a `Retry-After`
    /// the waits add 7 s in all. The 60 s count the sending of the body, so
    /// an endpoint with a large one sets its own limit in `prepare`, with
    /// [`RequestBuilder::timeout`]: the upload of a file takes up to 300 s an
    /// attempt, and 1,290 s in all. Dropping the future stops it, at any
    /// point.
    pub async fn json<T, F>(
        &self,
        method: Method,
        path: &[&str],
        retry: Retry,
        prepare: F,
    ) -> Result<T, ApiError>
    where
        T: DeserializeOwned,
        F: Fn(RequestBuilder) -> Result<RequestBuilder, ApiError> + Send,
    {
        let response = self.send(method, path, retry, prepare).await?;
        decode(&read(response, MAX_ANSWER_BYTES).await?)
    }

    /// A `GET` of `path`, with no query, and its JSON answer as a `T`
    /// (see [`Client::json`]).
    pub async fn get<T: DeserializeOwned>(&self, path: &[&str]) -> Result<T, ApiError> {
        self.json(Method::GET, path, Retry::Idempotent, Ok).await
    }

    /// A `POST` of `body`, as JSON, to `path`, and its JSON answer as a `T`
    /// (see [`Client::json`]).
    pub async fn post<T, B>(&self, path: &[&str], retry: Retry, body: &B) -> Result<T, ApiError>
    where
        T: DeserializeOwned,
        B: Serialize + Sync,
    {
        self.json(Method::POST, path, retry, |request| Ok(request.json(body)))
            .await
    }

    /// Sends a request whose answer has nothing to read, such as a
    /// `DELETE` (see [`Client::json`]).
    pub async fn empty<F>(
        &self,
        method: Method,
        path: &[&str],
        retry: Retry,
        prepare: F,
    ) -> Result<(), ApiError>
    where
        F: Fn(RequestBuilder) -> Result<RequestBuilder, ApiError> + Send,
    {
        self.send(method, path, retry, prepare).await.map(drop)
    }

    /// Sends a request, again after a failure `retry` allows, and returns
    /// the first answer with a 2xx status; any other ends as an
    /// [`ApiError`].
    async fn send<F>(
        &self,
        method: Method,
        path: &[&str],
        retry: Retry,
        prepare: F,
    ) -> Result<Response, ApiError>
    where
        F: Fn(RequestBuilder) -> Result<RequestBuilder, ApiError> + Send,
    {
        let url = self.url(path)?;
        let mut attempt = 1;
        loop {
            // Built for each attempt, so that Lectern holds no header with
            // the token between them.
            let request = prepare(self.http.request(method.clone(), url.clone()))?
                .header(AUTHORIZATION, authorization(&self.token)?);
            let response = request
                .send()
                .await
                .map_err(|error| request_error(&error))?;
            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            let retry_after = retry_after(response.headers(), Timestamp::now());
            let Some(wait) = next_wait(retry, status, attempt, retry_after) else {
                return Err(error_of(status, retry_after, response).await);
            };
            tracing::warn!(
                %method,
                status = status.as_u16(),
                attempt,
                ?wait,
                "Instapaper refused or failed the request; sending it again after a wait"
            );
            drop(response);
            tokio::time::sleep(wait).await;
            attempt += 1;
        }
    }

    /// The URL of `path`, under the base URL.
    fn url(&self, path: &[&str]) -> Result<Url, ApiError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|()| ApiError::Setup)?
            .pop_if_empty()
            .extend(path);
        Ok(url)
    }
}

/// The value of `Authorization: Bearer <token>`, marked sensitive, so that
/// its `Debug` output hides it.
///
/// Only the buffer it is formatted in is zeroed when dropped. The copies
/// made from there on are not: the header value itself, dropped with its
/// request, and those of the HTTP and TLS stack. hyper empties its write
/// buffer without zeroing it, so a copy can stay in a pooled connection
/// after the request.
fn authorization(token: &Secret) -> Result<HeaderValue, ApiError> {
    let token = token.expose().as_bytes();
    let mut value = Zeroizing::new(Vec::with_capacity(BEARER.len() + token.len()));
    value.extend_from_slice(BEARER);
    value.extend_from_slice(token);
    let mut header = HeaderValue::from_bytes(&value).map_err(|_| ApiError::Setup)?;
    header.set_sensitive(true);
    Ok(header)
}

/// The error of a request that brought no answer: its kind, without the
/// URL. A request that could not be built is [`ApiError::Setup`].
fn request_error(error: &reqwest::Error) -> ApiError {
    if error.is_builder() {
        ApiError::Setup
    } else {
        ApiError::Network(RequestFailure::of(error))
    }
}

/// How long to wait before attempt `attempt + 1`, after an answer with
/// `status` and, when it had one, a `Retry-After` of `retry_after`: the
/// longer of that and the backoff, so that a `Retry-After` of zero, or a
/// date already past, does not send the requests back to back. `None` when
/// the request is not sent again.
fn next_wait(
    retry: Retry,
    status: StatusCode,
    attempt: u32,
    retry_after: Option<Duration>,
) -> Option<Duration> {
    let retried = status == StatusCode::TOO_MANY_REQUESTS
        || (status.is_server_error() && retry == Retry::Idempotent);
    if !retried || attempt >= MAX_ATTEMPTS {
        return None;
    }
    let backoff = FIRST_WAIT.saturating_mul(2_u32.saturating_pow(attempt.saturating_sub(1)));
    let wait = retry_after.map_or(backoff, |asked| asked.max(backoff));
    (wait <= LONGEST_WAIT).then_some(wait)
}

/// The wait a `Retry-After` header asks for, in seconds or as an HTTP date
/// (a date already past is no wait), and no more than
/// [`LONGEST_RETRY_AFTER`]; `None` when there is no header, or it is
/// neither.
fn retry_after(headers: &HeaderMap, now: Timestamp) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    let asked = if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        // Only a number too large for a `u64` fails here.
        Duration::from_secs(value.parse().unwrap_or(u64::MAX))
    } else {
        let at = DateTimeParser::new().parse_timestamp(value).ok()?;
        Duration::try_from(at.duration_since(now)).unwrap_or(Duration::ZERO)
    };
    Some(asked.min(LONGEST_RETRY_AFTER))
}

/// The error body of the reference: `{"error": {"code": ..., "message":
/// ...}}`; `code` repeats the status.
#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Deserialize)]
struct ErrorDetail {
    #[serde(default)]
    message: String,
}

/// The [`ApiError`] of an answer with `status`, which is not a 2xx, once
/// the retries are over.
async fn error_of(
    status: StatusCode,
    retry_after: Option<Duration>,
    response: Response,
) -> ApiError {
    match status.as_u16() {
        400 => ApiError::BadRequest {
            message: message(response).await,
        },
        401 => ApiError::Unauthorized,
        402 => ApiError::QuotaExhausted,
        403 => ApiError::Forbidden {
            message: message(response).await,
        },
        404 => ApiError::NotFound,
        429 => ApiError::RateLimited { retry_after },
        status @ 500..=599 => ApiError::Server {
            status,
            retry_after,
        },
        status => ApiError::UnexpectedStatus { status },
    }
}

/// Reads the body of an answer, of at most `limit` bytes: a larger one is
/// [`ApiError::InvalidResponse`], and the rest of it is not read.
async fn read(mut response: Response, limit: usize) -> Result<Vec<u8>, ApiError> {
    let too_large = || {
        tracing::warn!(limit, "the answer from Instapaper is too large");
        ApiError::InvalidResponse
    };
    let announced = response.content_length().unwrap_or_default();
    if announced > u64::try_from(limit).unwrap_or(u64::MAX) {
        return Err(too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| ApiError::Network(RequestFailure::of(&error)))?
    {
        if body.len().saturating_add(chunk.len()) > limit {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// The server's message in an error answer, for the log only; empty when
/// the body is not the reference's error body, or is larger than
/// [`MAX_ERROR_BYTES`].
async fn message(response: Response) -> String {
    let Ok(body) = read(response, MAX_ERROR_BYTES).await else {
        return String::new();
    };
    serde_json::from_slice::<ErrorBody>(&body)
        .map(|body| body.error.message)
        .unwrap_or_default()
}

/// Reads a JSON answer as a `T`. The log gets only where the reading
/// failed: serde's message can quote the body, which can hold the user's
/// URLs.
fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|error| {
        tracing::warn!(
            category = ?error.classify(),
            line = error.line(),
            column = error.column(),
            "could not read the answer from Instapaper"
        );
        ApiError::InvalidResponse
    })
}

/// What the tests of the endpoints share, here and in each resource's file
/// (TAR-046 to TAR-049): a client of a mockito server, the request that
/// server expects, and the log a call leaves.
#[cfg(test)]
pub(super) mod testing {
    use std::fmt::Write as _;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use mockito::{Matcher, Mock, Server, ServerGuard};
    use tracing::subscriber::DefaultGuard;

    use super::*;

    pub type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A value no real token has.
    pub const FAKE_TOKEN: &str = "fake-token-0123456789";

    /// Where the API lives on the test server, as on the real one.
    pub const API: &str = "/api/2";

    /// A client of `server`, with the real settings.
    pub fn client(server: &ServerGuard) -> Result<Client, ApiError> {
        Connector::with_base_url(&format!("{}{API}", server.url()))?
            .connect(Secret::new(FAKE_TOKEN))
    }

    /// A client of `server` with no timer of its own, for a paused clock:
    /// tokio would jump to reqwest's timeouts, or to hyper's idle interval,
    /// while the test waits for mockito's thread (see `plans/TAR-039.md`).
    /// A request that sets its own timeout, as the upload does, brings a timer
    /// back: it runs with the clock resumed.
    pub fn paused_client(server: &ServerGuard) -> Result<Client, ApiError> {
        Connector::with_http(
            &format!("{}{API}", server.url()),
            http_builder().pool_idle_timeout(None),
        )?
        .connect(Secret::new(FAKE_TOKEN))
    }

    /// A mock of one request, sent exactly once: `method` on `target`, which
    /// is the path under the API with its query, and `body`, all as they go
    /// on the wire; an empty `body` is a request without one, and any other
    /// is JSON. The caller gives the answer and creates the mock.
    ///
    /// The body is matched as text: mockito's JSON matcher panics in the
    /// server's thread, and aborts every test, when a request comes without
    /// one.
    pub fn mock(server: &mut ServerGuard, method: &str, target: &str, body: &str) -> Mock {
        let content_type = if body.is_empty() {
            Matcher::Missing
        } else {
            Matcher::from("application/json")
        };
        server
            .mock(method, format!("{API}{target}").as_str())
            .match_header("authorization", format!("Bearer {FAKE_TOKEN}").as_str())
            .match_header("content-type", content_type)
            .match_body(body)
            .with_header("content-type", "application/json")
            .expect(1)
    }

    /// A request an endpoint sends: its method, its target (see [`mock`]),
    /// and how many times it goes to a server that always fails: four, or one
    /// when it creates something (see [`Retry`]).
    pub type Sent = (&'static str, &'static str, usize);

    /// Makes `server` answer each of `requests` with `status` and `body`.
    /// Each mock expects its request as many times as the transport sends it
    /// for that status, which [`assert_all`] checks.
    pub async fn answer_all(
        server: &mut ServerGuard,
        requests: &[Sent],
        status: usize,
        body: &str,
    ) -> Vec<Mock> {
        let mut mocks = Vec::new();
        for &(method, target, sent_when_failing) in requests {
            let times = match status {
                429 => 4,
                500..=599 => sent_when_failing,
                _ => 1,
            };
            let mock = server
                .mock(method, format!("{API}{target}").as_str())
                .with_status(status)
                .with_body(body)
                .expect(times);
            mocks.push(mock.create_async().await);
        }
        mocks
    }

    /// Mocks that expect no request at all to reach `server`, for a call
    /// that is refused before it is sent; [`assert_all`] checks them.
    pub async fn expect_nothing(server: &mut ServerGuard) -> Vec<Mock> {
        let mut mocks = Vec::new();
        for method in ["GET", "POST", "DELETE"] {
            let mock = server.mock(method, Matcher::Any).expect(0);
            mocks.push(mock.create_async().await);
        }
        mocks
    }

    /// Checks that each of `mocks` got the requests it expects.
    pub async fn assert_all(mocks: &[Mock]) {
        for mock in mocks {
            mock.assert_async().await;
        }
    }

    /// The body of an error answer, as the reference writes it.
    pub fn error_body(status: u16, message: &str) -> String {
        serde_json::json!({"error": {"code": status, "message": message}}).to_string()
    }

    pub fn bad_request(message: &str) -> ApiError {
        ApiError::BadRequest {
            message: message.to_owned(),
        }
    }

    /// The error statuses of the reference, each with a message for the log
    /// and what the transport makes of it; and a 200 whose body is not what
    /// an endpoint returns.
    fn failures() -> [(u16, &'static str, ApiError); 8] {
        let suspended = "Application is suspended";
        let forbidden = ApiError::Forbidden {
            message: suspended.to_owned(),
        };
        let limited = ApiError::RateLimited { retry_after: None };
        let failed = ApiError::Server {
            status: 500,
            retry_after: None,
        };
        [
            (400, "Invalid request", bad_request("Invalid request")),
            (401, "Authentication failed", ApiError::Unauthorized),
            (402, "Credit limit exceeded", ApiError::QuotaExhausted),
            (403, suspended, forbidden),
            (404, "No such endpoint", ApiError::NotFound),
            (429, "Rate limit exceeded", limited),
            (500, "Something went wrong", failed),
            (200, "", ApiError::InvalidResponse),
        ]
    }

    /// Checks what each of `endpoints` gives for each of [`failures`], and
    /// how many times it is sent: the error of the transport, so a 404 is not
    /// an empty list, nor something already deleted. `own` has the ones an
    /// endpoint gives instead: the status, the endpoint's place and its
    /// error. A delete does not read its answer, so the 200 is no error there.
    ///
    /// `errors` sends the requests, in the order of `endpoints`, and returns
    /// the error of each. It runs on a paused clock.
    pub async fn assert_errors<const N: usize>(
        endpoints: &[Sent; N],
        errors: impl AsyncFn(&Client) -> [Option<ApiError>; N],
        own: &[(u16, usize, ApiError)],
    ) -> TestResult {
        for (status, message, common) in failures() {
            let mut server = Server::new_async().await;
            let body = error_body(status, message);
            let mocks = answer_all(&mut server, endpoints, status.into(), &body).await;

            let errors = errors(&paused_client(&server)?).await;

            assert_all(&mocks).await;
            for (place, (endpoint, error)) in endpoints.iter().zip(errors).enumerate() {
                let own = own.iter().find(|own| (own.0, own.1) == (status, place));
                let expected = match own {
                    Some((_, _, error)) => Some(error.clone()),
                    None if status == 200 && endpoint.0 == "DELETE" => None,
                    None => Some(common.clone()),
                };
                assert_eq!(error, expected, "{status} on {endpoint:?}");
            }
        }
        Ok(())
    }

    /// Checks that `shown` holds neither the token nor any part of the
    /// server's URL.
    pub fn assert_hidden(shown: &str, server: &ServerGuard) {
        for hidden in [
            FAKE_TOKEN,
            server.url().as_str(),
            server.host_with_port().as_str(),
            API,
        ] {
            assert!(!shown.contains(hidden), "{shown}");
        }
    }

    /// Captures what this crate logs on this thread, from
    /// [`start`](Self::start) until it is dropped.
    pub struct LogCapture {
        log: Log,
        _default: DefaultGuard,
        _second: tracing::Dispatch,
    }

    impl LogCapture {
        pub fn start() -> Self {
            // With one dispatcher registered, tracing works out whether a
            // callsite is wanted from the default of the thread that reaches
            // it first: a test running in parallel, with none, would make it
            // "never" for every thread. A second registered dispatcher makes
            // tracing ask each registered one instead, the capture included.
            let second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
            let log = Log::default();
            Self {
                _default: tracing::subscriber::set_default(log.clone()),
                log,
                _second: second,
            }
        }

        /// The fields of every event and span so far, as text.
        pub fn text(&self) -> String {
            self.log.text().clone()
        }
    }

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<String>>);

    impl Log {
        fn text(&self) -> MutexGuard<'_, String> {
            self.0.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    struct Fields<'a>(&'a mut String);

    impl tracing::field::Visit for Fields<'_> {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
            let _ = write!(self.0, "{}={value:?} ", field.name());
        }
    }

    impl tracing::Subscriber for Log {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            metadata.target().starts_with("lectern_core")
        }

        fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            span.record(&mut Fields(&mut self.text()));
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
            values.record(&mut Fields(&mut self.text()));
        }

        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            event.record(&mut Fields(&mut self.text()));
        }

        fn enter(&self, _: &tracing::span::Id) {}

        fn exit(&self, _: &tracing::span::Id) {}
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};

    use mockito::{Matcher, Server, ServerGuard};
    use serde_json::{json, Value};
    use tokio::time::Instant;

    use super::testing::{
        assert_all, assert_hidden, client, expect_nothing, mock, paused_client, LogCapture,
        TestResult, API, FAKE_TOKEN,
    };
    use super::*;
    use crate::instapaper::types::User;

    /// The body of a `POST /folders`.
    const ESSAYS: &str = r#"{"title":"Essays"}"#;

    /// Sends one `GET /me` that the server answers with `status` and
    /// `body`, checks that it was sent once, and returns its error, which
    /// must hide the token and the URL.
    async fn error_for(status: usize, body: &str) -> Result<ApiError, Box<dyn std::error::Error>> {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", "/api/2/me")
            .with_status(status)
            .with_header("content-type", "application/json")
            .with_body(body)
            .expect(1)
            .create_async()
            .await;

        let result = client(&server)?.get::<Value>(&["me"]).await;

        mock.assert_async().await;
        let Err(error) = result else {
            return Err("the request succeeded".into());
        };
        assert_hidden(&format!("{error} {error:?}"), &server);
        Ok(error)
    }

    // --- The request --------------------------------------------------------

    #[tokio::test]
    async fn a_request_carries_the_token_the_user_agent_and_accept() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", "/api/2/me")
            .match_header("authorization", format!("Bearer {FAKE_TOKEN}").as_str())
            .match_header("user-agent", USER_AGENT)
            .match_header("accept", "application/json")
            .with_body(r#"{"id": 42}"#)
            .create_async()
            .await;

        let answer = client(&server)?.get::<Value>(&["me"]).await?;

        mock.assert_async().await;
        assert_eq!(answer, json!({"id": 42}));
        Ok(())
    }

    #[tokio::test]
    async fn a_json_body_goes_as_json() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("POST", "/api/2/folders")
            .match_header("content-type", "application/json")
            .match_body(ESSAYS)
            .with_body(r#"{"folder_id": 7, "title": "Essays"}"#)
            .create_async()
            .await;

        let answer = client(&server)?
            .json::<Value, _>(
                Method::POST,
                &["folders"],
                Retry::NotIdempotent,
                |request| Ok(request.json(&json!({"title": "Essays"}))),
            )
            .await?;

        mock.assert_async().await;
        assert_eq!(answer, json!({"folder_id": 7, "title": "Essays"}));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_post_sends_its_body_and_keeps_the_retry_policy() -> TestResult {
        for (retry, attempts) in [(Retry::Idempotent, 2), (Retry::NotIdempotent, 1)] {
            let mut server = Server::new_async().await;
            let failed = mock(&mut server, "POST", "/folders", ESSAYS)
                .with_status(500)
                .create_async()
                .await;
            let answered = mock(&mut server, "POST", "/folders", ESSAYS)
                .with_body(r#"{"folder_id": 7}"#)
                .expect(attempts - 1)
                .create_async()
                .await;

            let body = json!({"title": "Essays"});
            let answer = paused_client(&server)?
                .post::<Value, _>(&["folders"], retry, &body)
                .await;

            failed.assert_async().await;
            answered.assert_async().await;
            if retry == Retry::Idempotent {
                assert_eq!(answer?, json!({"folder_id": 7}));
            } else {
                let error = ApiError::Server {
                    status: 500,
                    retry_after: None,
                };
                assert_eq!(answer, Err(error));
            }
        }
        Ok(())
    }

    /// Every resource's tests rest on [`mock`]: a request that differs from
    /// the one it names, in anything, must not match.
    #[tokio::test]
    async fn a_mock_takes_only_the_request_it_names() -> TestResult {
        let mut server = Server::new_async().await;
        let with_body = mock(&mut server, "POST", "/folders?a=1", ESSAYS)
            .with_body("1")
            .create_async()
            .await;
        let without_body = mock(&mut server, "DELETE", "/folders/7", "")
            .with_body("2")
            .create_async()
            .await;
        let client = client(&server)?;
        let other = Connector::with_base_url(&format!("{}{API}", server.url()))?
            .connect(Secret::new("fake-other-token"))?;
        let send = async |client: &Client, method, path: &[&str], query, body: Option<&str>| {
            let prepare = |request: RequestBuilder| {
                let request = request.query(&[("a", query)]);
                Ok(match body {
                    Some(title) => request.json(&json!({ "title": title })),
                    None => request,
                })
            };
            client
                .json::<Value, _>(method, path, Retry::NotIdempotent, prepare)
                .await
        };

        // What each wrong request changes: the body, the query, the path, the
        // method and the token.
        let (post, folders) = (Method::POST, ["folders"]);
        let essays = Some("Essays");
        for wrong in [
            send(&client, post.clone(), &folders, "1", Some("Essay")).await,
            send(&client, post.clone(), &folders, "1", None).await,
            send(&client, post.clone(), &folders, "2", essays).await,
            send(&client, post.clone(), &["folder"], "1", essays).await,
            send(&client, Method::PUT, &folders, "1", essays).await,
            send(&other, post.clone(), &folders, "1", essays).await,
        ] {
            assert!(
                matches!(wrong, Err(ApiError::Server { status: 501, .. })),
                "{wrong:?}"
            );
        }
        assert!(!with_body.matched_async().await);
        let right = send(&client, post, &folders, "1", essays).await;
        assert_eq!(right, Ok(json!(1)));
        with_body.assert_async().await;

        // And a body where the mock names none.
        let path = ["folders", "7"];
        let delete = |body: Option<Value>| {
            client.json::<Value, _>(
                Method::DELETE,
                &path,
                Retry::NotIdempotent,
                move |request| {
                    Ok(match &body {
                        Some(body) => request.json(body),
                        None => request,
                    })
                },
            )
        };
        assert!(delete(Some(json!({}))).await.is_err());
        assert!(!without_body.matched_async().await);
        assert_eq!(delete(None).await, Ok(json!(2)));
        without_body.assert_async().await;
        Ok(())
    }

    /// And on [`expect_nothing`] and [`assert_all`], which must fail the test
    /// when a request was sent after all.
    #[tokio::test]
    async fn a_request_that_must_not_be_sent_is_noticed() -> TestResult {
        for method in [Method::GET, Method::POST, Method::DELETE] {
            let mut server = Server::new_async().await;
            let nothing = expect_nothing(&mut server).await;
            assert_all(&nothing).await;

            client(&server)?
                .empty(method, &["me"], Retry::NotIdempotent, Ok)
                .await?;

            let checked = tokio::spawn(async move { assert_all(&nothing).await }).await;
            assert!(checked.is_err_and(|error| error.is_panic()));
        }
        Ok(())
    }

    #[tokio::test]
    async fn path_segments_are_encoded_and_the_query_added() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", "/api/2/tags/a%2Fb%3F")
            .match_query(Matcher::UrlEncoded("limit".into(), "25".into()))
            .with_body("[]")
            .create_async()
            .await;

        let answer = client(&server)?
            .json::<Value, _>(
                Method::GET,
                &["tags", "a/b?"],
                Retry::Idempotent,
                |request| Ok(request.query(&[("limit", "25")])),
            )
            .await?;

        mock.assert_async().await;
        assert_eq!(answer, json!([]));
        Ok(())
    }

    #[tokio::test]
    async fn a_base_url_may_end_in_a_slash() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", "/api/2/me")
            .with_body("{}")
            .create_async()
            .await;

        let client = Connector::with_base_url(&format!("{}{API}/", server.url()))?
            .connect(Secret::new(FAKE_TOKEN))?;
        client.get::<Value>(&["me"]).await?;

        mock.assert_async().await;
        Ok(())
    }

    #[tokio::test]
    async fn empty_reads_no_answer() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("DELETE", "/api/2/bookmarks/7")
            .match_header("authorization", format!("Bearer {FAKE_TOKEN}").as_str())
            .create_async()
            .await;

        client(&server)?
            .empty(Method::DELETE, &["bookmarks", "7"], Retry::Idempotent, Ok)
            .await?;

        mock.assert_async().await;
        Ok(())
    }

    #[tokio::test]
    async fn a_request_that_cannot_be_prepared_is_not_sent() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("POST", "/api/2/bookmarks/upload")
            .expect(0)
            .create_async()
            .await;

        let result = client(&server)?
            .json::<Value, _>(
                Method::POST,
                &["bookmarks", "upload"],
                Retry::NotIdempotent,
                |_| Err(ApiError::UnsupportedUpload),
            )
            .await;

        mock.assert_async().await;
        assert_eq!(result, Err(ApiError::UnsupportedUpload));
        Ok(())
    }

    // --- The setup ----------------------------------------------------------

    #[test]
    fn the_real_base_url_sets_up() -> Result<(), ApiError> {
        Connector::new()?.connect(Secret::new(FAKE_TOKEN)).map(drop)
    }

    #[test]
    fn plain_http_is_only_for_loopback_hosts() {
        for (base_url, expected) in [
            ("http://127.0.0.1:1/api/2", Ok(())),
            ("http://[::1]:1/api/2", Ok(())),
            ("http://localhost:1/api/2", Ok(())),
            ("http://www.instapaper.com/api/2", Err(ApiError::Setup)),
            ("http://192.168.0.10/api/2", Err(ApiError::Setup)),
            ("http://localhost.example.com/api/2", Err(ApiError::Setup)),
        ] {
            let connector = Connector::with_base_url(base_url).map(drop);
            assert_eq!(connector, expected, "{base_url}");
        }
    }

    /// Whoever needs a proxy would lose the sync without it.
    #[tokio::test]
    async fn any_other_server_is_reached_through_the_proxy() -> TestResult {
        // The proxy refuses the connection; without it, the name of the
        // server, which exists nowhere, would fail first.
        let proxied = http_builder().proxy(reqwest::Proxy::all("http://127.0.0.1:1")?);
        let client = Connector::with_http("https://api.invalid/api/2", proxied)?
            .connect(Secret::new(FAKE_TOKEN))?;

        let result = client.get::<Value>(&["me"]).await;

        assert!(
            matches!(result, Err(ApiError::Network(RequestFailure::Connect(_)))),
            "{result:?}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_loopback_server_is_reached_without_a_proxy() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = mock_me(&mut server, 200, None, 1).await;

        // A proxy nobody runs, as a stray `HTTP_PROXY` would set.
        let proxied = http_builder().proxy(reqwest::Proxy::all("http://127.0.0.1:1")?);
        let client = Connector::with_http(&format!("{}{API}", server.url()), proxied)?
            .connect(Secret::new(FAKE_TOKEN))?;
        let answer = client.get::<Value>(&["me"]).await;

        assert_eq!(answer, Ok(json!({})));
        mock.assert_async().await;
        Ok(())
    }

    #[test]
    fn a_base_url_that_is_not_an_http_one_is_a_setup_error() {
        for base_url in [
            "not a URL",
            "mailto:reader@example.com",
            "ftp://example.com/api/2",
            "https://reader:secret@example.com/api/2",
            "https://example.com/api/2?key=value",
            "https://example.com/api/2#part",
        ] {
            assert_eq!(
                Connector::with_base_url(base_url).map(drop),
                Err(ApiError::Setup),
                "{base_url}"
            );
        }
    }

    #[test]
    fn a_token_that_cannot_be_a_header_is_a_setup_error() -> Result<(), ApiError> {
        let connector = Connector::with_base_url("http://127.0.0.1:1/api/2")?;
        for token in ["fake\ntoken", "fake\rtoken", "fake\0token"] {
            assert_eq!(
                connector.connect(Secret::new(token)).map(drop),
                Err(ApiError::Setup)
            );
        }
        Ok(())
    }

    #[test]
    fn the_authorization_header_is_sensitive() -> Result<(), ApiError> {
        let header = authorization(&Secret::new(FAKE_TOKEN))?;
        assert!(header.is_sensitive());
        assert_eq!(header.as_bytes(), format!("Bearer {FAKE_TOKEN}").as_bytes());
        assert!(!format!("{header:?}").contains(FAKE_TOKEN));
        Ok(())
    }

    #[tokio::test]
    async fn debug_hides_the_token_and_the_url() -> TestResult {
        let server = Server::new_async().await;
        let connector = Connector::with_base_url(&format!("{}{API}", server.url()))?;
        let client = connector.connect(Secret::new(FAKE_TOKEN))?;
        assert_hidden(&format!("{connector:?} {connector:#?}"), &server);
        assert_hidden(&format!("{client:?} {client:#?}"), &server);
        Ok(())
    }

    // --- One test per status ------------------------------------------------

    #[tokio::test]
    async fn a_400_keeps_the_server_message() -> TestResult {
        let error = error_for(
            400,
            r#"{"error": {"code": 400, "message": "Invalid URL specified"}}"#,
        )
        .await?;
        assert_eq!(
            error,
            ApiError::BadRequest {
                message: "Invalid URL specified".to_owned()
            }
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_400_without_an_error_body_has_no_message() -> TestResult {
        let error = error_for(400, "<html>Bad Request</html>").await?;
        assert_eq!(
            error,
            ApiError::BadRequest {
                message: String::new()
            }
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_401_is_a_refused_token() -> TestResult {
        let body = r#"{"error": {"code": 401, "message": "Authentication failed"}}"#;
        assert_eq!(error_for(401, body).await?, ApiError::Unauthorized);
        Ok(())
    }

    #[tokio::test]
    async fn a_402_is_an_exhausted_quota() -> TestResult {
        let body =
            r#"{"error": {"code": 402, "message": "Instaparser free credit limit exceeded"}}"#;
        assert_eq!(error_for(402, body).await?, ApiError::QuotaExhausted);
        Ok(())
    }

    #[tokio::test]
    async fn a_403_keeps_the_server_message() -> TestResult {
        let body = r#"{"error": {"code": 403, "message": "Application is suspended"}}"#;
        assert_eq!(
            error_for(403, body).await?,
            ApiError::Forbidden {
                message: "Application is suspended".to_owned()
            }
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_404_is_no_such_endpoint() -> TestResult {
        assert_eq!(error_for(404, "").await?, ApiError::NotFound);
        Ok(())
    }

    #[tokio::test]
    async fn a_status_the_reference_does_not_list_is_unexpected() -> TestResult {
        assert_eq!(
            error_for(409, "").await?,
            ApiError::UnexpectedStatus { status: 409 }
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_redirect_is_not_followed() -> TestResult {
        let mut server = Server::new_async().await;
        let moved = server
            .mock("GET", "/api/2/me")
            .with_status(302)
            .with_header("location", "/elsewhere")
            .expect(1)
            .create_async()
            .await;
        let elsewhere = server
            .mock("GET", "/elsewhere")
            .expect(0)
            .create_async()
            .await;

        let result = client(&server)?.get::<Value>(&["me"]).await;

        moved.assert_async().await;
        elsewhere.assert_async().await;
        assert_eq!(result, Err(ApiError::UnexpectedStatus { status: 302 }));
        Ok(())
    }

    #[tokio::test]
    async fn an_answer_that_is_not_the_type_is_invalid() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", "/api/2/me")
            .with_body("<html>Not JSON</html>")
            .create_async()
            .await;

        let result = client(&server)?.get::<Value>(&["me"]).await;

        mock.assert_async().await;
        assert_eq!(result, Err(ApiError::InvalidResponse));
        Ok(())
    }

    /// The base URL of a server that answers one request with `answer`, byte
    /// for byte, and closes the connection.
    fn raw_server(answer: String) -> std::io::Result<String> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let base_url = format!("http://{}{API}", listener.local_addr()?);
        std::thread::spawn(move || -> std::io::Result<()> {
            let (mut stream, _) = listener.accept()?;
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte)? > 0 {
                request.push(byte[0]);
            }
            stream.write_all(answer.as_bytes())
        });
        Ok(base_url)
    }

    #[tokio::test]
    async fn a_body_that_breaks_is_a_network_failure() -> TestResult {
        // The start of a good answer, and the connection closes.
        let answer = "HTTP/1.1 200 OK\r\ncontent-length: 100\r\n\r\n{\"id\": 4";
        let client = Connector::with_base_url(&raw_server(answer.to_owned())?)?
            .connect(Secret::new(FAKE_TOKEN))?;

        let result = client.get::<Value>(&["me"]).await;

        assert_eq!(result, Err(ApiError::Network(RequestFailure::Body)));
        Ok(())
    }

    #[tokio::test]
    async fn an_answer_announced_too_large_is_invalid() -> TestResult {
        // Refused by its length alone: the rest of the body never comes.
        let length = MAX_ANSWER_BYTES + 1;
        let answer = format!("HTTP/1.1 200 OK\r\ncontent-length: {length}\r\n\r\n{{}}");
        let client =
            Connector::with_base_url(&raw_server(answer)?)?.connect(Secret::new(FAKE_TOKEN))?;

        let result = client.get::<Value>(&["me"]).await;

        assert_eq!(result, Err(ApiError::InvalidResponse));
        Ok(())
    }

    #[tokio::test]
    async fn an_answer_that_grows_too_large_is_invalid() -> TestResult {
        // In chunks, so nothing announces the length.
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", "/api/2/me")
            .with_chunked_body(|body| {
                body.write_all(b"[1,")?;
                body.write_all(b" 2]")
            })
            .expect(2)
            .create_async()
            .await;
        let client = client(&server)?;
        let answer = || client.send(Method::GET, &["me"], Retry::Idempotent, Ok);

        assert_eq!(read(answer().await?, 6).await, Ok(b"[1, 2]".to_vec()));
        assert_eq!(
            read(answer().await?, 5).await,
            Err(ApiError::InvalidResponse)
        );
        mock.assert_async().await;
        Ok(())
    }

    #[tokio::test]
    async fn an_error_body_that_is_too_large_has_no_message() -> TestResult {
        let body = json!({"error": {"code": 403, "message": "x".repeat(MAX_ERROR_BYTES)}});
        assert_eq!(
            error_for(403, &body.to_string()).await?,
            ApiError::Forbidden {
                message: String::new()
            }
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_refused_connection_is_a_network_failure() -> TestResult {
        // Port 1, which no test binds: a port bound and then closed could go
        // to the mock server of a test running in parallel.
        let address = "127.0.0.1:1";
        let base_url = format!("http://{address}{API}");
        let client = Connector::with_base_url(&base_url)?.connect(Secret::new(FAKE_TOKEN))?;

        let result = client.get::<Value>(&["me"]).await;

        let Err(error) = result else {
            return Err("the request succeeded".into());
        };
        assert!(
            matches!(error, ApiError::Network(RequestFailure::Connect(_))),
            "{error:?}"
        );
        let shown = format!("{error} {error:?}");
        for hidden in [FAKE_TOKEN, base_url.as_str(), address, API] {
            assert!(!shown.contains(hidden), "{shown}");
        }
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_that_never_answers_times_out() -> TestResult {
        // The kernel accepts the connection into the backlog, and nobody
        // ever reads it; the paused clock jumps to the timeout.
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let base_url = format!("http://{}{API}", listener.local_addr()?);
        let client = Connector::with_base_url(&base_url)?.connect(Secret::new(FAKE_TOKEN))?;

        let start = Instant::now();
        // Without the client's own timeout, the test fails instead of
        // hanging.
        let answer = client.get::<Value>(&["me"]);
        let result = tokio::time::timeout(TOTAL_TIMEOUT * 2, answer).await?;

        assert_eq!(result, Err(ApiError::Network(RequestFailure::Timeout)));
        assert_eq!(start.elapsed(), Duration::from_secs(60));
        drop(listener);
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_never_completes_times_out() -> TestResult {
        // The connection includes the TLS handshake, which nobody answers.
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let base_url = format!("https://{}{API}", listener.local_addr()?);
        let client = Connector::with_base_url(&base_url)?.connect(Secret::new(FAKE_TOKEN))?;

        let start = Instant::now();
        let result = client.get::<Value>(&["me"]).await;

        assert_eq!(result, Err(ApiError::Network(RequestFailure::Timeout)));
        assert_eq!(start.elapsed(), Duration::from_secs(15));
        drop(listener);
        Ok(())
    }

    // --- The retries, on a paused clock -------------------------------------

    /// Mocks `count` answers of `GET /me` with `status` and, when given, a
    /// `Retry-After`.
    async fn mock_me(
        server: &mut ServerGuard,
        status: usize,
        retry_after: Option<&str>,
        count: usize,
    ) -> mockito::Mock {
        let mut mock = server.mock("GET", "/api/2/me").with_status(status);
        if let Some(retry_after) = retry_after {
            mock = mock.with_header("retry-after", retry_after);
        }
        mock.with_body("{}").expect(count).create_async().await
    }

    #[tokio::test(start_paused = true)]
    async fn a_429_is_retried_after_a_backoff() -> TestResult {
        let mut server = Server::new_async().await;
        let limited = mock_me(&mut server, 429, None, 1).await;
        let answered = mock_me(&mut server, 200, None, 1).await;

        let start = Instant::now();
        let answer = paused_client(&server)?.get::<Value>(&["me"]).await;

        assert_eq!(start.elapsed(), Duration::from_secs(1));
        limited.assert_async().await;
        answered.assert_async().await;
        assert_eq!(answer?, json!({}));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_429_waits_the_retry_after() -> TestResult {
        let mut server = Server::new_async().await;
        let limited = mock_me(&mut server, 429, Some("7"), 1).await;
        let answered = mock_me(&mut server, 200, None, 1).await;

        let start = Instant::now();
        let answer = paused_client(&server)?.get::<Value>(&["me"]).await;

        assert_eq!(start.elapsed(), Duration::from_secs(7));
        limited.assert_async().await;
        answered.assert_async().await;
        assert_eq!(answer?, json!({}));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_429_stops_at_the_ceiling() -> TestResult {
        let mut server = Server::new_async().await;
        let limited = mock_me(&mut server, 429, None, 4).await;

        let start = Instant::now();
        let result = paused_client(&server)?.get::<Value>(&["me"]).await;

        // 1 s, 2 s and 4 s between the four attempts.
        assert_eq!(start.elapsed(), Duration::from_secs(7));
        limited.assert_async().await;
        assert_eq!(result, Err(ApiError::RateLimited { retry_after: None }));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_429_at_the_ceiling_keeps_the_retry_after() -> TestResult {
        let mut server = Server::new_async().await;
        let limited = mock_me(&mut server, 429, Some("2"), 4).await;

        let start = Instant::now();
        let result = paused_client(&server)?.get::<Value>(&["me"]).await;

        // The header's 2 s twice, then the backoff's 4 s, which is longer.
        assert_eq!(start.elapsed(), Duration::from_secs(8));
        limited.assert_async().await;
        assert_eq!(
            result,
            Err(ApiError::RateLimited {
                retry_after: Some(Duration::from_secs(2))
            })
        );
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_retry_after_of_zero_keeps_the_backoff() -> TestResult {
        let past = "Wed, 21 Oct 2015 07:28:00 GMT";
        for retry_after in ["0", past] {
            let mut server = Server::new_async().await;
            let limited = mock_me(&mut server, 429, Some(retry_after), 4).await;

            let start = Instant::now();
            let result = paused_client(&server)?.get::<Value>(&["me"]).await;

            assert_eq!(start.elapsed(), Duration::from_secs(7), "{retry_after}");
            limited.assert_async().await;
            assert_eq!(
                result,
                Err(ApiError::RateLimited {
                    retry_after: Some(Duration::ZERO)
                })
            );
        }
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_long_retry_after_is_left_to_the_caller() -> TestResult {
        let mut server = Server::new_async().await;
        let limited = mock_me(&mut server, 429, Some("120"), 1).await;

        let start = Instant::now();
        let result = paused_client(&server)?.get::<Value>(&["me"]).await;

        assert_eq!(start.elapsed(), Duration::ZERO);
        limited.assert_async().await;
        assert_eq!(
            result,
            Err(ApiError::RateLimited {
                retry_after: Some(Duration::from_secs(120))
            })
        );
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_5xx_is_retried_after_a_backoff() -> TestResult {
        let mut server = Server::new_async().await;
        let failed = mock_me(&mut server, 503, None, 1).await;
        let answered = mock_me(&mut server, 200, None, 1).await;

        let start = Instant::now();
        let answer = paused_client(&server)?.get::<Value>(&["me"]).await;

        assert_eq!(start.elapsed(), Duration::from_secs(1));
        failed.assert_async().await;
        answered.assert_async().await;
        assert_eq!(answer?, json!({}));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_5xx_waits_the_retry_after() -> TestResult {
        let mut server = Server::new_async().await;
        let failed = mock_me(&mut server, 503, Some("7"), 1).await;
        let answered = mock_me(&mut server, 200, None, 1).await;

        let start = Instant::now();
        let answer = paused_client(&server)?.get::<Value>(&["me"]).await;

        assert_eq!(start.elapsed(), Duration::from_secs(7));
        failed.assert_async().await;
        answered.assert_async().await;
        assert_eq!(answer?, json!({}));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_5xx_leaves_a_long_retry_after_to_the_caller() -> TestResult {
        let mut server = Server::new_async().await;
        let failed = mock_me(&mut server, 503, Some("120"), 1).await;

        let start = Instant::now();
        let result = paused_client(&server)?.get::<Value>(&["me"]).await;

        assert_eq!(start.elapsed(), Duration::ZERO);
        failed.assert_async().await;
        assert_eq!(
            result,
            Err(ApiError::Server {
                status: 503,
                retry_after: Some(Duration::from_secs(120))
            })
        );
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_5xx_stops_at_the_ceiling() -> TestResult {
        let mut server = Server::new_async().await;
        let failed = mock_me(&mut server, 500, None, 4).await;

        let start = Instant::now();
        let result = paused_client(&server)?.get::<Value>(&["me"]).await;

        assert_eq!(start.elapsed(), Duration::from_secs(7));
        failed.assert_async().await;
        assert_eq!(
            result,
            Err(ApiError::Server {
                status: 500,
                retry_after: None
            })
        );
        Ok(())
    }

    /// Sends a `POST /folders`, which creates a folder, on a paused clock.
    async fn create_folder(client: &Client) -> Result<Value, ApiError> {
        client
            .json(
                Method::POST,
                &["folders"],
                Retry::NotIdempotent,
                |request| Ok(request.json(&json!({"title": "Essays"}))),
            )
            .await
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_that_creates_is_not_retried_after_a_5xx() -> TestResult {
        let mut server = Server::new_async().await;
        let failed = server
            .mock("POST", "/api/2/folders")
            .with_status(503)
            .with_header("retry-after", "5")
            .expect(1)
            .create_async()
            .await;

        let start = Instant::now();
        let result = create_folder(&paused_client(&server)?).await;

        assert_eq!(start.elapsed(), Duration::ZERO);
        failed.assert_async().await;
        assert_eq!(
            result,
            Err(ApiError::Server {
                status: 503,
                retry_after: Some(Duration::from_secs(5))
            })
        );
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_that_creates_is_retried_after_a_429() -> TestResult {
        let mut server = Server::new_async().await;
        // Both attempts carry the whole body.
        let limited = server
            .mock("POST", "/api/2/folders")
            .match_body(ESSAYS)
            .with_status(429)
            .expect(1)
            .create_async()
            .await;
        let created = server
            .mock("POST", "/api/2/folders")
            .match_body(ESSAYS)
            .with_body(r#"{"folder_id": 7}"#)
            .expect(1)
            .create_async()
            .await;

        let start = Instant::now();
        let answer = create_folder(&paused_client(&server)?).await;

        assert_eq!(start.elapsed(), Duration::from_secs(1));
        limited.assert_async().await;
        created.assert_async().await;
        assert_eq!(answer?, json!({"folder_id": 7}));
        Ok(())
    }

    #[test]
    fn the_wait_doubles_up_to_the_last_attempt() {
        let limited = StatusCode::TOO_MANY_REQUESTS;
        let waits: Vec<_> = (1..=4)
            .map(|attempt| next_wait(Retry::Idempotent, limited, attempt, None))
            .collect();
        assert_eq!(
            waits,
            [
                Some(Duration::from_secs(1)),
                Some(Duration::from_secs(2)),
                Some(Duration::from_secs(4)),
                None
            ]
        );
    }

    #[test]
    fn only_a_429_and_a_5xx_are_retried() {
        let wait = Some(Duration::from_secs(1));
        for (retry, status, expected) in [
            (Retry::Idempotent, StatusCode::TOO_MANY_REQUESTS, wait),
            (Retry::Idempotent, StatusCode::INTERNAL_SERVER_ERROR, wait),
            (Retry::Idempotent, StatusCode::BAD_GATEWAY, wait),
            (Retry::NotIdempotent, StatusCode::TOO_MANY_REQUESTS, wait),
            (Retry::NotIdempotent, StatusCode::SERVICE_UNAVAILABLE, None),
            (Retry::Idempotent, StatusCode::BAD_REQUEST, None),
            (Retry::Idempotent, StatusCode::UNAUTHORIZED, None),
            (Retry::Idempotent, StatusCode::FORBIDDEN, None),
        ] {
            assert_eq!(
                next_wait(retry, status, 1, None),
                expected,
                "{retry:?} {status}"
            );
        }
    }

    #[test]
    fn the_longer_of_the_retry_after_and_the_backoff_is_waited() {
        let limited = StatusCode::TOO_MANY_REQUESTS;
        let wait = |attempt, seconds| {
            let retry_after = Some(Duration::from_secs(seconds));
            next_wait(Retry::Idempotent, limited, attempt, retry_after)
        };
        assert_eq!(wait(1, 0), Some(Duration::from_secs(1)));
        assert_eq!(wait(3, 2), Some(Duration::from_secs(4)));
        assert_eq!(wait(3, 5), Some(Duration::from_secs(5)));
        assert_eq!(wait(1, 30), Some(Duration::from_secs(30)));
        assert_eq!(wait(1, 31), None);
    }

    #[test]
    fn retry_after_reads_seconds_and_http_dates() -> Result<(), Box<dyn std::error::Error>> {
        let now: Timestamp = "2026-10-21T07:28:00Z".parse()?;
        let read = |value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(RETRY_AFTER, HeaderValue::from_static(value));
            retry_after(&headers, now)
        };
        assert_eq!(read("7"), Some(Duration::from_secs(7)));
        assert_eq!(read(" 7 "), Some(Duration::from_secs(7)));
        assert_eq!(
            read("Wed, 21 Oct 2026 07:28:30 GMT"),
            Some(Duration::from_secs(30))
        );
        assert_eq!(read("Wed, 21 Oct 2026 07:27:00 GMT"), Some(Duration::ZERO));
        // An absurd wait is cut to a day, so that a caller can add it to an
        // instant without overflow.
        let day = Duration::from_hours(24);
        assert_eq!(read("86400"), Some(day));
        assert_eq!(read("86401"), Some(day));
        assert_eq!(read("18446744073709551615"), Some(day));
        assert_eq!(read("99999999999999999999999999"), Some(day));
        assert_eq!(read("Thu, 31 Dec 9998 23:59:59 GMT"), Some(day));
        assert_eq!(read(""), None);
        assert_eq!(read("soon"), None);
        assert_eq!(read("-1"), None);
        assert_eq!(retry_after(&HeaderMap::new(), now), None);
        Ok(())
    }

    // --- The log --------------------------------------------------------------

    #[tokio::test(start_paused = true)]
    async fn the_log_hides_the_token_and_the_url() -> TestResult {
        let log = LogCapture::start();
        let mut server = Server::new_async().await;
        let limited = mock_me(&mut server, 429, Some("1"), 1).await;
        let failed = mock_me(&mut server, 503, None, 1).await;
        let unreadable = server
            .mock("GET", "/api/2/me")
            .with_body(r#"{"id": "https://example.com/private"}"#)
            .expect(1)
            .create_async()
            .await;

        let result = paused_client(&server)?.get::<User>(&["me"]).await;

        limited.assert_async().await;
        failed.assert_async().await;
        unreadable.assert_async().await;
        assert_eq!(result, Err(ApiError::InvalidResponse));
        let log = log.text();
        // Two retries, of a 429 and of a 503, and the unreadable answer were
        // logged...
        let retried = "Instapaper refused or failed the request; sending it again after a wait";
        assert_eq!(log.matches(retried).count(), 2, "{log}");
        assert!(log.contains("status=429"), "{log}");
        assert!(log.contains("status=503"), "{log}");
        assert!(log.contains("category=Data"), "{log}");
        // ...with no token, no URL and none of the body.
        assert_hidden(&log, &server);
        assert!(!log.contains("example.com"), "{log}");
        Ok(())
    }
}
