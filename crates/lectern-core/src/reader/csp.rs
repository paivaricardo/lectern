// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The headers of an answer, by what it is. Written by TAR-091, from the
//! final table of `plans/TAR-083.md` (part 3) and the table of part 2: one
//! function sets them all, so that a missing header is a missing line in one
//! place, with a test.
//!
//! In short: the document of an article carries the narrow policy (`default-src
//! 'none'; img-src lectern://image/; font-src lectern://fonts/; base-uri
//! 'none'; form-action 'none'`, with no `sandbox`) and `nosniff`; the shell
//! carries its own policy; everything that is not a page (an SVG, a script, a
//! style sheet, an image, a font, an error) carries `Content-Security-Policy:
//! sandbox; default-src 'none'`; every answer carries `nosniff`;
//! `Cross-Origin-Resource-Policy` is never used, since it is not enforced.
//!
//! The table of types is closed and is here too: a type that is not in it, or
//! that the kind of route does not take, has no kind, and so no headers: it is
//! refused, never guessed.

use super::scheme::Route;
use super::ReaderError;

/// The policy of the document of an article: no script, no style, no network;
/// images only of the cache and fonts only of the folder of fonts, never
/// `lectern:` whole, which would reach every route of `lectern://reader/`.
/// No `sandbox`: it breaks the events of the frame (`plans/TAR-083.md`, Q4).
pub const ARTICLE_POLICY: &str = "default-src 'none'; img-src lectern://image/; \
     font-src lectern://fonts/; base-uri 'none'; form-action 'none'";

/// The policy of the shell page: scripts only of the two folders that have
/// scripts (`js/`, the shell's own modules, and `vendor/foliate-js/`), frames
/// only of the documents of the articles. A script is never taken from another
/// file of the reader, an article's page, an image or a font, even when it
/// could be given the address of one.
///
/// **Styles and `connect-src`, only of `lectern://reader/css/`:** an article
/// may load no style sheet at all (its own policy has no `style-src`), so the
/// shell loads the sheets that are installed with the app and gives them to the
/// article's document (`adoptedStyleSheets`, built in the frame's realm). It
/// reads them with `fetch`, hence the `connect-src`, and the folder is the
/// whole of what it may fetch: not an article, not an image, not another file
/// of the reader. `'unsafe-inline'` stays for the styles of the shell itself,
/// as the proof's table has it, and for no other directive.
pub const SHELL_POLICY: &str =
    "default-src 'none'; script-src lectern://reader/js/ lectern://reader/vendor/foliate-js/; \
     style-src lectern://reader/css/ 'unsafe-inline'; connect-src lectern://reader/css/; \
     frame-src lectern://reader/article/; base-uri 'none'; form-action 'none'";

/// The policy of everything that is not a page: opened as a document, a bare
/// SVG runs its script and makes connections; with this it does neither, and
/// no other answer (a script, an image, a font, an error) is a page that
/// can be made to run.
pub const INERT_POLICY: &str = "sandbox; default-src 'none'";

/// The type of a page of HTML, the shell and the articles.
pub const HTML: &str = "text/html; charset=utf-8";
pub const JAVASCRIPT: &str = "text/javascript";
pub const CSS: &str = "text/css";
pub const JSON: &str = "application/json";
pub const SVG: &str = "image/svg+xml";
pub const PNG: &str = "image/png";
pub const JPEG: &str = "image/jpeg";
pub const GIF: &str = "image/gif";
pub const WEBP: &str = "image/webp";
pub const AVIF: &str = "image/avif";
pub const JXL: &str = "image/jxl";
pub const BMP: &str = "image/bmp";
pub const ICO: &str = "image/x-icon";
pub const WOFF2: &str = "font/woff2";
pub const WOFF: &str = "font/woff";
pub const TTF: &str = "font/ttf";
pub const OTF: &str = "font/otf";

/// What an answer is, for the headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The shell page.
    Shell,
    /// The document of an article.
    Article,
    /// Everything that is not a page: a script, a style sheet, a data file, an
    /// image (an SVG, which opened as a document is a page that runs, too), a
    /// font. It is never a document, so a policy that sandboxes it and allows
    /// it nothing costs it nothing.
    Inert,
}

