// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `lectern://` scheme, interpreted: the address of every thing the page
//! asks for, and the answer, with its headers. Written by TAR-091; the types
//! are TAR-088's, from `plans/TAR-083.md`, part 2 ("The address chosen", "The
//! MIME and headers table for TAR-091") and the arrangement of part 3.
//!
//! No GTK, GLib or WebKit here: a function from an address to bytes. The
//! interface hands the address that WebKit gave it to
//! [`ReaderDoor::resolve`](crate::facade::ReaderDoor::resolve) and puts the
//! answer in the `URISchemeResponse`, on the thread of GTK.

use std::fmt;

use super::fonts::FontFile;
use super::{csp, ReaderError};
use crate::content::images;
use crate::library::types::ItemId;

/// The name of an image of an article in the reader: **the hash of its
/// address**, 64 digits of lower case hexadecimal, which is also the name of
/// its file in the cache of images. The address of the source never goes into
/// the page or into a route: an article that cites an image names it, and the
/// page knows the image by this id alone.
///
/// Made from an address by [`of`](Self::of), or read from a route by
/// [`parse`](Self::parse); never any other text.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageId(String);

impl ImageId {
    /// The id of the image that the text of an article cites at `address`:
    /// the one the cache gives it. `None` when `address` is not an `http` or
    /// `https` one, which no image has.
    pub fn of(address: &str) -> Option<Self> {
        images::id_of(address).map(Self)
    }

    /// The id written as `text`, or `None` when it is not 64 digits of lower
    /// case hexadecimal.
    pub fn parse(text: &str) -> Option<Self> {
        images::is_image(text).then(|| Self(text.to_owned()))
    }

    /// The 64 digits.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ImageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ImageId({})", self.0)
    }
}

/// An address of the reader, understood. The hosts are roles, in lower case:
/// `reader` (the shell, the scripts and the articles: one origin, since the
/// shell must read the article's document), `image` and `fonts`. Everything
/// the generator writes into an article is absolute, never relative (question 9).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Route {
    /// `lectern://reader/article/<id>`: the document of an article, as
    /// [`ReaderDoor::open_article`](crate::facade::ReaderDoor::open_article)
    /// makes it, never `lectern://article/<id>`, which the shell cannot read.
    /// `<id>` is the decimal number of the item.
    Article(ItemId),
    /// `lectern://reader/<path>`: a file of the reader itself, the shell, its
    /// scripts, foliate-js. The path has no `..` and its first name is not
    /// `article`, in any case.
    Asset(String),
    /// `lectern://image/<id>`: an image of an article, by the hash of its
    /// address ([`ImageId`]), which is the name of its file in the cache of
    /// images. The address of the source is not in the route.
    Image(ImageId),
    /// `lectern://fonts/<file>`: a font, by the name of its file, in the folder
    /// of the fonts that ship or in the one of those that were imported
    /// ([`FontFile`] is a checked name). Fonts need no CORS headers (question 5).
    Font(FontFile),
}

impl Route {
    /// The route of an address as WebKit hands it over: the scheme and the host
    /// are compared without case and the fragment is dropped. **Anything that
    /// is not exactly one of the four routes is [`ReaderError::Address`]**:
    /// another scheme or host, a port, a user, a query, an empty segment, a
    /// `..`, a path that no route has, an id that is not a number or does not
    /// fit, an image that is not 64 digits of lower case hexadecimal, a font
    /// that is not a [`FontFile`]. [`ReaderDoor::resolve`] answers a `404` for
    /// each of those: the error is for the callers of this function.
    ///
    /// Written by TAR-088, since three tasks use it.
    ///
    /// [`ReaderDoor::resolve`]: crate::facade::ReaderDoor::resolve
    pub fn parse(address: &str) -> Result<Self, ReaderError> {
        if address.len() > MAX_ADDRESS {
            return Err(ReaderError::Address);
        }
        // The fragment is for the page: it never reaches a route.
        let address = address
            .split_once('#')
            .map_or(address, |(before, _)| before);
        let head = address.get(..SCHEME.len()).ok_or(ReaderError::Address)?;
        if !head.eq_ignore_ascii_case(SCHEME) {
            return Err(ReaderError::Address);
        }
        let (host, path) = address[SCHEME.len()..]
            .split_once('/')
            .ok_or(ReaderError::Address)?;
        let route = match host.to_ascii_lowercase().as_str() {
            "reader" => match path.strip_prefix("article/") {
                Some(id) => article_id(id).map(Self::Article),
                None => is_asset_path(path).then(|| Self::Asset(path.to_owned())),
            },
            "image" => ImageId::parse(path).map(Self::Image),
            "fonts" => FontFile::new(path).map(Self::Font),
            _ => None,
        };
        route.ok_or(ReaderError::Address)
    }

