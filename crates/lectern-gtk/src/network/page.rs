// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The download of an article's web page, for the extraction to read.
//!
//! No error here holds the page's URL or a part of it (host, port, path or
//! query): the errors go to the log, and a URL may carry a token. A reqwest
//! error prints its URL, and its sources sometimes name the host (a TLS
//! certificate issued for another name, say), so only its kind is kept.

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252, X_USER_DEFINED};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, CONTENT_TYPE};
use reqwest::{Client, ClientBuilder, StatusCode};
use std::error::Error as _;
use std::fmt;
use std::io;
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

/// The User-Agent of every page download: some sites refuse a request that
/// has none.
pub const USER_AGENT: &str = concat!(
    "Lectern/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/paivaricardo/lectern)"
);

/// The types a page download accepts: HTML first, as a browser asks.
const ACCEPT_HTML: &str = "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8";

/// How long the connection to a page's server may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a whole page download may take, its body included.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(60);

/// The largest page Lectern downloads: 16 MiB, the limit `article_scraper`
/// set when it downloaded the pages.
pub const MAX_PAGE_BYTES: usize = 16 * 1024 * 1024;

/// How far into a page a `<meta>` charset counts first: the first 1024
/// bytes, where the HTML standard has browsers look for it.
const META_CHARSET_BYTES: usize = 1024;

/// How far into a page that is not valid UTF-8 a later `<meta>` charset
/// still counts, up to the end of the `<head>`: legacy pages (Shift JIS,
/// GBK, KOI8-R) sometimes declare theirs after a long head.
const LATE_META_CHARSET_BYTES: usize = 64 * 1024;

/// The client of every page download, built on first use and shared after.
/// Its connections live on the runtime that opened them, and relm4 runs
/// every command on one runtime.
pub fn client() -> Result<Client, DownloadError> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let client = builder().build().map_err(|_| DownloadError::Setup)?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

/// The settings of the page download client: Lectern's User-Agent, HTML
/// first in `Accept`, reqwest's redirect policy (it follows up to ten) with
/// no `Referer` (reqwest's default sends the whole previous URL, query
/// included, to the next server), and the timeouts above.
pub fn builder() -> ClientBuilder {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static(ACCEPT_HTML));
    Client::builder()
        .user_agent(USER_AGENT)
        .default_headers(headers)
        .referer(false)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
}

/// Downloads the HTML page at `url`, at most `max_bytes` of it, and decodes
/// it to text (see [`decode`]).
pub async fn download(
    client: &Client,
    url: &Url,
    max_bytes: usize,
) -> Result<String, DownloadError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(DownloadError::NotWebAddress);
    }
    let mut response = client
        .get(url.clone())
        .send()
        .await
        .map_err(|error| DownloadError::request(&error))?;

    let status = response.status();
    if !status.is_success() {
        return Err(DownloadError::Status(status));
    }
    let content_type = response.headers().get(CONTENT_TYPE).cloned();
    check_html(content_type.as_ref())?;

    let limit = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    let announced = response.content_length();
    if announced.is_some_and(|announced| announced > limit) {
        return Err(DownloadError::TooLarge {
            limit: max_bytes,
            announced,
        });
    }
    let mut body = Vec::with_capacity(
        announced
            .and_then(|announced| usize::try_from(announced).ok())
            .unwrap_or_default(),
    );
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| DownloadError::request(&error))?
    {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err(DownloadError::TooLarge {
                limit: max_bytes,
                announced: None,
            });
        }
        body.extend_from_slice(&chunk);
    }

    let (text, encoding) = decode(
        &body,
        content_type.as_ref().and_then(|value| value.to_str().ok()),
    );
    tracing::debug!(
        status = status.as_u16(),
        bytes = body.len(),
        encoding = encoding.name(),
        "downloaded the article's page"
    );
    if text.trim().is_empty() {
        return Err(DownloadError::Empty);
    }
    Ok(text)
}

/// Why a page did not download. No variant holds the URL or a part of it.
#[derive(Debug)]
pub enum DownloadError {
    /// The download client could not be built.
    Setup,
    /// The address is not an `http` or `https` one.
    NotWebAddress,
    /// The request failed, before the answer or while its body came.
    Request(RequestFailure),
    /// The server answered with a status other than a success.
    Status(StatusCode),
    /// The page is not HTML; its media type, when it is a well-formed one.
    NotHtml(Option<String>),
    /// The page is larger than `limit` bytes; `announced` is the size its
    /// Content-Length announced, when that showed it before the download.
    TooLarge {
        limit: usize,
        announced: Option<u64>,
    },
    /// The page has no text.
    Empty,
}