/// What an answer of `mime` for `route` is, or `None` when the table does not
/// have it: the types are compared as written, with no case and no
/// parameters, since a type that is guessed is one that is run.
pub fn kind(route: &Route, mime: &str) -> Option<Kind> {
    let file = matches!(route, Route::Asset(_));
    let picture = matches!(route, Route::Asset(_) | Route::Image(_));
    let font = matches!(route, Route::Asset(_) | Route::Font(_));
    match mime {
        HTML => match route {
            Route::Article(_) => Some(Kind::Article),
            Route::Asset(_) => Some(Kind::Shell),
            Route::Image(_) | Route::Font(_) => None,
        },
        JAVASCRIPT | CSS | JSON if file => Some(Kind::Inert),
        SVG | PNG | JPEG | GIF | WEBP | AVIF | JXL | BMP | ICO if picture => Some(Kind::Inert),
        WOFF2 | WOFF | TTF | OTF if font => Some(Kind::Inert),
        _ => None,
    }
}

/// The headers of every answer, an error too.
fn nosniff() -> (String, String) {
    ("X-Content-Type-Options".to_owned(), "nosniff".to_owned())
}

fn policy(text: &str) -> (String, String) {
    ("Content-Security-Policy".to_owned(), text.to_owned())
}

/// The headers of an answer of this kind, as pairs, without `Content-Type`.
pub fn headers_of(kind: Kind) -> Vec<(String, String)> {
    match kind {
        Kind::Article => vec![policy(ARTICLE_POLICY), nosniff()],
        Kind::Shell => vec![policy(SHELL_POLICY), nosniff()],
        Kind::Inert => bare_headers(),
    }
}

/// The headers of an answer for `route` whose body has the type `mime`, as
/// pairs, without `Content-Type`. A type that the table does not have for that
/// route is [`ReaderError::Address`]: nothing is served as what it is not.
pub fn headers(route: &Route, mime: &str) -> Result<Vec<(String, String)>, ReaderError> {
    kind(route, mime)
        .map(headers_of)
        .ok_or(ReaderError::Address)
}

/// The headers of an answer that is not a page, and of a refusal: `nosniff`
/// and the policy that sandboxes and allows nothing.
pub fn bare_headers() -> Vec<(String, String)> {
    vec![policy(INERT_POLICY), nosniff()]
}

/// What the tests of the files of this task share: how a browser reads a
/// policy, to ask it whether an address may load.
#[cfg(test)]
pub(crate) mod probe {
    pub const FETCH: [&str; 14] = [
        "script-src",
        "script-src-elem",
        "script-src-attr",
        "style-src",
        "style-src-elem",
        "style-src-attr",
        "img-src",
        "font-src",
        "connect-src",
        "frame-src",
        "child-src",
        "object-src",
        "media-src",
        "worker-src",
    ];

    /// Every address that a page could ask for, as a hostile article would.
    pub const URLS: [&str; 19] = [
        "http://example.test/a.png",
        "https://example.test/a.png",
        "HTTPS://EXAMPLE.TEST/a.png",
        "//example.test/a.png",
        "ftp://example.test/a",
        "ws://example.test/",
        "wss://example.test/",
        "http://127.0.0.1:1/",
        "http://[::1]/",
        "data:image/png;base64,AAAA",
        "blob:lectern://reader/1",
        "file:///etc/passwd",
        "about:blank",
        "javascript:alert(1)",
        "lectern://evil/x",
        "lectern://reader.evil/x",
        "lectern://image.evil/x",
        "lectern:///x",
        "lectern://fonts:80/x",
    ];

