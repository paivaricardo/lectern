// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The download of an article's page, for [`extract`](super::extract) to
//! read. Brought from `lectern-gtk`'s `network/page.rs` (TAR-035) with its
//! tests, by TAR-041.
//!
//! A [`Page`] is what the server sent, and the address it came from in the
//! end. Nothing else is asked for: no script runs, and what the page would
//! load (another page of the article, a frame, an image) does not come.
//!
//! Nothing checks where an address leads: as in a browser, it can be this
//! computer or the local network, and so can a redirect from the web.

use std::fmt;

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252, X_USER_DEFINED};
use reqwest::header::{HeaderMap, CONTENT_ENCODING, CONTENT_TYPE};
use reqwest::{Client, ClientBuilder};
use url::Url;

use super::{download, ContentError};

/// The types a page download accepts: HTML first, as a browser asks.
const ACCEPT_HTML: &str = "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8";

/// The largest page Lectern downloads: 16 MiB (TAR-035's value). Of 156 real
/// pages the largest had 1.9 MB, but a page can carry its images and the data
/// of its scripts inside it, megabytes around a short article. How much of it
/// is read, `extract.rs` says.
const MAX_PAGE_BYTES: usize = 16 * 1024 * 1024;

/// How far into a page a `<meta>` charset counts first: the first 1024
/// bytes, where the HTML standard has browsers look for it.
const META_CHARSET_BYTES: usize = 1024;

/// How far into a page that is not valid UTF-8 a later `<meta>` charset
/// still counts, up to the end of the `<head>`: legacy pages (Shift JIS,
/// GBK, KOI8-R) sometimes declare theirs after a long head.
const LATE_META_CHARSET_BYTES: usize = 64 * 1024;

/// Downloads pages.
///
/// Cheap to clone: every clone has the same HTTP client, whose connections it
/// reuses. Build one and clone it.
#[derive(Clone)]
pub struct Fetcher {
    http: Client,
}

/// A page as the server sent it.
#[derive(Clone)]
pub struct Page {
    body: Vec<u8>,
    /// The Content-Type, for the charset it may name.
    content_type: Option<String>,
    address: Url,
}

// The settings of the client and the address say where the user reads, and
// the page what.
impl fmt::Debug for Fetcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fetcher").finish_non_exhaustive()
    }
}