impl DownloadError {
    /// A failed request, of which only the kind stays.
    fn request(error: &reqwest::Error) -> Self {
        Self::Request(RequestFailure::of(error))
    }
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Setup => f.write_str("could not set up the download"),
            Self::NotWebAddress => f.write_str("the address is not a web address"),
            Self::Request(failure) => write!(f, "{failure}"),
            Self::Status(status) => match status.canonical_reason() {
                Some(reason) => write!(f, "the server answered {} {reason}", status.as_u16()),
                None => write!(f, "the server answered {}", status.as_u16()),
            },
            Self::NotHtml(Some(media_type)) => {
                write!(f, "the server sent {media_type}, not HTML")
            }
            Self::NotHtml(None) => f.write_str("the server sent a content type that is not HTML"),
            Self::TooLarge {
                limit,
                announced: Some(announced),
            } => write!(
                f,
                "the server announced {announced} bytes, over the limit of {limit}"
            ),
            Self::TooLarge {
                limit,
                announced: None,
            } => write!(f, "the page is larger than the limit of {limit} bytes"),
            Self::Empty => f.write_str("the page is empty"),
        }
    }
}

impl std::error::Error for DownloadError {}

/// How a request failed.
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
    /// The connection or the whole download took too long.
    Timeout,
    /// The server redirected past reqwest's limit.
    Redirects,
    /// The connection broke while the body came.
    Body,
    /// Any other failure.
    Other,
}

impl RequestFailure {
    fn of(error: &reqwest::Error) -> Self {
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
            Self::Body => f.write_str("the connection broke while the page came"),
            Self::Other => f.write_str("the request failed"),
        }
    }
}

/// Checks by its Content-Type that a page is HTML: `text/html` or
/// `application/xhtml+xml`, whatever their parameters.
///
/// A page without a Content-Type, or with a blank one, passes, and the
/// extraction decides: HTTP lets a client guess the type of an untyped page,
/// and some small sites send none. Before Lectern had its own download,
/// `article_scraper` refused such a page.
fn check_html(content_type: Option<&HeaderValue>) -> Result<(), DownloadError> {
    let Some(content_type) = content_type else {
        return Ok(());
    };
    let Ok(content_type) = content_type.to_str() else {
        return Err(DownloadError::NotHtml(None));
    };
    let media_type = content_type
        .split_once(';')
        .map_or(content_type, |(media_type, _)| media_type)
        .trim()
        .to_ascii_lowercase();
    match media_type.as_str() {
        "" | "text/html" | "application/xhtml+xml" => Ok(()),
        other if is_media_type(other) => Err(DownloadError::NotHtml(Some(media_type))),
        _ => Err(DownloadError::NotHtml(None)),
    }
}

/// Whether `text` is a well-formed media type, `type/subtype` (RFC 6838):
/// only such a type goes into an error, not just any text a server sends.
fn is_media_type(text: &str) -> bool {
    let is_name = |name: &str| {
        (1..=127).contains(&name.len())
            && name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "!#$&-^_.+".contains(c))
    };
    text.split_once('/')
        .is_some_and(|(kind, subtype)| is_name(kind) && is_name(subtype))
}

/// Decodes a page to text, and says in which encoding, choosing it as a
/// browser does: a byte order mark wins; then the charset of the
/// Content-Type; then a `<meta>` charset in the first 1024 bytes; then UTF-8
/// when the bytes are valid UTF-8; then a `<meta>` charset later in the
/// `<head>`, within its first 64 KiB; else windows-1252, the web's legacy
/// default. As in reqwest's `Response::text`, a malformed sequence becomes
/// U+FFFD.
fn decode(body: &[u8], content_type: Option<&str>) -> (String, &'static Encoding) {
    let encoding = content_type
        .and_then(header_charset)
        .or_else(|| meta_charset(body, META_CHARSET_BYTES))
        .or_else(|| std::str::from_utf8(body).is_ok().then_some(UTF_8))
        .or_else(|| meta_charset(body, LATE_META_CHARSET_BYTES))
        .unwrap_or(WINDOWS_1252);
    // `decode` looks for a byte order mark first.
    let (text, used, _) = encoding.decode(body);
    (text.into_owned(), used)
}