    /// The directives of a policy, by name, each with its sources.
    pub fn directives(policy: &str) -> Vec<(String, Vec<String>)> {
        policy
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| {
                let mut words = part.split_whitespace().map(str::to_owned);
                let name = words.next().expect("a name");
                (name, words.collect())
            })
            .collect()
    }

    /// The directives that a browser looks at, in order, for `name`: its own,
    /// then those it falls back to, and last `default-src`.
    fn fallback(name: &str) -> Vec<&str> {
        let mut chain = vec![name];
        match name {
            "script-src-elem" | "script-src-attr" => chain.push("script-src"),
            "style-src-elem" | "style-src-attr" => chain.push("style-src"),
            "worker-src" => chain.extend(["child-src", "script-src"]),
            "frame-src" => chain.push("child-src"),
            _ => {}
        }
        chain.push("default-src");
        chain
    }

    /// Whether the policy lets the page load `url` for the directive `name`
    /// (a fetch directive), as a browser reads it: the first of the directive
    /// and of those it falls back to that the policy has (`script-src-elem`
    /// to `script-src`, `frame-src` to `child-src`, and last `default-src`), and
    /// no directive at all lets everything through.
    pub fn allows(policy: &str, name: &str, url: &str) -> bool {
        let all = directives(policy);
        let Some((_, sources)) = fallback(name)
            .into_iter()
            .find_map(|own| all.iter().find(|(known, _)| known == own))
        else {
            return true;
        };
        sources.iter().any(|source| matches_source(source, url))
    }

    /// The parts of an address that a source is compared with: the scheme, the
    /// host, the port (`None` when it is not written) and the path.
    struct Parts<'a> {
        scheme: String,
        host: String,
        port: Option<&'a str>,
        path: &'a str,
    }

    /// Reads `text` as `scheme://host:port/path`, or as the host and path of a
    /// source that has no scheme (`scheme` is then empty), or `None` for an
    /// address that has no host (`data:`, `about:`, `javascript:`).
    fn parts(text: &str) -> Option<Parts<'_>> {
        let (scheme, rest) = match text.split_once("://") {
            Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
            None if text.starts_with("//") => (String::new(), &text[2..]),
            // `data:image/png`, `about:blank`, `javascript:alert(1)`: a
            // scheme and no host. `host:8080` is a host and a port.
            None => match text.split_once(':') {
                Some((_, after))
                    if !after.is_empty()
                        && !after.split('/').next().is_some_and(|port| {
                            port.chars().all(|c| c.is_ascii_digit() || c == '*')
                        }) =>
                {
                    return None;
                }
                _ => (String::new(), text),
            },
        };
        let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
        let (host, port) = if authority.starts_with('[') {
            // An address of IPv6: the host is everything up to the bracket.
            match authority.find(']') {
                Some(end) => (&authority[..=end], authority[end + 1..].strip_prefix(':')),
                None => (authority, None),
            }
        } else {
            match authority.rsplit_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            }
        };
        Some(Parts {
            scheme,
            host: host.to_ascii_lowercase(),
            port,
            path,
        })
    }

    /// The port that a scheme has when none is written.
    fn default_port(scheme: &str) -> Option<&'static str> {
        match scheme {
            "http" | "ws" => Some("80"),
            "https" | "wss" => Some("443"),
            "ftp" => Some("21"),
            _ => None,
        }
    }

    /// Whether one source of a directive lets `url` through, as a browser reads
    /// it: a keyword (`'none'`, `'unsafe-inline'`) lets no address, except
    /// `'self'`, taken here as every address of the page's own scheme; `*` lets
    /// every address that has a host; `scheme:` the addresses of that scheme;
    /// and a host source the host (with `*.` for a sub-domain), the port (none
    /// written is the scheme's own, `*` is any) and the path (one that ends in
    /// `/` is a prefix, none written is any, another is exact).
    fn matches_source(source: &str, url: &str) -> bool {
        let lower = source.to_ascii_lowercase();
        if lower == "'self'" {
            return url.to_ascii_lowercase().starts_with("lectern:");
        }
        if source.starts_with('\'') {
            return false;
        }
        if source == "*" {
            // The network schemes and the page's own, and never `data:`,
            // `blob:` or `file:`.
            return parts(url).is_some_and(|url| {
                matches!(
                    url.scheme.as_str(),
                    "http" | "https" | "ws" | "wss" | "ftp" | "lectern" | ""
                ) && !url.host.is_empty()
            });
        }
        if let Some(scheme) = lower
            .strip_suffix(':')
            .filter(|scheme| !scheme.contains('/'))
        {
            return url
                .to_ascii_lowercase()
                .strip_prefix(scheme)
                .is_some_and(|rest| rest.starts_with(':'));
        }
        let (Some(source), Some(url)) = (parts(source), parts(url)) else {
            return false;
        };
        // An address with no scheme (`//host/a`) takes the page's, which is
        // not the source's: it is compared as the source reads it.
        let scheme_ok =
            source.scheme.is_empty() && !url.scheme.is_empty() || source.scheme == url.scheme;
        let host_ok = match source.host.strip_prefix("*.") {
            Some(tail) => url.host.ends_with(&format!(".{tail}")),
            None => source.host == url.host,
        };
        let url_port = url.port.or(default_port(&url.scheme));
        let port_ok = match source.port {
            Some("*") => true,
            Some(port) => url_port == Some(port),
            None => url_port == default_port(&url.scheme),
        };
        let path_ok = if source.path.is_empty() {
            true
        } else if source.path.ends_with('/') {
            url.path.starts_with(source.path)
        } else {
            url.path == source.path
        };
        scheme_ok && host_ok && port_ok && path_ok
    }
}

#[cfg(test)]
mod tests {
    use super::probe::{allows, directives, FETCH, URLS};
    use super::*;
    use crate::library::types::ItemId;
    use crate::reader::fonts::FontFile;
    use crate::reader::scheme::ImageId;