impl fmt::Debug for Page {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Page")
            .field("bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}

impl Fetcher {
    /// This blocks for some milliseconds: the HTTP client reads the system's
    /// certificates.
    pub fn new() -> Result<Self, ContentError> {
        Self::with_http(download::builder(ACCEPT_HTML))
    }

    /// Downloads with the HTTP client that `http` builds.
    fn with_http(http: ClientBuilder) -> Result<Self, ContentError> {
        Ok(Self {
            http: http.build().map_err(|_| ContentError::Setup)?,
        })
    }

    /// Downloads the page at `address`.
    ///
    /// It makes one request, which takes 60 s at most, and follows up to ten
    /// redirects: there is no second try after a 429 or a 5xx. Dropping the
    /// future stops it. It needs a tokio runtime with I/O and time on.
    ///
    /// A page is HTML by its Content-Type, or has none. One that the server
    /// compresses, when the request asks it not to, is refused. An answer
    /// that gives no length and is cut by a closed connection looks like one
    /// that ended, and what came of it is the page.
    ///
    /// # When to try again
    ///
    /// **Never** after an error that is for good:
    ///
    /// - [`ContentError::NotWebAddress`];
    /// - [`ContentError::TooLarge`]: over 16 MiB;
    /// - [`ContentError::Status`] with a 404 or a 410.
    ///
    /// **A few times, on different days**, and then never, after one that is
    /// most often for good, but may be of the moment:
    ///
    /// - [`ContentError::NotHtml`]: a PDF or an image, say, with its type, or
    ///   a page that came compressed, with none;
    /// - [`ContentError::Status`] with any other 4xx, such as the 403 of a
    ///   site that refuses Lectern for now, or the 407 of a proxy.
    ///
    /// **Again**, after the others, waiting longer after each try, since a
    /// site that is gone for ever also looks like this:
    ///
    /// - [`ContentError::Request`], and [`ContentError::Status`] with anything
    ///   but a 4xx, or with a 408, a 425 or a 429, which ask for a later try.
    ///
    /// A page that comes is not yet an article: the login page of a hotel's
    /// Wi-Fi comes as well as any other. What [`extract`](super::extract)
    /// answers about it counts too.
    pub async fn fetch(&self, address: &str) -> Result<Page, ContentError> {
        self.fetch_up_to(MAX_PAGE_BYTES, address).await
    }

    /// Downloads the page at `address`, of at most `limit` bytes.
    async fn fetch_up_to(&self, limit: usize, address: &str) -> Result<Page, ContentError> {
        let url = Url::parse(address)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .ok_or(ContentError::NotWebAddress)?;
        let response = download::get(&self.http, url).await?;
        check_type(response.headers())?;
        let content_type = response.headers().get(CONTENT_TYPE);
        let content_type = content_type
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let address = without_secrets(response.url().clone());
        let body = download::body(response, limit).await?;
        tracing::debug!(bytes = body.len(), "downloaded a page");
        Ok(Page {
            body,
            content_type,
            address,
        })
    }
}

impl Page {
    /// Where the page came from, after the redirects: always `http` or
    /// `https`, and without the user and the password that the address may
    /// have had.
    pub fn address(&self) -> &Url {
        &self.address
    }

    /// The page as text (see [`decode`]). It only computes, some milliseconds
    /// for the largest page.
    pub fn html(&self) -> String {
        let (html, encoding) = decode(&self.body, self.content_type.as_deref());
        tracing::debug!(encoding = encoding.name(), "decoded a page");
        html
    }
}

/// `url` without its user and its password, which would go into every
/// relative link of the page.
pub(super) fn without_secrets(mut url: Url) -> Url {
    // Neither fails for a URL with a host, as every `http` one is.
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url
}

/// Checks by its headers that an answer is HTML and can be read: `text/html`
/// or `application/xhtml+xml`, whatever their parameters, and not compressed.
///
/// A page without a Content-Type, or with a blank one, passes, and the
/// extraction decides: HTTP lets a client guess the type of an untyped page,
/// and some small sites send none.
fn check_type(headers: &HeaderMap) -> Result<(), ContentError> {
    let is_plain = headers.get_all(CONTENT_ENCODING).iter().all(|encoding| {
        let encoding = encoding.as_bytes().trim_ascii();
        encoding.is_empty() || encoding.eq_ignore_ascii_case(b"identity")
    });
    if !is_plain {
        return Err(ContentError::NotHtml(None));
    }
    match download::declared_type(headers) {
        Some(html) if matches!(&*html, "text/html" | "application/xhtml+xml") => Ok(()),
        None if headers.get(CONTENT_TYPE).is_none_or(|value| {
            let mut parts = value.as_bytes().split(|byte| *byte == b';');
            parts.next().unwrap_or_default().trim_ascii().is_empty()
        }) =>
        {
            Ok(())
        }
        other => Err(ContentError::NotHtml(other)),
    }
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
    use std::error::Error;
    use std::io;
    use std::time::Duration;

    use mockito::{Matcher, Server};
    use reqwest::header::HeaderValue;

    use super::*;
    use crate::net::{RequestFailure, USER_AGENT};

    type TestResult = Result<(), Box<dyn Error>>;

    /// A small page: these tests download it, they do not extract it.
    const PAGE: &str = "<html><body><p>A page</p></body></html>";

    /// Where the test servers have the page. No error may show it.
    const PATH: &str = "/private/page?token=abc123";

    /// Checks that `shown` has no part of `address`.
    fn assert_private(shown: &str, address: &str) {
        let url = Url::parse(address).unwrap();
        let port = url.port().unwrap().to_string();
        for hidden in ["127.0.0.1", "http:", "private", "token", "abc123", &port] {
            assert!(!shown.contains(hidden), "{hidden:?} is in {shown}");
        }
    }

    /// Downloads the page at `address`, which must fail with an error that
    /// shows nothing private, and returns the error.
    async fn error_from(fetcher: &Fetcher, address: &str) -> ContentError {
        let error = fetcher.fetch_up_to(64, address).await.unwrap_err();
        assert_private(&format!("{error} {error:?}"), address);
        error
    }

    #[tokio::test]
    async fn a_page_is_downloaded_and_decoded() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", PATH)
            .match_header("user-agent", USER_AGENT)
            .match_header("accept", Matcher::Regex("^text/html,".to_owned()))
            .match_header("accept-encoding", "identity")
            .match_header("cookie", Matcher::Missing)
            .with_header("content-type", "text/html; charset=windows-1251")
            .with_body(b"<p>\xcf\xf0\xe8\xe2\xe5\xf2</p>")
            .create_async()
            .await;
        let address = format!("{}{PATH}", server.url());

        let page = Fetcher::new()?.fetch(&address).await?;

        mock.assert_async().await;
        assert_eq!(page.html(), "<p>Привет</p>");
        assert_eq!(page.address().as_str(), address);
        Ok(())
    }

    /// The links of a page are relative to where it is in the end, and none
    /// may carry a password, the user's or the one a redirect names.
    #[tokio::test]
    async fn the_address_is_the_last_one_and_has_no_secret() -> TestResult {
        let mut server = Server::new_async().await;
        let host = server.host_with_port();
        let moved = server
            .mock("GET", "/old")
            .match_header("authorization", "Basic dXNlcjpzZWNyZXQ=")
            .with_status(301)
            .with_header("location", &format!("http://a:b@{host}/blog/new"))
            .create_async()
            .await;
        let page = server
            .mock("GET", "/blog/new")
            .match_header("referer", Matcher::Missing)
            .with_header("content-type", "text/html")
            .with_body(PAGE)
            .create_async()
            .await;

        let old = format!("http://user:secret@{host}/old");
        let redirected = Fetcher::new()?.fetch(&old).await?;

        moved.assert_async().await;
        page.assert_async().await;
        let last = format!("http://{host}/blog/new");
        assert_eq!(redirected.address().as_str(), last);
        Ok(())
    }

    /// The user and the password of the address go to the host that was asked,
    /// and to no other that it redirects to.
    #[tokio::test]
    async fn a_password_does_not_follow_a_redirect_to_another_host() -> TestResult {
        let mut other = Server::new_async().await;
        let mut server = Server::new_async().await;
        let moved = server
            .mock("GET", "/old")
            .match_header("authorization", "Basic dXNlcjpzZWNyZXQ=")
            .with_status(302)
            .with_header(
                "location",
                &format!("http://{}/new", other.host_with_port()),
            )
            .create_async()
            .await;
        let page = other
            .mock("GET", "/new")
            .match_header("authorization", Matcher::Missing)
            .with_header("content-type", "text/html")
            .with_body(PAGE)
            .create_async()
            .await;

        let old = format!("http://user:secret@{}/old", server.host_with_port());
        let page_got = Fetcher::new()?.fetch(&old).await?;

        moved.assert_async().await;
        page.assert_async().await;
        assert!(!page_got.address().as_str().contains("secret"));
        Ok(())
    }

    #[tokio::test]
    async fn an_endless_redirect_is_an_error() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PATH)
            .with_status(302)
            .with_header("location", PATH)
            .expect_at_least(1)
            .create_async()
            .await;