/// The known encoding that the `charset` parameter of a Content-Type names.
fn header_charset(content_type: &str) -> Option<&'static Encoding> {
    content_type.split(';').skip(1).find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        if name.trim().eq_ignore_ascii_case("charset") {
            Encoding::for_label(value.trim().trim_matches('"').as_bytes())
        } else {
            None
        }
    })
}

/// The known encoding that a `<meta charset>`, or a `<meta http-equiv>` with
/// a `charset=` in its content, names in the first `max_bytes` of `body`,
/// before the end of its `<head>` and outside its comments.
///
/// As in browsers, UTF-16 there means UTF-8 (markup that reads as ASCII is
/// not UTF-16), and x-user-defined means windows-1252.
fn meta_charset(body: &[u8], max_bytes: usize) -> Option<&'static Encoding> {
    let start = body.get(..max_bytes).unwrap_or(body);
    let start = without_comments(&String::from_utf8_lossy(start).to_ascii_lowercase());
    let head = start
        .split_once("</head")
        .map_or(start.as_str(), |(head, _)| head);
    head.split("<meta").skip(1).find_map(|tag| {
        let tag = tag.split_once('>').map_or(tag, |(tag, _)| tag);
        let (_, value) = tag.split_once("charset")?;
        let value = value
            .trim_start()
            .strip_prefix('=')?
            .trim_start()
            .trim_start_matches(['"', '\'']);
        let end = value
            .find(|c: char| matches!(c, '"' | '\'' | ';' | '/') || c.is_ascii_whitespace())
            .unwrap_or(value.len());
        Encoding::for_label(value.get(..end)?.as_bytes()).map(|encoding| {
            if encoding == X_USER_DEFINED {
                WINDOWS_1252
            } else {
                encoding.output_encoding()
            }
        })
    })
}