    /// A family of routes, to ask the table about it by a sample.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Class {
        Article,
        Asset,
        Image,
        Font,
    }

    fn sample(class: Class) -> Route {
        match class {
            Class::Article => Route::Article(ItemId(7)),
            Class::Asset => Route::Asset("a.js".to_owned()),
            Class::Image => Route::Image(ImageId::of("https://a.test/b.png").expect("an id")),
            Class::Font => {
                Route::Font(FontFile::new(&format!("{}.woff2", "a".repeat(64))).expect("a font"))
            }
        }
    }

    fn kind_of(class: Class, mime: &str) -> Option<Kind> {
        kind(&sample(class), mime)
    }

    fn article() -> Route {
        Route::Article(ItemId(7))
    }

    fn asset() -> Route {
        Route::Asset("shell.html".to_owned())
    }

    fn header<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
        headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
            .collect()
    }

    #[test]
    fn the_texts_of_the_three_policies_are_the_ones_that_the_proof_approved() {
        assert_eq!(
            ARTICLE_POLICY,
            "default-src 'none'; img-src lectern://image/; font-src lectern://fonts/; \
             base-uri 'none'; form-action 'none'"
        );
        assert_eq!(
            SHELL_POLICY,
            "default-src 'none'; script-src lectern://reader/js/ lectern://reader/vendor/foliate-js/; \
             style-src lectern://reader/css/ 'unsafe-inline'; connect-src lectern://reader/css/; \
             frame-src lectern://reader/article/; base-uri 'none'; form-action 'none'"
        );
        assert_eq!(INERT_POLICY, "sandbox; default-src 'none'");
    }

    #[test]
    fn the_policy_of_an_article_lets_through_images_and_fonts_of_the_two_hosts_only() {
        for name in FETCH {
            for url in URLS {
                assert!(
                    !allows(ARTICLE_POLICY, name, url),
                    "{name} lets {url} through"
                );
            }
        }
        // What it does let through, and for which directive alone.
        assert!(allows(
            ARTICLE_POLICY,
            "img-src",
            &format!("lectern://image/{}", "a".repeat(64))
        ));
        assert!(allows(
            ARTICLE_POLICY,
            "font-src",
            "lectern://fonts/a.woff2"
        ));
        for name in FETCH {
            for url in [
                "lectern://reader/shell.html",
                "lectern://reader/article/7",
                "lectern://reader/vendor/foliate-js/view.js",
                "lectern://image/aa",
                "lectern://fonts/a.woff2",
            ] {
                let image = name == "img-src" && url.starts_with("lectern://image/");
                let font = name == "font-src" && url.starts_with("lectern://fonts/");
                assert_eq!(
                    allows(ARTICLE_POLICY, name, url),
                    image || font,
                    "{name} and {url}"
                );
            }
        }
    }

    #[test]
    fn the_article_policy_has_no_script_no_style_no_frame_and_no_unsafe_keyword() {
        let all = directives(ARTICLE_POLICY);
        let names: Vec<&str> = all.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "default-src",
                "img-src",
                "font-src",
                "base-uri",
                "form-action"
            ]
        );
        assert!(!ARTICLE_POLICY.contains("unsafe"));
        assert!(!ARTICLE_POLICY.contains("sandbox"));
        assert!(!ARTICLE_POLICY.contains('*'));
        assert!(!ARTICLE_POLICY.contains("lectern: "));
        assert!(!ARTICLE_POLICY.contains("lectern:;"));
        for (name, sources) in &all {
            match name.as_str() {
                "default-src" | "base-uri" | "form-action" => assert_eq!(sources, &["'none'"]),
                "img-src" => assert_eq!(sources, &["lectern://image/"]),
                "font-src" => assert_eq!(sources, &["lectern://fonts/"]),
                other => panic!("{other}"),
            }
        }
        // No `<meta>` copy of it is made: the header is the one policy.
        assert!(!ARTICLE_POLICY.contains('<'));
    }

    #[test]
    fn the_shell_policy_lets_scripts_of_two_folders_and_frames_of_the_articles_and_nothing_else() {
        for name in FETCH {
            for url in URLS {
                assert!(
                    !allows(SHELL_POLICY, name, url),
                    "{name} lets {url} through"
                );
            }
        }
        let frame = "lectern://reader/article/7";
        let sheet = "lectern://reader/css/reader.css";
        let scripts = [
            "lectern://reader/js/shell.js",
            "lectern://reader/js/deep/er/a.js",
            "lectern://reader/vendor/foliate-js/view.js",
            "lectern://reader/vendor/foliate-js/a/b.js",
        ];
        for name in FETCH {
            for url in scripts.iter().copied().chain([
                frame,
                sheet,
                "lectern://reader/css",
                "lectern://reader/css.js",
                "lectern://reader/js",
                "lectern://reader/jsx/a.js",
                "lectern://reader/vendor/foliate-js",
                "lectern://reader/vendor/foliate-jsx/a.js",
                "lectern://reader/vendor/other/a.js",
                "lectern://reader/a.js",
                "lectern://reader/",
                "lectern://reader/shell.html",
                "lectern://image/aa",
                "lectern://fonts/a.woff2",
            ]) {
                let expected = ([
                    "script-src",
                    "script-src-elem",
                    "script-src-attr",
                    "worker-src",
                ]
                .contains(&name)
                    && scripts.contains(&url))
                    || (name == "frame-src" && url == frame)
                    || ([
                        "style-src",
                        "style-src-elem",
                        "style-src-attr",
                        "connect-src",
                    ]
                    .contains(&name)
                        && url == sheet);
                assert_eq!(
                    allows(SHELL_POLICY, name, url),
                    expected,
                    "{name} and {url}"
                );
            }
        }
        // `child-src` has no line, so it is the `default-src`: nothing.
        assert!(!allows(SHELL_POLICY, "child-src", frame));
    }

    /// Each of these opens an address, as a browser reads it: the reader must
    /// say so, or a test that says "nothing passes" proves nothing.
    const OPENS: &[(&str, &str, &str)] = &[
        (
            "default-src 'none'; img-src *",
            "img-src",
            "https://evil.test/a.png",
        ),
        (
            "default-src 'none'; img-src https:",
            "img-src",
            "https://evil.test/a.png",
        ),
        (
            "default-src 'none'; img-src HTTPS:",
            "img-src",
            "https://evil.test/a.png",
        ),
        (
            "default-src 'none'; img-src lectern:",
            "img-src",
            "lectern://reader/shell.html",
        ),
        (
            "default-src 'none'; img-src data:",
            "img-src",
            "data:image/png;base64,AAAA",
        ),
        (
            "default-src 'none'; img-src blob:",
            "img-src",
            "blob:lectern://reader/1",
        ),
        (
            "default-src 'none'; connect-src http://127.0.0.1:*",
            "connect-src",
            "http://127.0.0.1:1/",
        ),
        (
            "default-src 'none'; connect-src http://[::1]:*",
            "connect-src",
            "http://[::1]:7/",
        ),
        (
            "default-src 'none'; connect-src http://[::1]",
            "connect-src",
            "http://[::1]/",
        ),
        (
            "default-src 'none'; img-src https://example.test",
            "img-src",
            "https://example.test/a.png",
        ),
        (
            "default-src 'none'; img-src https://example.test:443",
            "img-src",
            "https://example.test/a.png",
        ),
        (
            "default-src 'none'; img-src https://example.test",
            "img-src",
            "https://example.test:443/a.png",
        ),
        (
            "default-src 'none'; img-src https://*.example.test",
            "img-src",
            "https://a.example.test/a.png",
        ),
        (
            "default-src 'none'; img-src example.test",
            "img-src",
            "https://example.test/a.png",
        ),
        (
            "default-src 'none'; img-src https://example.test/a/",
            "img-src",
            "https://example.test/a/b.png",
        ),
        (
            "default-src 'none'; img-src https://example.test/a.png",
            "img-src",
            "https://example.test/a.png",
        ),
        (
            "default-src 'none'; script-src lectern://reader/",
            "script-src-elem",
            "lectern://reader/a.js",
        ),
        (
            "default-src 'none'; script-src lectern://reader/",
            "script-src-attr",
            "lectern://reader/a.js",
        ),
        (
            "default-src 'none'; style-src lectern://reader/",
            "style-src-elem",
            "lectern://reader/a.css",
        ),
        (
            "default-src 'none'; script-src lectern://reader/",
            "worker-src",
            "lectern://reader/a.js",
        ),
        (
            "default-src 'none'; child-src lectern://reader/",
            "frame-src",
            "lectern://reader/a.html",
        ),
        (
            "default-src *; img-src 'none'",
            "connect-src",
            "https://example.test/a.png",
        ),
        ("default-src 'self'", "img-src", "lectern://reader/a.png"),
        (
            "img-src 'none'",
            "connect-src",
            "https://example.test/a.png",
        ),
        ("", "img-src", "https://example.test/a.png"),
    ];

    /// And each of these stays closed.
    const CLOSED: &[(&str, &str, &str)] = &[
        (
            "default-src 'none'; img-src https:",
            "img-src",
            "http://example.test/a.png",
        ),
        (
            "default-src 'none'; img-src https:",
            "img-src",
            "lectern://reader/a.png",
        ),
        (
            "default-src 'none'; img-src *",
            "img-src",
            "data:image/png;base64,AAAA",
        ),
        (
            "default-src 'none'; img-src *",
            "img-src",
            "file:///etc/passwd",
        ),
        (
            "default-src 'none'; img-src *",
            "img-src",
            "blob:lectern://reader/1",
        ),
        (
            "default-src 'none'; img-src *",
            "img-src",
            "javascript:alert(1)",
        ),
        (
            "default-src 'none'; img-src https://example.test",
            "img-src",
            "https://example.test:8443/a.png",
        ),
        (
            "default-src 'none'; img-src https://example.test",
            "img-src",
            "https://example.test.evil/a.png",
        ),
        (
            "default-src 'none'; img-src https://example.test",
            "img-src",
            "https://evil.test/a.png",
        ),
        (
            "default-src 'none'; img-src https://*.example.test",
            "img-src",
            "https://example.test/a.png",
        ),
        (
            "default-src 'none'; img-src https://example.test/a/",
            "img-src",
            "https://example.test/ab.png",
        ),
        (
            "default-src 'none'; img-src https://example.test/a.png",
            "img-src",
            "https://example.test/a.png2",
        ),
        (
            "default-src 'none'; script-src lectern://reader/js/",
            "script-src-elem",
            "lectern://reader/css/a.js",
        ),
        (
            "default-src 'none'; script-src lectern://reader/js/",
            "child-src",
            "lectern://reader/js/a.js",
        ),
        (
            "default-src 'none'; frame-src lectern://reader/",
            "script-src",
            "lectern://reader/a.js",
        ),
        (
            "default-src 'none'; img-src 'self'",
            "img-src",
            "https://example.test/a.png",
        ),
        (
            "default-src 'none'; img-src 'unsafe-inline'",
            "img-src",
            "lectern://reader/a.png",
        ),
        ("default-src 'none'", "img-src", "lectern://reader/a.png"),
        (
            "sandbox; default-src 'none'",
            "connect-src",
            "http://127.0.0.1:1/",
        ),
    ];

    #[test]
    fn the_reader_of_policies_sees_every_source_that_lets_an_address_through() {
        for &(policy, name, url) in OPENS {
            assert!(allows(policy, name, url), "{policy:?} for {name} and {url}");
        }
        for &(policy, name, url) in CLOSED {
            assert!(
                !allows(policy, name, url),
                "{policy:?} for {name} and {url}"
            );
        }
    }

    #[test]
    fn the_shell_policy_has_the_one_unsafe_inline_that_the_table_asks_for() {
        let all = directives(SHELL_POLICY);
        let with_unsafe: Vec<&str> = all
            .iter()
            .filter(|(_, sources)| sources.iter().any(|s| s.contains("unsafe")))
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(with_unsafe, ["style-src"]);
        assert!(!SHELL_POLICY.contains("unsafe-eval"));
        assert!(!SHELL_POLICY.contains("data:"));
        assert!(!SHELL_POLICY.contains("blob:"));
        assert!(!SHELL_POLICY.contains('*'));
        assert!(!SHELL_POLICY.contains("http"));
        for key in ["base-uri", "form-action"] {
            let (_, sources) = all.iter().find(|(n, _)| n == key).expect(key);
            assert_eq!(sources, &["'none'"], "{key}");
        }
        let (_, default) = all
            .iter()
            .find(|(n, _)| n == "default-src")
            .expect("default");
        assert_eq!(default, &["'none'"]);
    }

    #[test]
    fn the_svg_policy_is_a_sandbox_that_loads_nothing() {
        let all = directives(INERT_POLICY);
        assert_eq!(all[0], ("sandbox".to_owned(), Vec::<String>::new()));
        assert_eq!(
            all[1],
            ("default-src".to_owned(), vec!["'none'".to_owned()])
        );
        assert_eq!(all.len(), 2);
        for name in FETCH {
            for url in URLS.iter().chain(&[
                "lectern://image/aa",
                "lectern://fonts/a.woff2",
                "lectern://reader/shell.html",
            ]) {
                assert!(
                    !allows(INERT_POLICY, name, url),
                    "{name} lets {url} through"
                );
            }
        }
    }

    #[test]
    fn every_answer_that_has_a_kind_has_nosniff_once_and_never_a_content_type() {
        let cases = [
            (Class::Article, HTML),
            (Class::Asset, HTML),
            (Class::Asset, JAVASCRIPT),
            (Class::Asset, CSS),
            (Class::Asset, JSON),
            (Class::Asset, SVG),
            (Class::Asset, PNG),
            (Class::Image, PNG),
            (Class::Image, JPEG),
            (Class::Image, GIF),
            (Class::Image, WEBP),
            (Class::Image, AVIF),
            (Class::Image, JXL),
            (Class::Image, BMP),
            (Class::Image, ICO),
            (Class::Image, SVG),
            (Class::Font, WOFF2),
            (Class::Font, WOFF),
            (Class::Font, TTF),
            (Class::Font, OTF),
        ];
        for (class, mime) in cases {
            let kind = kind_of(class, mime).unwrap_or_else(|| panic!("{class:?} {mime}"));
            let headers = headers_of(kind);
            assert_eq!(
                header(&headers, "X-Content-Type-Options"),
                ["nosniff"],
                "{class:?} {mime}"
            );
            assert!(header(&headers, "Content-Type").is_empty());
            assert!(header(&headers, "Cross-Origin-Resource-Policy").is_empty());
            assert!(header(&headers, "Access-Control-Allow-Origin").is_empty());
            assert_eq!(header(&headers, "Content-Security-Policy").len(), 1);
        }
        assert_eq!(
            bare_headers(),
            vec![
                (
                    "Content-Security-Policy".to_owned(),
                    INERT_POLICY.to_owned()
                ),
                ("X-Content-Type-Options".to_owned(), "nosniff".to_owned())
            ]
        );
    }

    #[test]
    fn each_kind_carries_its_own_policy_and_only_it() {
        let policy = |kind| {
            header(&headers_of(kind), "Content-Security-Policy")
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(policy(Kind::Article), [ARTICLE_POLICY]);
        assert_eq!(policy(Kind::Shell), [SHELL_POLICY]);
        assert_eq!(policy(Kind::Inert), [INERT_POLICY]);
    }

    #[test]
    fn the_headers_of_a_route_come_from_its_kind() {
        assert_eq!(
            headers(&article(), HTML),
            Ok(vec![
                (
                    "Content-Security-Policy".to_owned(),
                    ARTICLE_POLICY.to_owned()
                ),
                ("X-Content-Type-Options".to_owned(), "nosniff".to_owned()),
            ])
        );
        assert_eq!(
            headers(&asset(), HTML),
            Ok(vec![
                (
                    "Content-Security-Policy".to_owned(),
                    SHELL_POLICY.to_owned()
                ),
                ("X-Content-Type-Options".to_owned(), "nosniff".to_owned()),
            ])
        );
        assert_eq!(
            headers(&asset(), SVG),
            Ok(vec![
                (
                    "Content-Security-Policy".to_owned(),
                    INERT_POLICY.to_owned()
                ),
                ("X-Content-Type-Options".to_owned(), "nosniff".to_owned()),
            ])
        );
        assert_eq!(
            headers(&asset(), JAVASCRIPT),
            Ok(vec![
                (
                    "Content-Security-Policy".to_owned(),
                    INERT_POLICY.to_owned()
                ),
                ("X-Content-Type-Options".to_owned(), "nosniff".to_owned()),
            ])
        );
        // What the table does not have has no headers, and so no answer.
        assert_eq!(headers(&article(), JAVASCRIPT), Err(ReaderError::Address));
        assert_eq!(headers(&asset(), "text/plain"), Err(ReaderError::Address));
    }

    #[test]
    fn a_page_is_the_shell_or_an_article_by_its_route_and_never_by_its_name() {
        assert_eq!(kind_of(Class::Article, HTML), Some(Kind::Article));
        assert_eq!(kind_of(Class::Asset, HTML), Some(Kind::Shell));
        // An image or a font that says it is HTML is nothing.
        assert_eq!(kind_of(Class::Image, HTML), None);
        assert_eq!(kind_of(Class::Font, HTML), None);
    }

    #[test]
    fn an_svg_has_the_sandbox_on_the_route_of_an_image_and_on_the_route_of_a_file() {
        assert_eq!(kind_of(Class::Image, SVG), Some(Kind::Inert));
        assert_eq!(kind_of(Class::Asset, SVG), Some(Kind::Inert));
        assert_eq!(kind_of(Class::Article, SVG), None);
        assert_eq!(kind_of(Class::Font, SVG), None);
    }

    #[test]
    fn the_table_of_types_is_closed_and_each_family_of_routes_takes_its_own() {
        let all = [
            HTML, JAVASCRIPT, CSS, JSON, SVG, PNG, JPEG, GIF, WEBP, AVIF, JXL, BMP, ICO, WOFF2,
            WOFF, TTF, OTF,
        ];
        let classes = [Class::Article, Class::Asset, Class::Image, Class::Font];
        let served = |class: Class, mime: &str| match class {
            Class::Article => mime == HTML,
            Class::Asset => true,
            Class::Image => [SVG, PNG, JPEG, GIF, WEBP, AVIF, JXL, BMP, ICO].contains(&mime),
            Class::Font => [WOFF2, WOFF, TTF, OTF].contains(&mime),
        };
        for class in classes {
            for mime in all {
                assert_eq!(
                    kind_of(class, mime).is_some(),
                    served(class, mime),
                    "{class:?} {mime}"
                );
            }
            for mime in [
                "",
                "text/html",
                "text/plain",
                "text/xml",
                "text/javascript; charset=utf-8",
                "TEXT/JAVASCRIPT",
                "Text/Css",
                "text/css ",
                " text/css",
                "text/css;",
                "application/javascript",
                "application/x-javascript",
                "application/ecmascript",
                "application/octet-stream",
                "application/xhtml+xml",
                "application/xml",
                "application/pdf",
                "application/wasm",
                "application/x-font-ttf",
                "application/font-woff",
                "application/vnd.ms-fontobject",
                "image/*",
                "image/tiff",
                "image/svg",
                "image/svg+xml; charset=utf-8",
                "image/vnd.microsoft.icon",
                "image/heic",
                "font/collection",
                "font/sfnt",
                "multipart/x-mixed-replace",
                "*/*",
                "text/html; charset=UTF-8",
                "text/html;charset=utf-8",
            ] {
                assert_eq!(kind_of(class, mime), None, "{class:?} {mime:?}");
            }
        }
    }

    #[test]
    fn a_hostile_page_served_by_each_route_has_no_way_to_the_network() {
        // For every kind that is a page (it can hold a reference), what it
        // holds is refused by its own policy, for every directive.
        for kind in [Kind::Article, Kind::Shell, Kind::Inert] {
            let headers = headers_of(kind);
            let policy = header(&headers, "Content-Security-Policy")[0];
            for name in FETCH {
                for url in URLS {
                    assert!(!allows(policy, name, url), "{kind:?}: {name} lets {url}");
                }
            }
        }
    }

    #[test]
    fn the_shell_policy_names_no_other_place_than_these_three_folders() {
        let mut places: Vec<String> = directives(SHELL_POLICY)
            .into_iter()
            .flat_map(|(_, sources)| sources)
            .filter(|source| source.contains("://"))
            .collect();
        places.sort();
        places.dedup();
        assert_eq!(
            places,
            [
                "lectern://reader/article/",
                "lectern://reader/css/",
                "lectern://reader/js/",
                "lectern://reader/vendor/foliate-js/"
            ]
        );
        // The folder of the sheets is for the styles and the fetch of them only;
        // the scripts are never allowed from it by a name of their own.
        let all = directives(SHELL_POLICY);
        let of = |name: &str| all.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
        assert_eq!(
            of("style-src"),
            Some(vec![
                "lectern://reader/css/".to_owned(),
                "'unsafe-inline'".to_owned()
            ])
        );
        assert_eq!(
            of("connect-src"),
            Some(vec!["lectern://reader/css/".to_owned()])
        );
        assert_eq!(
            of("script-src"),
            Some(vec![
                "lectern://reader/js/".to_owned(),
                "lectern://reader/vendor/foliate-js/".to_owned()
            ])
        );
        assert_eq!(
            of("frame-src"),
            Some(vec!["lectern://reader/article/".to_owned()])
        );
        // What the shell may fetch is the sheets: not an article, an image, a
        // font, a script or the shell itself.
        for url in [
            "lectern://reader/article/7",
            "lectern://image/aa",
            "lectern://fonts/a.woff2",
            "lectern://reader/shell.html",
            "lectern://reader/vendor/foliate-js/view.js",
        ] {
            assert!(!allows(SHELL_POLICY, "connect-src", url), "{url}");
        }
    }

    #[test]
    fn the_article_policy_names_no_style_and_no_connection() {
        let all = directives(ARTICLE_POLICY);
        for name in [
            "style-src",
            "style-src-elem",
            "style-src-attr",
            "connect-src",
        ] {
            assert!(all.iter().all(|(n, _)| n != name), "{name} is named");
            for url in [
                "lectern://reader/css/reader.css",
                "lectern://reader/css/",
                "lectern://image/aa",
            ] {
                assert!(!allows(ARTICLE_POLICY, name, url), "{name} lets {url}");
            }
        }
        assert!(!ARTICLE_POLICY.contains("css"));
        assert!(!ARTICLE_POLICY.contains("reader"));
    }
}