    /// The address of the route, the other way: absolute, the host in lower
    /// case. The generator writes every address of an article with it, and
    /// `parse(route.address()?)` is `route`, so a route that no address gives
    /// back is [`ReaderError::Address`]: an id below zero, a path that is not
    /// one of [`Route::Asset`] (or that would read as an article). Written by
    /// TAR-088.
    pub fn address(&self) -> Result<String, ReaderError> {
        match self {
            Self::Article(ItemId(id)) if *id >= 0 => Ok(format!("{SCHEME}reader/article/{id}")),
            Self::Asset(path) if is_asset_path(path) => Ok(format!("{SCHEME}reader/{path}")),
            Self::Image(id) => Ok(format!("{SCHEME}image/{}", id.as_str())),
            Self::Font(file) => Ok(format!("{SCHEME}fonts/{}", file.as_str())),
            Self::Article(_) | Self::Asset(_) => Err(ReaderError::Address),
        }
    }
}

/// The scheme of the reader, with its two slashes.
const SCHEME: &str = "lectern://";

/// The most characters an address has: nothing the page asks for is longer, and
/// no work is done on what is.
const MAX_ADDRESS: usize = 2_048;

/// The most characters the path of a file of the reader has.
const MAX_ASSET_PATH: usize = 1_024;

/// The most characters a name in a path has (a file name of any file system).
const MAX_NAME: usize = 255;

/// The id of an article in `lectern://reader/article/<id>`: a decimal number
/// that fits, with no sign, no space and no leading zero, so that an article
/// has one address.
fn article_id(text: &str) -> Option<ItemId> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let canonical = text == "0" || !text.starts_with('0');
    if !(digits && canonical) {
        return None;
    }
    text.parse().ok().map(ItemId)
}

/// Whether `path` is the path of a file of the reader, which is a name that no
/// folder holds a way out of: names of letters, digits, `.`, `-` and `_`, each
/// not empty, not beginning with a dot (so no `.` and no `..`, and no hidden
/// file), joined by one slash. **Nothing is decoded**: a `%` is not in the
/// alphabet. The first name is not `article`, in any case, which has its own
/// route: `Article/5` is neither the article 5 nor a file.
pub(super) fn is_asset_path(path: &str) -> bool {
    let name = |name: &str| {
        !name.is_empty()
            && name.len() <= MAX_NAME
            && !name.starts_with('.')
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    };
    path.len() <= MAX_ASSET_PATH
        && path.split('/').all(name)
        && !path
            .split('/')
            .next()
            .is_some_and(|first| first.eq_ignore_ascii_case("article"))
}

/// An answer, as the interface gives it to WebKit: the status, the type in
/// `mime` (the interface sets it both as the content type and as a
/// `Content-Type` header, equal), the other headers and the body.
#[derive(Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    /// `text/html; charset=utf-8`, `text/javascript`, `image/png`, `font/woff2`.
    pub mime: String,
    /// The headers that the table of question 7 asks for, as pairs, without
    /// `Content-Type`.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

// The body is an article or an image: its length says enough.
impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("mime", &self.mime)
            .field("bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}

/// What a source gave for a route: the type of what it found and its bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Found {
    pub mime: String,
    pub body: Vec<u8>,
}