        let error = error_from(&Fetcher::new()?, &format!("{}{PATH}", server.url())).await;

        assert_eq!(error, ContentError::Request(RequestFailure::Redirects));
        assert_eq!(error.to_string(), "the server redirected too many times");
        Ok(())
    }

    /// An error page is HTML too, and a 206 is only a part of the page.
    #[tokio::test]
    async fn a_status_other_than_a_whole_success_is_an_error() -> TestResult {
        for status in [206, 304, 403, 404, 418, 500, 599] {
            let mut server = Server::new_async().await;
            server
                .mock("GET", PATH)
                .with_status(status.into())
                .with_header("content-type", "text/html")
                .with_body(PAGE)
                .create_async()
                .await;

            let error = error_from(&Fetcher::new()?, &format!("{}{PATH}", server.url())).await;

            assert_eq!(error, ContentError::Status(status));
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_page_without_a_type_is_downloaded() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PATH)
            .with_body(PAGE)
            .create_async()
            .await;

        let address = format!("{}{PATH}", server.url());
        let page = Fetcher::new()?.fetch(&address).await?;

        assert_eq!(page.html(), PAGE);
        Ok(())
    }

    /// Read as text, it would be garbage.
    #[tokio::test]
    async fn a_compressed_page_is_refused() -> TestResult {
        for encoding in ["gzip", "br", "identity, gzip"] {
            let mut server = Server::new_async().await;
            server
                .mock("GET", PATH)
                .with_header("content-type", "text/html")
                .with_header("content-encoding", encoding)
                .with_body(b"\x1f\x8b\x08\0\0\0\0\0\0\x03 and the rest")
                .create_async()
                .await;

            let error = error_from(&Fetcher::new()?, &format!("{}{PATH}", server.url())).await;

            assert_eq!(error, ContentError::NotHtml(None), "{encoding}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_page_announced_too_large_is_refused() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PATH)
            .with_body("x".repeat(65))
            .create_async()
            .await;

        let error = error_from(&Fetcher::new()?, &format!("{}{PATH}", server.url())).await;

        let announced = Some(65);
        assert_eq!(
            error,
            ContentError::TooLarge {
                limit: 64,
                announced
            }
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_page_that_grows_too_large_is_refused() -> TestResult {
        for (bytes, fits) in [(64, true), (65, false)] {
            let mut server = Server::new_async().await;
            // Chunked: no Content-Length announces the size.
            server
                .mock("GET", PATH)
                .with_chunked_body(move |writer| {
                    (0..bytes).try_for_each(|_| writer.write_all(b"x"))
                })
                .create_async()
                .await;
            let address = format!("{}{PATH}", server.url());

            let result = Fetcher::new()?.fetch_up_to(64, &address).await;

            let announced = None;
            let limit = 64;
            match result {
                Ok(page) => assert!(fits && page.body.len() == bytes),
                Err(error) => {
                    assert!(!fits);
                    assert_eq!(error, ContentError::TooLarge { limit, announced });
                }
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn the_largest_page_has_sixteen_mebibytes() -> TestResult {
        for (bytes, fits) in [(16 << 20, true), ((16 << 20) + 1, false)] {
            let mut server = Server::new_async().await;
            server
                .mock("GET", PATH)
                .with_body("x".repeat(bytes))
                .create_async()
                .await;

            let address = format!("{}{PATH}", server.url());
            let page = Fetcher::new()?.fetch(&address).await;

            assert_eq!(page.is_ok(), fits, "{bytes}");
        }
        Ok(())
    }

    // --- How a request fails --------------------------------------------------

    #[tokio::test]
    async fn a_slow_server_times_out() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PATH)
            .with_chunked_body(|writer| {
                std::thread::sleep(Duration::from_secs(2));
                writer.write_all(PAGE.as_bytes())
            })
            .create_async()
            .await;
        let http = download::builder(ACCEPT_HTML).timeout(Duration::from_millis(200));
        let fetcher = Fetcher::with_http(http)?;

        let error = error_from(&fetcher, &format!("{}{PATH}", server.url())).await;

        assert_eq!(error, ContentError::Request(RequestFailure::Timeout));
        assert_eq!(error.to_string(), "the server did not answer in time");
        Ok(())
    }

    #[tokio::test]
    async fn a_refused_connection_says_so() -> TestResult {
        // Port 1, which no test binds: a port bound and then closed could go
        // to the server of a test running in parallel.
        let error = error_from(&Fetcher::new()?, &format!("http://127.0.0.1:1{PATH}")).await;

        let refused = RequestFailure::Connect(Some(io::ErrorKind::ConnectionRefused));
        assert_eq!(error, ContentError::Request(refused));
        assert_eq!(
            error.to_string(),
            "could not connect to the server (connection refused)"
        );
        Ok(())
    }

    /// Reads what `stream` receives until its peer closes it or goes quiet
    /// for a moment.
    fn drain(stream: &mut std::net::TcpStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
        let mut buffer = [0; 4096];
        while matches!(std::io::Read::read(stream, &mut buffer), Ok(read) if read > 0) {}
    }

    #[tokio::test]
    async fn a_secure_connection_that_fails_says_so() -> TestResult {
        // A server that answers a TLS handshake in plain HTTP. It reads all
        // the client sends (the ClientHello, then any alert, until the
        // close): closing with unread data would send a reset instead.
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let host = listener.local_addr()?;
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

        let error = error_from(&Fetcher::new()?, &format!("https://{host}{PATH}")).await;

        assert_eq!(error, ContentError::Request(RequestFailure::Tls));
        assert_eq!(
            error.to_string(),
            "could not make a secure connection to the server"
        );
        Ok(())
    }

    #[tokio::test]
    async fn only_a_web_address_is_downloaded() -> TestResult {
        for address in [
            "file:///home/user/private/page.html",
            "data:text/html,<p>a</p>",
            "ftp://127.0.0.1/page",
            "example.org/page",
            "",
        ] {
            let error = Fetcher::new()?.fetch(address).await.unwrap_err();
            assert_eq!(error, ContentError::NotWebAddress, "{address}");
        }
        Ok(())
    }

    /// A page says what the user reads, and its address where.
    #[tokio::test]
    async fn debug_shows_neither_the_page_nor_its_address() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PATH)
            .with_body(PAGE)
            .create_async()
            .await;
        let address = format!("{}{PATH}", server.url());
        let fetcher = Fetcher::new()?;

        let page = fetcher.fetch(&address).await?;

        let shown = format!("{fetcher:?} {page:?}");
        assert_private(&shown, &address);
        assert!(shown.contains("39") && !shown.contains("A page"), "{shown}");
        Ok(())
    }

    // --- The type and the charset ---------------------------------------------

    #[test]
    fn only_html_passes_the_check_of_the_type() {
        let check = |value: &[u8]| {
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_bytes(value).unwrap());
            check_type(&headers)
        };

        assert_eq!(check_type(&HeaderMap::new()), Ok(()));
        for html in [
            "",
            " ; charset=utf-8",
            "text/html",
            "Text/HTML; charset=UTF-8",
            "application/xhtml+xml",
        ] {
            assert_eq!(check(html.as_bytes()), Ok(()), "{html}");
        }
        let not_html = |named: &str| Err(ContentError::NotHtml(Some(named.to_owned())));
        assert_eq!(check(b"application/pdf"), not_html("application/pdf"));
        assert_eq!(check(b"text/plain; charset=utf-8"), not_html("text/plain"));
        // Not a media type: the error does not repeat it.
        for other in [
            &b"example.com:8080/private"[..],
            b"text/html, text/plain",
            b"text/\xe9",
        ] {
            assert_eq!(check(other), Err(ContentError::NotHtml(None)));
        }
    }

    #[test]
    fn identity_is_no_compression() {
        for encoding in ["identity", " Identity ", ""] {
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_ENCODING, HeaderValue::from_static(encoding));
            assert_eq!(check_type(&headers), Ok(()), "{encoding}");
        }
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
    fn a_late_meta_charset_counts_in_a_legacy_page() {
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
    fn the_charset_is_the_one_a_browser_would_choose() {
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