/// `html` without its comments (`<!-- … -->`); one left open runs to the end.
/// As in the HTML prescan, the `-->` that ends a comment may start two bytes
/// into its `<!--`, so `<!-->` and `<!--->` are whole comments.
fn without_comments(html: &str) -> String {
    let mut kept = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<!--") {
        kept.push_str(rest.get(..start).unwrap_or_default());
        rest = rest
            .get(start + "<!".len()..)
            .and_then(|comment| comment.split_once("-->"))
            .map_or("", |(_, after)| after);
    }
    kept.push_str(rest);
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use mockito::Matcher;

    /// A small page: these tests download it, they do not extract it.
    const PAGE: &str = "<html><body><p>A page</p></body></html>";

    fn test_client() -> Client {
        builder().build().unwrap()
    }

    /// Downloads `path` from `server`, with no more than `max_bytes`, and
    /// checks that the error, if any, holds no part of the URL.
    async fn download_from(
        server: &mockito::Server,
        client: &Client,
        path: &str,
        max_bytes: usize,
    ) -> Result<String, DownloadError> {
        let url = Url::parse(&format!("{}{path}", server.url())).unwrap();
        let result = download(client, &url, max_bytes).await;
        if let Err(error) = &result {
            let address = server.host_with_port();
            for shown in [format!("{error}"), format!("{error:?}")] {
                for hidden in [url.as_str(), address.as_str(), path] {
                    assert!(!shown.contains(hidden), "{shown}");
                }
            }
        }
        result
    }

    #[tokio::test]
    async fn test_download_returns_the_page() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/page")
            .match_header("user-agent", USER_AGENT)
            .match_header("accept", Matcher::Regex("^text/html,".to_string()))
            .with_header("content-type", "text/html; charset=utf-8")
            .with_body(PAGE)
            .create_async()
            .await;

        let page = download_from(&server, &test_client(), "/page", MAX_PAGE_BYTES)
            .await
            .unwrap();

        mock.assert_async().await;
        assert_eq!(page, PAGE);
    }

    #[tokio::test]
    async fn test_download_follows_redirects_without_a_referer() {
        let mut server = mockito::Server::new_async().await;
        let moved = server
            .mock("GET", "/old")
            .with_status(301)
            .with_header("location", "/new")
            .create_async()
            .await;
        let page = server
            .mock("GET", "/new")
            .match_header("referer", Matcher::Missing)
            .with_header("content-type", "text/html")
            .with_body(PAGE)
            .create_async()
            .await;

        let text = download_from(&server, &test_client(), "/old", MAX_PAGE_BYTES)
            .await
            .unwrap();

        moved.assert_async().await;
        page.assert_async().await;
        assert_eq!(text, PAGE);
    }

    #[tokio::test]
    async fn test_download_stops_an_endless_redirect() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/loop")
            .with_status(302)
            .with_header("location", "/loop")
            .expect_at_least(1)
            .create_async()
            .await;

        let error = download_from(&server, &test_client(), "/loop", MAX_PAGE_BYTES)
            .await
            .unwrap_err();

        assert!(
            matches!(error, DownloadError::Request(RequestFailure::Redirects)),
            "{error:?}"
        );
        assert_eq!(error.to_string(), "the server redirected too many times");
    }

    #[tokio::test]
    async fn test_download_names_the_status() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/teapot")
            .with_status(418)
            .with_header("content-type", "text/html")
            .with_body(PAGE)
            .create_async()
            .await;
        let _unknown = server
            .mock("GET", "/unknown")
            .with_status(599)
            .create_async()
            .await;

        let client = test_client();
        let teapot = download_from(&server, &client, "/teapot", MAX_PAGE_BYTES)
            .await
            .unwrap_err();
        let unknown = download_from(&server, &client, "/unknown", MAX_PAGE_BYTES)
            .await
            .unwrap_err();

        assert_eq!(teapot.to_string(), "the server answered 418 I'm a teapot");
        assert_eq!(unknown.to_string(), "the server answered 599");
    }

    #[tokio::test]
    async fn test_download_accepts_a_page_without_a_content_type() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/untyped")
            .with_body(PAGE)
            .create_async()
            .await;

        let page = download_from(&server, &test_client(), "/untyped", MAX_PAGE_BYTES)
            .await
            .unwrap();

        assert_eq!(page, PAGE);
    }

    #[tokio::test]
    async fn test_download_refuses_a_page_announced_too_large() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/large")
            .with_header("content-type", "text/html")
            .with_body("x".repeat(100))
            .create_async()
            .await;

        let error = download_from(&server, &test_client(), "/large", 64)
            .await
            .unwrap_err();

        assert!(
            matches!(
                error,
                DownloadError::TooLarge {
                    limit: 64,
                    announced: Some(100)
                }
            ),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "the server announced 100 bytes, over the limit of 64"
        );
    }

    #[tokio::test]
    async fn test_download_stops_a_page_that_grows_too_large() {
        let mut server = mockito::Server::new_async().await;
        // Chunked: no Content-Length announces the size.
        let _mock = server
            .mock("GET", "/growing")
            .with_header("content-type", "text/html")
            .with_chunked_body(|writer| {
                for _ in 0..10 {
                    writer.write_all(&[b'x'; 20])?;
                }
                Ok(())
            })
            .create_async()
            .await;

        let error = download_from(&server, &test_client(), "/growing", 64)
            .await
            .unwrap_err();

        assert!(
            matches!(
                error,
                DownloadError::TooLarge {
                    limit: 64,
                    announced: None
                }
            ),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "the page is larger than the limit of 64 bytes"
        );
    }

    #[tokio::test]
    async fn test_download_refuses_a_blank_page() {
        let mut server = mockito::Server::new_async().await;
        let _blank = server
            .mock("GET", "/blank")
            .with_header("content-type", "text/html")
            .with_body(" \n\t ")
            .create_async()
            .await;
        let _no_content = server
            .mock("GET", "/no-content")
            .with_status(204)
            .create_async()
            .await;

        let client = test_client();
        for path in ["/blank", "/no-content"] {
            let error = download_from(&server, &client, path, MAX_PAGE_BYTES)
                .await
                .unwrap_err();
            assert!(matches!(error, DownloadError::Empty), "{path}: {error:?}");
        }
    }

    #[tokio::test]
    async fn test_download_gives_up_on_a_slow_server() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/slow")
            .with_header("content-type", "text/html")
            .with_chunked_body(|writer| {
                std::thread::sleep(Duration::from_secs(2));
                writer.write_all(PAGE.as_bytes())
            })
            .create_async()
            .await;

        let client = builder()
            .timeout(Duration::from_millis(200))
            .build()
            .unwrap();
        let error = download_from(&server, &client, "/slow", MAX_PAGE_BYTES)
            .await
            .unwrap_err();

        assert!(
            matches!(error, DownloadError::Request(RequestFailure::Timeout)),
            "{error:?}"
        );
        assert_eq!(error.to_string(), "the server did not answer in time");
    }

    #[tokio::test]
    async fn test_download_says_when_the_connection_is_refused() {
        // A port that was free a moment ago: nothing listens there.
        let address = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let url = Url::parse(&format!("http://{address}/private/page")).unwrap();

        let error = download(&test_client(), &url, MAX_PAGE_BYTES)
            .await
            .unwrap_err();

        assert!(
            matches!(
                error,
                DownloadError::Request(RequestFailure::Connect(Some(
                    io::ErrorKind::ConnectionRefused
                )))
            ),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "could not connect to the server (connection refused)"
        );
        let debug = format!("{error:?}");
        for hidden in [url.as_str(), &address.to_string(), "/private/page"] {
            assert!(!debug.contains(hidden), "{debug}");
        }
    }

    /// Reads what `stream` receives until its peer closes it or goes quiet
    /// for a moment.
    fn drain(stream: &mut std::net::TcpStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
        let mut buffer = [0; 4096];
        while matches!(std::io::Read::read(stream, &mut buffer), Ok(read) if read > 0) {}
    }

    #[tokio::test]
    async fn test_download_says_when_the_secure_connection_fails() {
        // A server that answers a TLS handshake in plain HTTP. It reads all
        // the client sends (the ClientHello, then any alert, until the
        // close): closing with unread data would send a reset instead.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().take(3).flatten() {
                drain(&mut stream);
                let _ = std::io::Write::write_all(
                    &mut stream,
                    b"HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\n\r\n",
                );
                drain(&mut stream);
            }
        });
        let url = Url::parse(&format!("https://{address}/private/page")).unwrap();

        let error = download(&test_client(), &url, MAX_PAGE_BYTES)
            .await
            .unwrap_err();

        assert!(
            matches!(error, DownloadError::Request(RequestFailure::Tls)),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "could not make a secure connection to the server"
        );
        let debug = format!("{error:?}");
        for hidden in [url.as_str(), &address.to_string(), "/private/page"] {
            assert!(!debug.contains(hidden), "{debug}");
        }
    }

    #[tokio::test]
    async fn test_download_refuses_an_address_that_is_not_a_web_one() {
        let url = Url::parse("file:///home/user/private/page.html").unwrap();

        let error = download(&test_client(), &url, MAX_PAGE_BYTES)
            .await
            .unwrap_err();

        assert!(matches!(error, DownloadError::NotWebAddress), "{error:?}");
    }

    #[tokio::test]
    async fn test_download_decodes_the_declared_charset() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/latin1")
            .with_header("content-type", "text/html; charset=ISO-8859-1")
            .with_body(b"<p>Ol\xe1, cora\xe7\xe3o</p>")
            .create_async()
            .await;

        let page = download_from(&server, &test_client(), "/latin1", MAX_PAGE_BYTES)
            .await
            .unwrap();

        assert_eq!(page, "<p>Olá, coração</p>");
    }

    /// A page whose head declares its charset after 1024 bytes of other
    /// markup, `meta` coming before `rest`.
    fn page_with_a_late_meta(filler: usize, meta: &[u8], rest: &[u8]) -> Vec<u8> {
        let mut page = b"<html><head><title>".to_vec();
        page.extend(std::iter::repeat_n(b'x', filler));
        page.extend_from_slice(b"</title>");
        page.extend_from_slice(meta);
        page.extend_from_slice(rest);
        page
    }

    #[test]
    fn test_decode_finds_a_late_meta_charset_in_a_legacy_page() {
        // "日本" in Shift_JIS: not valid UTF-8.
        let japanese = b"<body><p>\x93\xfa\x96\x7b</p></body>";
        let shift_jis = b"<meta charset=\"Shift_JIS\"></head>";

        let (text, encoding) = decode(&page_with_a_late_meta(2000, shift_jis, japanese), None);
        assert_eq!(encoding.name(), "Shift_JIS");
        assert!(text.ends_with("<p>日本</p></body>"), "{text}");

        // After the head, or past the first 64 KiB, it does not count.
        let in_the_body = page_with_a_late_meta(
            2000,
            b"</head>",
            b"<body><meta charset=shift_jis><p>\x93\xfa</p></body>",
        );
        assert_eq!(decode(&in_the_body, None).1.name(), "windows-1252");
        let too_late = page_with_a_late_meta(64 * 1024, shift_jis, japanese);
        assert_eq!(decode(&too_late, None).1.name(), "windows-1252");
    }

    #[test]
    fn test_only_html_passes_the_content_type_check() {
        let check = |value: &str| check_html(Some(&HeaderValue::from_str(value).unwrap()));

        assert!(check_html(None).is_ok());
        assert!(check("").is_ok());
        assert!(check("text/html").is_ok());
        assert!(check("Text/HTML; charset=UTF-8").is_ok());
        assert!(check("application/xhtml+xml").is_ok());

        let not_html = |value: &str| match check(value) {
            Err(DownloadError::NotHtml(media_type)) => media_type,
            other => panic!("{value}: {other:?}"),
        };
        assert_eq!(
            not_html("application/pdf").as_deref(),
            Some("application/pdf")
        );
        assert_eq!(
            not_html("text/plain; charset=utf-8").as_deref(),
            Some("text/plain")
        );
        assert_eq!(not_html("example.com:8080/private"), None);
        assert_eq!(not_html("text/html, text/plain"), None);
        assert_eq!(
            check_html(Some(&HeaderValue::from_bytes(b"text/\xe9").unwrap()))
                .unwrap_err()
                .to_string(),
            "the server sent a content type that is not HTML"
        );
        assert_eq!(
            DownloadError::NotHtml(Some("application/pdf".to_string())).to_string(),
            "the server sent application/pdf, not HTML"
        );
    }

    #[test]
    fn test_decode_follows_the_charset_a_browser_would() {
        let decoded = |body: &[u8], content_type: Option<&str>| {
            let (text, encoding) = decode(body, content_type);
            (text, encoding.name())
        };
        // 0xB1 is "ą" in ISO-8859-2, and "±" in windows-1252, the default.
        let latin2 = (String::from("<p>ą</p>"), "ISO-8859-2");

        // The Content-Type's charset.
        assert_eq!(
            decoded(b"<p>\xb1</p>", Some("text/html; charset=\"ISO-8859-2\"")),
            latin2
        );
        // A <meta charset>, in its two forms.
        assert_eq!(
            decoded(b"<meta charset=\"iso-8859-2\"/><p>\xb1</p>", None),
            (
                String::from("<meta charset=\"iso-8859-2\"/><p>ą</p>"),
                "ISO-8859-2"
            )
        );
        assert_eq!(
            decoded(
                b"<META HTTP-EQUIV=Content-Type CONTENT='text/html; charset=iso-8859-2'>",
                Some("text/html")
            )
            .1,
            "ISO-8859-2"
        );
        // The Content-Type wins over the <meta>.
        assert_eq!(
            decoded(
                "<meta charset=iso-8859-2><p>ą</p>".as_bytes(),
                Some("text/html; charset=utf-8")
            )
            .1,
            "UTF-8"
        );
        // A byte order mark wins over both, and goes.
        assert_eq!(
            decoded(
                b"\xef\xbb\xbf<meta charset=iso-8859-2><p>\xc4\x85</p>",
                Some("text/html; charset=iso-8859-2")
            ),
            (String::from("<meta charset=iso-8859-2><p>ą</p>"), "UTF-8")
        );
        // A <meta> UTF-16 means UTF-8, and x-user-defined windows-1252.
        assert_eq!(decoded(b"<meta charset=utf-16><p>A</p>", None).1, "UTF-8");
        assert_eq!(
            decoded("<meta charset=x-user-defined><p>ą</p>".as_bytes(), None).1,
            "windows-1252"
        );
        // A <meta> in a comment does not count.
        assert_eq!(
            decoded(
                b"<!-- <meta charset=koi8-r> --><meta charset=iso-8859-2><p>\xb1</p>",
                None
            ),
            (
                String::from("<!-- <meta charset=koi8-r> --><meta charset=iso-8859-2><p>ą</p>"),
                "ISO-8859-2"
            )
        );
        // <!--> and <!---> are whole comments.
        for empty in ["<!-->", "<!--->"] {
            let page = [empty.as_bytes(), b"<meta charset=iso-8859-2><p>\xb1</p>"].concat();
            assert_eq!(decoded(&page, None).1, "ISO-8859-2", "{empty}");
        }
        // A <meta> past the first 1024 bytes does not count for valid UTF-8.
        let mut late = vec![b' '; 1024];
        late.extend_from_slice(b"<meta charset=iso-8859-2><p>A</p>");
        assert_eq!(decoded(&late, None).1, "UTF-8");
        // Undeclared: UTF-8 when valid, else windows-1252.
        assert_eq!(decoded("<p>ą</p>".as_bytes(), None).1, "UTF-8");
        assert_eq!(
            decoded(b"<p>\xb1</p>", None),
            (String::from("<p>±</p>"), "windows-1252")
        );
        // An unknown charset is no charset.
        assert_eq!(
            decoded("<p>ą</p>".as_bytes(), Some("text/html; charset=klingon")).1,
            "UTF-8"
        );
    }
}