impl fmt::Debug for Found {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Found")
            .field("mime", &self.mime)
            .field("bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}

/// The largest body that an answer carries: the cache keeps an image up to
/// 20 MiB, and a page or a script is far smaller.
pub const MAX_BODY: usize = 32 * 1024 * 1024;

/// An answer that says only its status: `text/plain`, no body, and `nosniff`,
/// as every answer has it. The page learns what happened from the status; a
/// script, a style sheet or a module that gets one errors, and an image that
/// gets one shows nothing (question 7).
pub fn bare(status: u16) -> Response {
    Response {
        status,
        mime: "text/plain".to_owned(),
        headers: csp::bare_headers(),
        body: Vec::new(),
    }
}

/// The answer for `route`: `found` with the headers of what it is (see
/// [`csp`]), or, when `None`, a `404` of `text/plain` with no body (a script, a
/// style sheet or a module answered `404` errors; an image keeps a valid body,
/// so none is sent: question 7). What the table of types does not have for
/// the route is a `403`, and a body over [`MAX_BODY`] a `413`: the page is
/// told, and nothing is served as what it is not. Written by TAR-091.
pub fn answer(route: &Route, found: Option<Found>) -> Result<Response, ReaderError> {
    let Some(found) = found else {
        return Ok(bare(404));
    };
    let Some(kind) = csp::kind(route, &found.mime) else {
        return Ok(bare(403));
    };
    if found.body.len() > MAX_BODY {
        return Ok(bare(413));
    }
    Ok(Response {
        status: 200,
        mime: found.mime,
        headers: csp::headers_of(kind),
        body: found.body,
    })
}

#[cfg(test)]
pub(crate) mod hostile {
    /// Every address that the wall must refuse, the hostile ones of the page:
    /// `..` in every spelling, separators and NULs, another host, a port, a user,
    /// empty segments, queries, bad escapes and bytes that are not text, ids that
    /// are not numbers, and what is not the reader's at all.
    pub(crate) const HOSTILE: [&str; 216] = [
        "lectern://reader/..",
        "lectern://reader/../shell.html",
        "lectern://reader/vendor/../../etc/passwd",
        "lectern://reader/vendor/..",
        "lectern://reader/.",
        "lectern://reader/./shell.html",
        "lectern://reader/vendor/./view.js",
        "lectern://reader/.hidden",
        "lectern://reader/vendor/.git/config",
        "lectern://reader/...",
        "lectern://fonts/..",
        "lectern://fonts/.",
        "lectern://image/..",
        "lectern://reader/%2e%2e/etc/passwd",
        "lectern://reader/%2E%2E/etc/passwd",
        "lectern://reader/.%2e/etc/passwd",
        "lectern://reader/%2e./etc/passwd",
        "lectern://reader/%2e%2e%2fetc%2fpasswd",
        "lectern://reader/%2e%2e%5cetc",
        "lectern://fonts/%2e%2e",
        "lectern://fonts/%2e%2e%2fsecret.ttf",
        "lectern://image/%2e%2e",
        "lectern://reader/%252e%252e/etc/passwd",
        "lectern://reader/%252e%252e%252fetc",
        "lectern://reader/%252E%252E",
        "lectern://fonts/%252e%252e",
        "lectern://fonts/%252e%252e%252fsecret.ttf",
        "lectern://image/%252e%252e",
        "lectern://reader/%25252e%25252e",
        "lectern://reader/vendor%2fview.js",
        "lectern://reader/vendor%2Fview.js",
        "lectern://reader/vendor%5cview.js",
        "lectern://reader/vendor%5Cview.js",
        "lectern://reader/vendor\\view.js",
        "lectern://reader/..\\..\\etc",
        "lectern://reader/\\\\host\\share",
        "lectern://reader/C:\\x",
        "lectern://fonts/a%2fb.ttf",
        "lectern://fonts/a%5cb.ttf",
        "lectern://fonts/a\\b.ttf",
        "lectern://image/http%3A%2F%2Fa.test%5Cb.png",
        "lectern://reader/article%2f5",
        "lectern://reader/article%5c5",
        "lectern://reader/shell.html\0",
        "lectern://reader/shell\0.html",
        "lectern://reader/shell.html%00",
        "lectern://reader/shell%00.html",
        "lectern://reader/shell.html%00.png",
        "lectern://reader/%00",
        "lectern://reader/shell.html\n",
        "lectern://reader/shell.html\r\nX-Evil: 1",
        "lectern://reader/shell%0d%0a.html",
        "lectern://reader/shell\t.html",
        "lectern://reader/shell\u{7f}.html",
        "lectern://reader/shell\u{85}.html",
        "lectern://reader/a b",
        "lectern://reader/a%20b",
        "lectern://reader/a%0ab",
        "lectern://fonts/a%00.ttf",
        "lectern://fonts/a%0A.ttf",
        "lectern://fonts/a\0.ttf",
        "lectern://image/http%3A%2F%2Fa.test%2F%00",
        "lectern://image/http%3A%2F%2Fa.test%2F%0A",
        "lectern://image/http%3A%2F%2Fa.test%2Fa%20b",
        "lectern://image/http%3A%2F%2Fa.test%2Fa\0b",
        "lectern://image/http%3A%2F%2Fa.test%2Fa%09b",
        "",
        " ",
        "reader/shell.html",
        "/shell.html",
        "http://reader/shell.html",
        "https://example.test/",
        "file:///etc/passwd",
        "data:text/html,<script>1</script>",
        "javascript:alert(1)",
        "blob:lectern://reader/1",
        "about:blank",
        "lectern:reader/shell.html",
        "lectern:/reader/shell.html",
        "lectern:",
        "lectern",
        "lecternx://reader/shell.html",
        "xlectern://reader/shell.html",
        " lectern://reader/shell.html",
        "lectern//reader/shell.html",
        "lectern://evil/shell.html",
        "lectern://article/5",
        "lectern://articles/5",
        "lectern://reader.evil/shell.html",
        "lectern://readerx/shell.html",
        "lectern://xreader/shell.html",
        "lectern://re%61der/shell.html",
        "lectern://reader%2eevil/shell.html",
        "lectern://reader./shell.html",
        "lectern://images/a",
        "lectern://font/a.ttf",
        "lectern://a.reader/shell.html",
        "lectern://reader/../../evil/shell.html",
        "lectern://reader:80/shell.html",
        "lectern://reader:/shell.html",
        "lectern://reader:0/shell.html",
        "lectern://image:80/http%3A%2F%2Fa.test%2Fb.png",
        "lectern://fonts:1/a.ttf",
        "lectern://[::1]/shell.html",
        "lectern://[::1]:80/shell.html",
        "lectern://user@reader/shell.html",
        "lectern://user:secret@reader/shell.html",
        "lectern://@reader/shell.html",
        "lectern://reader@evil/shell.html",
        "lectern://evil@reader@reader/shell.html",
        "lectern://reader%40evil/shell.html",
        "lectern:///shell.html",
        "lectern:////shell.html",
        "lectern://",
        "lectern:///",
        "lectern://evil",
        "lectern://evil/",
        "lectern://reader/a//b",
        "lectern://reader//shell.html",
        "lectern://reader///",
        "lectern://reader/vendor/",
        "lectern://reader/vendor//",
        "lectern://reader/article//5",
        "lectern://reader/article/5/",
        "lectern://fonts/a.ttf/",
        "lectern://fonts//a.ttf",
        "lectern://image//http%3A%2F%2Fa.test%2Fb.png",
        "lectern://reader/shell.html?x=1",
        "lectern://reader/shell.html?",
        "lectern://reader?shell.html",
        "lectern://reader/article/5?x=1",
        "lectern://image/http%3A%2F%2Fa.test%2Fb.png?x=1",
        "lectern://reader/shell.html;x",
        "lectern://reader/shell:html",
        "lectern://reader/shell.html@x",
        "lectern://reader/sh*ll.html",
        "lectern://reader/\"shell\".html",
        "lectern://reader/<shell>.html",
        "lectern://reader/ação.html",
        "lectern://reader/shell.html\u{202e}",
        "lectern://reader/shell.html/\u{200b}",
        "lectern://fonts/ação.ttf",
        "lectern://reader/Article/5",
        "lectern://reader/ARTICLE/5",
        "lectern://reader/article/5/vendor",
        "lectern://reader/%61rticle/5",
        "lectern://fonts/%",
        "lectern://fonts/a%",
        "lectern://fonts/a%4",
        "lectern://fonts/a%zz.ttf",
        "lectern://fonts/a%-1.ttf",
        "lectern://fonts/a%+1.ttf",
        "lectern://fonts/a% 1.ttf",
        "lectern://reader/%",
        "lectern://reader/shell.h%74ml",
        "lectern://reader/%73hell.html",
        "lectern://fonts/%FF.ttf",
        "lectern://fonts/%ff.ttf",
        "lectern://fonts/a%C3.ttf",
        "lectern://fonts/a%C3%28.ttf",
        "lectern://fonts/%80.ttf",
        "lectern://fonts/%E2%82.ttf",
        "lectern://fonts/%ED%A0%80.ttf",
        "lectern://fonts/%C0%AF.ttf",
        "lectern://image/%FF",
        "lectern://image/http%3A%2F%2Fa.test%2F%FF",
        "lectern://image/http%3A%2F%2Fa.test%2F%C3",
        "lectern://fonts/100%25.ttf",
        "lectern://fonts/%2525.ttf",
        "lectern://fonts/%41%2541.ttf",
        "lectern://reader/article",
        "lectern://reader/article/abc",
        "lectern://reader/article/1a",
        "lectern://reader/article/a1",
        "lectern://reader/article/-1",
        "lectern://reader/article/+1",
        "lectern://reader/article/1.5",
        "lectern://reader/article/1e3",
        "lectern://reader/article/0x10",
        "lectern://reader/article/007",
        "lectern://reader/article/00",
        "lectern://reader/article/١٢",
        "lectern://reader/article/9223372036854775808",
        "lectern://reader/article/18446744073709551616",
        "lectern://reader/article/99999999999999999999999999999999999999999",
        "lectern://reader/article/null",
        "lectern://reader/article/NaN",
        "lectern://reader/article/shell.html",
        "lectern://reader/article/1/2",
        "lectern://reader/article/%31",
        "lectern://reader/article/1%00",
        "lectern://reader/article/%2d1",
        "lectern://reader/article/1%2f2",
        "lectern://image/",
        "lectern://image",
        "lectern://image/a",
        "lectern://image/not%20an%20address",
        "lectern://image/file%3A%2F%2F%2Fetc%2Fpasswd",
        "lectern://image/ftp%3A%2F%2Fa.test%2Fb.png",
        "lectern://image/javascript%3Aalert(1)",
        "lectern://image/data%3Aimage%2Fpng%3Bbase64%2CAAAA",
        "lectern://image/lectern%3A%2F%2Freader%2Fshell.html",
        "lectern://image/blob%3Ahttp%3A%2F%2Fa.test%2F1",
        "lectern://image/http%3A",
        "lectern://image/http%3A%2F%2F",
        "lectern://image/%2Fetc%2Fpasswd",
        "lectern://image/%2E%2E%2F%2E%2E%2Fetc%2Fpasswd",
        "lectern://image/http%3A%2F%2Fa.test/b.png",
        "lectern://image/http://a.test/b.png",
        "lectern://image/a/b",
        "lectern://image/http%253A%252F%252Fa.test%252Fb.png",
        "lectern://reader",
        "lectern://reader/",
        "lectern://fonts",
        "lectern://fonts/",
        "LECTERN://READER",
    ];
}

#[cfg(test)]
mod tests {
    use super::hostile::HOSTILE;
    use super::*;
    use crate::library::types::ItemId;

    /// The answer for something found of this type, with these bytes.
    fn ask(route: &Route, mime: &str, body: &[u8]) -> Response {
        let found = Found {
            mime: mime.to_owned(),
            body: body.to_vec(),
        };
        answer(route, Some(found)).expect("an answer")
    }

    fn count(headers: &[(String, String)], name: &str) -> usize {
        headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .count()
    }

    fn article() -> Route {
        Route::Article(ItemId(1))
    }

    fn asset(name: &str) -> Route {
        Route::Asset(name.to_owned())
    }

    #[test]
    fn the_ceiling_of_a_body_is_the_one_of_the_brief() {
        assert_eq!(MAX_BODY, 32 * 1024 * 1024);
    }

    #[test]
    fn a_bare_answer_says_its_status_and_nothing_else() {
        for status in [403, 404, 413, 500] {
            let got = bare(status);
            assert_eq!(got.status, status);
            assert_eq!(got.mime, "text/plain");
            assert!(got.body.is_empty());
            assert_eq!(got.headers, csp::bare_headers());
        }
    }

    #[test]
    fn a_missing_thing_is_a_404_of_plain_text_with_no_body() {
        for route in [article(), asset("a.js")] {
            let got = answer(&route, None).expect("an answer");
            assert_eq!(got.status, 404);
            assert_eq!(got.mime, "text/plain");
            assert!(got.body.is_empty());
            assert_eq!(got.headers, csp::bare_headers());
        }
    }

    #[test]
    fn what_is_found_is_a_200_with_its_own_type_and_the_headers_of_its_kind() {
        let page = ask(&article(), csp::HTML, b"<p>a");
        assert_eq!(page.status, 200);
        assert_eq!(page.mime, csp::HTML);
        assert_eq!(page.body, b"<p>a");
        assert_eq!(page.headers, csp::headers_of(csp::Kind::Article));
        assert_eq!(count(&page.headers, "Content-Security-Policy"), 1);
        assert_eq!(count(&page.headers, "X-Content-Type-Options"), 1);
        // The type is in the field of the answer and in no header: the
        // interface puts it in twice, equal.
        assert_eq!(count(&page.headers, "Content-Type"), 0);

        let shell = ask(&asset("shell.html"), csp::HTML, b"<p>");
        assert_eq!(shell.headers, csp::headers_of(csp::Kind::Shell));

        let svg = ask(&asset("a.svg"), csp::SVG, b"<svg/>");
        assert_eq!(svg.headers, csp::headers_of(csp::Kind::Inert));

        let script = ask(&asset("a.js"), csp::JAVASCRIPT, b"1");
        assert_eq!(
            (script.status, script.mime.as_str()),
            (200, "text/javascript")
        );
        assert_eq!(script.headers, csp::headers_of(csp::Kind::Inert));
    }

    #[test]
    fn a_type_that_the_table_lacks_for_the_route_is_a_403_with_no_body() {
        for (route, mime) in [
            (asset("a.txt"), "text/plain"),
            (asset("a.js"), "application/javascript"),
            (asset("a.js"), "text/javascript; charset=utf-8"),
            (asset("a.html"), "text/html"),
            (article(), "text/javascript"),
            (article(), "text/html"),
            (article(), csp::SVG),
            (asset("a"), ""),
        ] {
            let got = ask(&route, mime, b"x");
            assert_eq!(got.status, 403, "{route:?} as {mime:?}");
            assert_eq!(got.mime, "text/plain");
            assert!(got.body.is_empty());
            assert_eq!(got.headers, csp::bare_headers());
        }
    }

    #[test]
    fn a_body_over_the_ceiling_is_a_413_and_one_at_the_ceiling_is_not() {
        let route = asset("a.js");
        let at = vec![0_u8; MAX_BODY];
        let ok = ask(&route, csp::JAVASCRIPT, &at);
        assert_eq!(ok.status, 200);
        assert_eq!(ok.body.len(), MAX_BODY);
        let over = vec![0_u8; MAX_BODY + 1];
        let big = ask(&route, csp::JAVASCRIPT, &over);
        assert_eq!(big.status, 413);
        assert!(big.body.is_empty());
        assert_eq!(big.mime, "text/plain");
        assert_eq!(big.headers, csp::bare_headers());
        // The page of an article has the same ceiling.
        let page = ask(&article(), csp::HTML, &over);
        assert_eq!(page.status, 413);
        // A type that is refused is refused first, whatever the size.
        let refused = ask(&route, "text/plain", &over);
        assert_eq!(refused.status, 403);
    }

    #[test]
    fn an_empty_body_is_served_as_it_is() {
        let got = ask(&asset("a.css"), csp::CSS, b"");
        assert_eq!(got.status, 200);
        assert!(got.body.is_empty());
    }

    #[test]
    fn the_debug_of_an_answer_and_of_what_was_found_holds_no_bytes() {
        let secret = b"SECRET-BODY";
        let response = ask(&asset("a.json"), csp::JSON, secret);
        let text = format!(
            "{response:?} {:?}",
            Found {
                mime: "x".to_owned(),
                body: secret.to_vec()
            }
        );
        assert!(!text.contains("SECRET"), "{text}");
        assert!(text.contains("11"), "{text}");
    }

    #[test]
    fn the_parse_refuses_every_hostile_address_of_the_wall() {
        let through: Vec<String> = HOSTILE
            .iter()
            .filter_map(|address| {
                Route::parse(address)
                    .ok()
                    .map(|route| format!("{address:?} gave {route:?}"))
            })
            .collect();
        assert_eq!(through, Vec::<String>::new());
    }

    #[test]
    fn the_parse_accepts_the_good_addresses_in_any_case_of_scheme_and_host() {
        let hash = "0123456789abcdef".repeat(4);
        let good = [
            ("lectern://reader/article/42", Route::Article(ItemId(42))),
            ("LECTERN://Reader/article/7#top", Route::Article(ItemId(7))),
            ("lectern://reader/article/0", Route::Article(ItemId(0))),
            (
                "lectern://reader/article/9223372036854775807",
                Route::Article(ItemId(i64::MAX)),
            ),
            (
                "lectern://reader/shell.html",
                Route::Asset("shell.html".to_owned()),
            ),
            (
                "lectern://READER/shell.html#a#b",
                Route::Asset("shell.html".to_owned()),
            ),
            (
                "lectern://reader/vendor/foliate-js/view.js",
                Route::Asset("vendor/foliate-js/view.js".to_owned()),
            ),
            (
                "lectern://reader/Shell.html",
                Route::Asset("Shell.html".to_owned()),
            ),
        ];
        for (address, route) in good {
            assert_eq!(Route::parse(address), Ok(route), "{address}");
        }
        let image = format!("lectern://Image/{hash}");
        assert_eq!(
            Route::parse(&image),
            Ok(Route::Image(ImageId::parse(&hash).expect("an id")))
        );
        let wrong = [
            format!("lectern://image/{}", &hash[1..]),
            format!("lectern://image/{hash}0"),
            format!("lectern://image/{}", hash.to_uppercase()),
            format!("lectern://image/{}g", &hash[1..]),
            format!("lectern://image/{hash}/"),
            format!("lectern://image/{hash}.png"),
            format!("lectern://image/{hash}?x"),
            format!("lectern://image/%2e%2e/{hash}"),
            format!("lectern://image/{}%30", &hash[2..]),
            "lectern://image/http%3A%2F%2Fa.test%2Fb.png".to_owned(),
        ];
        for address in wrong {
            assert_eq!(
                Route::parse(&address),
                Err(ReaderError::Address),
                "{address}"
            );
        }
    }
}
