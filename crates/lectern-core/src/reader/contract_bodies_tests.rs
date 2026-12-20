// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The bodies that the contract itself writes, as three owners use them: the
//! addresses of the `lectern://` scheme (`Route::parse`, `Route::address`,
//! `ImageId`), the name of a font file, the address on Wikimedia, the text
//! with bold and italic. Hostile cases first. A rule that no test here notices
//! is proved by breaking it (`build-aux/mutate.py`).

use std::fmt::Write as _;

use sha2::{Digest, Sha256};

use super::fonts::{FontFile, FontFormat};
use super::lookup::{Markup, Run, WikiUrl};
use super::page::TileColor;
use super::scheme::{ImageId, Route};
use super::ReaderError;
use crate::content::images::ImageCache;
use crate::library::types::ItemId;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const ADDRESS: Result<Route, ReaderError> = Err(ReaderError::Address);

/// The SHA-256 of `text` in lower case hexadecimal, worked out here and not
/// with the code under test.
fn sha256(text: &str) -> String {
    let mut digits = String::new();
    for byte in Sha256::digest(text) {
        write!(digits, "{byte:02x}").expect("a string takes it");
    }
    digits
}

fn id_of(address: &str) -> ImageId {
    ImageId::of(address).expect("an image address")
}

// --- The image id --------------------------------------------------------------

#[test]
fn an_image_is_named_by_the_hash_of_its_address_as_the_cache_names_its_file() {
    assert_eq!(
        id_of("https://example.org/a.png").as_str(),
        sha256("https://example.org/a.png")
    );
    // The address as `Url` writes it, with no fragment: the same image.
    let plain = id_of("https://example.org/a.png");
    for same in [
        "HTTPS://EXAMPLE.org/a.png",
        "https://example.org:443/a.png",
        "https://example.org/a.png#top",
    ] {
        assert_eq!(id_of(same), plain, "{same}");
    }
    assert_eq!(
        id_of("https://example.org/a b.png"),
        id_of("https://example.org/a%20b.png")
    );
    // Another scheme, host, path or query is another image.
    for other in [
        "http://example.org/a.png",
        "https://example.com/a.png",
        "https://example.org/b.png",
        "https://example.org/A.png",
        "https://example.org/a.png?x=1",
    ] {
        assert_ne!(id_of(other), plain, "{other}");
    }
}

#[test]
fn only_an_http_or_https_address_has_an_image_id() {
    for address in [
        "",
        "not an address",
        "//example.org/a.png",
        "/a.png",
        "ftp://example.org/a.png",
        "file:///etc/passwd",
        "data:image/png;base64,AAAA",
        "javascript:alert(1)",
        "lectern://image/0000000000000000000000000000000000000000000000000000000000000000",
    ] {
        assert_eq!(ImageId::of(address), None, "{address:?}");
    }
}

#[test]
fn an_image_id_read_from_a_route_is_64_digits_of_lower_case_hexadecimal() {
    let digits = "0123456789abcdef".repeat(4);
    assert_eq!(
        ImageId::parse(&digits).map(|id| id.as_str().to_owned()),
        Some(digits.clone())
    );
    for bad in [
        digits[1..].to_owned(),
        format!("{digits}0"),
        digits.to_uppercase(),
        digits.replace('a', "g"),
        format!(" {}", &digits[1..]),
        format!("{}\n", &digits[1..]),
        format!("{digits}.png"),
        String::new(),
    ] {
        assert_eq!(ImageId::parse(&bad), None, "{bad:?}");
    }
}

#[tokio::test]
async fn an_image_is_found_by_its_id_where_the_cache_keeps_it_by_its_address() -> TestResult {
    let folder = tempfile::tempdir()?;
    let cache = ImageCache::new(folder.path())?;
    let address = "https://example.org/a.png";
    let id = id_of(address);
    assert_eq!(cache.find_id(&id).await?, None);

    // The file is named as the cache names it: the id is that name.
    let png = b"\x89PNG\r\n\x1a\n and the rest of the image";
    std::fs::write(folder.path().join(id.as_str()), png)?;
    let by_id = cache.find_id(&id).await?.expect("the image");
    assert_eq!(by_id.media_type, "image/png");
    assert_eq!(cache.find(address).await?, Some(by_id));
    // Another image is not this one.
    assert_eq!(
        cache.find_id(&id_of("https://example.org/b.png")).await?,
        None
    );

    // What is no image is not shown, and a link is not followed out of the folder.
    let text = id_of("https://example.org/c.png");
    std::fs::write(folder.path().join(text.as_str()), b"<script>x</script>")?;
    assert_eq!(cache.find_id(&text).await?, None);
    let outside = tempfile::tempdir()?;
    std::fs::write(outside.path().join("secret.png"), png)?;
    let linked = id_of("https://example.org/d.png");
    std::os::unix::fs::symlink(
        outside.path().join("secret.png"),
        folder.path().join(linked.as_str()),
    )?;
    assert_eq!(cache.find_id(&linked).await?, None);
    Ok(())
}

// --- The routes: what they say --------------------------------------------------

#[test]
fn each_route_has_its_address_and_the_address_gives_the_route_back() {
    let digits = "0123456789abcdef".repeat(4);
    let image = ImageId::parse(&digits).expect("an id");
    let font = FontFile::new("Literata-VF.ttf").expect("a font");
    let cases = [
        (
            Route::Article(ItemId(7)),
            "lectern://reader/article/7".to_owned(),
        ),
        (
            Route::Article(ItemId(0)),
            "lectern://reader/article/0".to_owned(),
        ),
        (
            Route::Article(ItemId(i64::MAX)),
            format!("lectern://reader/article/{}", i64::MAX),
        ),
        (
            Route::Asset("shell.html".to_owned()),
            "lectern://reader/shell.html".to_owned(),
        ),
        (
            Route::Asset("vendor/foliate-js/view.js".to_owned()),
            "lectern://reader/vendor/foliate-js/view.js".to_owned(),
        ),
        (
            Route::Asset("articles/x.css".to_owned()),
            "lectern://reader/articles/x.css".to_owned(),
        ),
        // Every character of the alphabet of a name is in one of these: letters,
        // digits, `.`, `-` and `_`.
        (
            Route::Asset("js/page_style-2.min.js".to_owned()),
            "lectern://reader/js/page_style-2.min.js".to_owned(),
        ),
        (Route::Image(image), format!("lectern://image/{digits}")),
        (
            Route::Font(font),
            "lectern://fonts/Literata-VF.ttf".to_owned(),
        ),
    ];
    for (route, address) in cases {
        assert_eq!(route.address().as_deref(), Ok(address.as_str()));
        assert_eq!(Route::parse(&address), Ok(route));
    }
}

#[test]
fn the_scheme_and_the_host_are_read_without_case_and_the_fragment_is_dropped() {
    for address in [
        "LECTERN://reader/article/7",
        "Lectern://Reader/article/7",
        "lectern://READER/article/7",
        "lectern://reader/article/7#",
        "lectern://reader/article/7#top",
        "lectern://reader/article/7#a/b?c",
    ] {
        assert_eq!(
            Route::parse(address),
            Ok(Route::Article(ItemId(7))),
            "{address}"
        );
    }
    // The path is not folded: it names a file, and the reserved word is
    // reserved in every case.
    assert_eq!(
        Route::parse("lectern://reader/Index.HTML"),
        Ok(Route::Asset("Index.HTML".to_owned()))
    );
    assert_eq!(Route::parse("lectern://reader/Article/7"), ADDRESS);
    let digits = "0123456789abcdef".repeat(4);
    assert!(matches!(
        Route::parse(&format!("lectern://IMAGE/{digits}")),
        Ok(Route::Image(_))
    ));
    assert!(matches!(
        Route::parse("lectern://Fonts/a.ttf"),
        Ok(Route::Font(_))
    ));
}

// --- The routes: what they refuse -----------------------------------------------

#[test]
fn what_is_not_an_address_of_the_reader_is_an_address_error() {
    let digits = "0123456789abcdef".repeat(4);
    for address in [
        // Another scheme, or not a scheme with a host.
        "",
        "lectern",
        "lectern:",
        "lectern://",
        "lectern:reader/index.html",
        "lectern:/reader/index.html",
        "lectern:///reader/index.html",
        "https://reader/index.html",
        "file:///etc/passwd",
        "xlectern://reader/index.html",
        " lectern://reader/index.html",
        "lectern//reader/index.html",
        // The right rest after ten characters that are not the scheme.
        "xxxxxxxxxxreader/index.html",
        "http://xxxreader/index.html",
        "lectern:/xreader/index.html",
        "lectern:\\\\reader/index.html",
        // Another host, a port, a user, no path.
        "lectern://other/index.html",
        "lectern://reader.example/index.html",
        "lectern://reader./index.html",
        "lectern://sub.reader/index.html",
        "lectern://reader:80/index.html",
        "lectern://reader:/index.html",
        "lectern://user@reader/index.html",
        "lectern://user:secret@reader/index.html",
        "lectern://reader",
        "lectern://reader/",
        "lectern://image",
        "lectern://image/",
        "lectern://fonts/",
        // A query is not part of any route.
        "lectern://reader/index.html?x=1",
        "lectern://reader/index.html?",
        "lectern://reader/article/7?x",
    ] {
        assert_eq!(Route::parse(address), ADDRESS, "{address:?}");
    }
    assert_eq!(Route::parse(&format!("lectern://image/{digits}/")), ADDRESS);
}

#[test]
fn a_path_that_leaves_the_folder_or_hides_how_it_does_is_refused() {
    for path in [
        // Parts that are not names.
        "",
        "/",
        "//a",
        "a//b",
        "a/",
        "a/b/",
        ".",
        "..",
        "../a",
        "a/..",
        "a/../b",
        "./a",
        "a/./b",
        "a/.../b",
        ".hidden",
        "a/.hidden",
        // Percent-encoding, once and twice: nothing is decoded, nothing is let in.
        "%2e%2e/a",
        "%2E%2E/a",
        "a/%2e%2e/b",
        "%252e%252e/a",
        "a%2fb",
        "a%2Fb",
        "a%5cb",
        "a%00b",
        "a%20b",
        "a%",
        "%",
        // Characters that are no part of a name.
        "a\\b",
        "..\\a",
        "a\0b",
        "a\nb",
        "a\tb",
        "a b",
        "a:b",
        "a*b",
        "a;b",
        "a@b",
        "é.js",
        "a\u{202e}b",
        "a\u{ff0e}\u{ff0e}/b",
        "\u{1f4a5}",
    ] {
        let address = format!("lectern://reader/{path}");
        assert_eq!(Route::parse(&address), ADDRESS, "{path:?}");
        assert_eq!(
            Route::Asset(path.to_owned()).address(),
            Err(ReaderError::Address),
            "{path:?}"
        );
    }
}

#[test]
fn a_very_long_address_is_refused_and_one_at_the_limit_is_not() {
    let name = "a".repeat(255);
    assert_eq!(
        Route::parse(&format!("lectern://reader/{name}")),
        Ok(Route::Asset(name.clone()))
    );
    let too_long = "a".repeat(256);
    assert_eq!(
        Route::parse(&format!("lectern://reader/{too_long}")),
        ADDRESS
    );
    for length in [2_049, 10_000, 1_000_000] {
        let address = format!("lectern://reader/{}", "a/".repeat(length));
        assert_eq!(Route::parse(&address), ADDRESS, "{length}");
        let digits = "9".repeat(length);
        assert_eq!(
            Route::parse(&format!("lectern://reader/article/{digits}")),
            ADDRESS
        );
    }
    // The whole address has a limit too, which a fragment cannot get round.
    let digits = "0123456789abcdef".repeat(4);
    let base = format!("lectern://image/{digits}#");
    let filler = |total: usize| "x".repeat(total - base.len());
    assert!(matches!(
        Route::parse(&format!("{base}{}", filler(2_048))),
        Ok(Route::Image(_))
    ));
    assert_eq!(Route::parse(&format!("{base}{}", filler(2_049))), ADDRESS);
    // The asset path has a limit of its own: 1,024 characters.
    let four = [
        "a".repeat(255),
        "b".repeat(255),
        "c".repeat(255),
        "d".repeat(255),
    ]
    .join("/");
    assert_eq!(four.len(), 1023);
    assert!(Route::Asset(four.clone()).address().is_ok());
    assert_eq!(
        Route::parse(&format!("lectern://reader/{four}")),
        Ok(Route::Asset(four.clone()))
    );
    let one_more = format!("{four}/e");
    assert_eq!(one_more.len(), 1025);
    assert_eq!(
        Route::Asset(one_more.clone()).address(),
        Err(ReaderError::Address)
    );
    assert_eq!(
        Route::parse(&format!("lectern://reader/{one_more}")),
        ADDRESS
    );
}

#[test]
fn an_article_is_a_decimal_number_that_fits_and_nothing_else() {
    for id in [
        "",
        "x",
        "-1",
        "+1",
        "007",
        "00",
        "1.0",
        "1e3",
        "0x7",
        " 7",
        "7 ",
        "7/",
        "7/x",
        "7\0",
        "9223372036854775808",
        "99999999999999999999",
        "\u{ff11}\u{ff12}",
        "\u{661}\u{662}",
        "7%20",
        "%37",
    ] {
        assert_eq!(
            Route::parse(&format!("lectern://reader/article/{id}")),
            ADDRESS,
            "{id:?}"
        );
    }
    for bare in ["article", "article/"] {
        assert_eq!(Route::parse(&format!("lectern://reader/{bare}")), ADDRESS);
        assert_eq!(
            Route::Asset(bare.to_owned()).address(),
            Err(ReaderError::Address),
            "an asset cannot be written so that it parses as an article"
        );
    }
    // The reserved word is reserved in every case: `Article/5` is neither the
    // article 5 nor a file, so an address has one reading.
    for word in ["Article", "ARTICLE", "aRtIcLe", "articlE"] {
        for rest in ["", "/", "/5", "/x.css", "/5/x"] {
            let path = format!("{word}{rest}");
            assert_eq!(
                Route::parse(&format!("lectern://reader/{path}")),
                ADDRESS,
                "{path:?}"
            );
            assert_eq!(
                Route::Asset(path.clone()).address(),
                Err(ReaderError::Address),
                "{path:?}"
            );
        }
    }
    // A name that only begins with it, or holds it deeper, is a file.
    for path in [
        "articles/x.css",
        "Articles/x.css",
        "css/Article/x.css",
        "my-article.css",
    ] {
        assert_eq!(
            Route::parse(&format!("lectern://reader/{path}")),
            Ok(Route::Asset(path.to_owned())),
            "{path:?}"
        );
    }
    // A route that holds no id.
    assert_eq!(
        Route::Article(ItemId(-1)).address(),
        Err(ReaderError::Address)
    );
    assert_eq!(
        Route::Asset("article/7".to_owned()).address(),
        Err(ReaderError::Address)
    );
}

#[test]
fn an_image_route_holds_the_hash_and_never_the_address_of_the_source() {
    let digits = "0123456789abcdef".repeat(4);
    for path in [
        "https%3A%2F%2Fexample.org%2Fa.png",
        "https://example.org/a.png",
        "a.png",
        &digits[1..],
        &format!("{digits}0"),
        &format!("{digits}.png"),
        &digits.to_uppercase(),
        &digits.replace('0', "z"),
        &format!("{digits}/x"),
        &format!("../{digits}"),
    ] {
        assert_eq!(
            Route::parse(&format!("lectern://image/{path}")),
            ADDRESS,
            "{path}"
        );
    }
}

#[test]
fn a_font_route_is_a_name_of_the_alphabet_and_nothing_that_leaves_the_folder() {
    for path in [
        "a.exe",
        "a.TTF",
        "a",
        ".ttf",
        "../a.ttf",
        "a/b.ttf",
        "a\\b.ttf",
        "a%2eb.ttf",
        "a b.ttf",
        "a.ttf/",
        "a.ttf?x",
        "é.ttf",
    ] {
        assert_eq!(
            Route::parse(&format!("lectern://fonts/{path}")),
            ADDRESS,
            "{path}"
        );
    }
    for path in [
        "Literata-VF.ttf",
        "Charis-Regular.ttf",
        "a_b.woff2",
        "A9.otf",
    ] {
        assert!(matches!(
            Route::parse(&format!("lectern://fonts/{path}")),
            Ok(Route::Font(_))
        ));
    }
}

// --- The name of a font file -----------------------------------------------------

#[test]
fn a_font_file_is_one_name_of_the_alphabet_with_one_of_three_extensions() {
    let digits = "0123456789abcdef".repeat(4);
    let longest = format!("{}.ttf", "a".repeat(96));
    assert_eq!(longest.len(), FontFile::MAX_CHARS);
    for good in [
        "Literata-VF.ttf",
        "Charis-Regular.ttf",
        "a_b-C9.woff2",
        "A.otf",
        &format!("{digits}.ttf"),
        &format!("{digits}.woff2"),
        &longest,
    ] {
        assert_eq!(
            FontFile::new(good)
                .map(|file| file.as_str().to_owned())
                .as_deref(),
            Some(good)
        );
    }
    for bad in [
        "",
        ".",
        "a",
        "a.",
        ".ttf",
        "a.TTF",
        "a.Ttf",
        "a.exe",
        "a.ttfx",
        "a.woff",
        "a.ttf.ttf",
        ".hidden.ttf",
        "../a.ttf",
        "a/b.ttf",
        "/a.ttf",
        "a\\b.ttf",
        "a b.ttf",
        "a\0.ttf",
        "a\n.ttf",
        "a%2e.ttf",
        "é.ttf",
        "a\u{ff0e}ttf.ttf",
        &format!("{}.ttf", "a".repeat(97)),
    ] {
        assert_eq!(FontFile::new(bad), None, "{bad:?}");
    }
}

#[test]
fn a_font_file_says_what_its_extension_says_its_bytes_are() {
    for (name, format, media_type) in [
        ("a.ttf", FontFormat::Ttf, "font/ttf"),
        ("a.otf", FontFormat::Otf, "font/otf"),
        ("a.woff2", FontFormat::Woff2, "font/woff2"),
    ] {
        let file = FontFile::new(name).expect("a font");
        assert_eq!(file.format(), format);
        assert_eq!(format.media_type(), media_type);
    }
}

// --- The colour of a tile ---------------------------------------------------------------

#[test]
fn a_tile_has_one_of_eight_colours_numbered_from_zero() {
    assert_eq!(TileColor::COUNT, 8);
    for index in 0..8 {
        assert_eq!(TileColor::new(index).map(TileColor::index), Some(index));
    }
    for index in [8, 9, 255, 256, 1_000, usize::MAX] {
        assert_eq!(TileColor::new(index), None, "{index}");
    }
}

// --- An address on Wikimedia -------------------------------------------------------

#[test]
fn an_address_on_wikimedia_is_https_on_wikipedia_or_wiktionary_and_nothing_else() {
    for good in [
        "https://en.wikipedia.org/wiki/House",
        "https://pt.wiktionary.org/wiki/casa",
        "https://pt.m.wikipedia.org/wiki/Casa",
        "https://wikipedia.org/",
        "HTTPS://EN.WIKIPEDIA.ORG/wiki/House",
        "https://en.wiktionary.org/wiki/caf%C3%A9",
    ] {
        assert!(WikiUrl::new(good).is_some(), "{good}");
    }
    for bad in [
        "",
        "en.wikipedia.org/wiki/House",
        "http://en.wikipedia.org/wiki/House",
        "ftp://en.wikipedia.org/wiki/House",
        "javascript:alert(1)",
        "data:text/html,x",
        "https://evilwikipedia.org/wiki/House",
        "https://en.wikipedia.org.evil.example/wiki/House",
        "https://wikipedia.org.evil.example/",
        "https://evil.example/en.wikipedia.org",
        "https://evil.example/?u=https://en.wikipedia.org/",
        "https://user@en.wikipedia.org/wiki/House",
        "https://:secret@en.wikipedia.org/wiki/House",
        "https://en.wikipedia.org:8443/wiki/House",
        "https://en.wikipedia.org@evil.example/wiki/House",
        "https://127.0.0.1/wiki/House",
        "https://commons.wikimedia.org/wiki/File:A.png",
        "https://en.wikipedia.org./wiki/House",
    ] {
        assert!(WikiUrl::new(bad).is_none(), "{bad}");
    }
    // The address of what was looked up is not in the debug.
    let url = WikiUrl::new("https://en.wikipedia.org/wiki/Secret_word").expect("an address");
    assert!(!format!("{url:?}").contains("Secret"));
    assert_eq!(url.as_str(), "https://en.wikipedia.org/wiki/Secret_word");
}

// --- The text of a dictionary --------------------------------------------------------

fn run(text: &str, bold: bool, italic: bool) -> Run {
    Run {
        text: text.to_owned(),
        bold,
        italic,
    }
}

#[test]
fn a_text_with_bold_and_italic_is_runs_and_shows_as_pango_markup_that_holds_no_other() {
    let markup = Markup::from_runs(vec![
        run("a ", false, false),
        run("bold", true, false),
        run(" and ", false, false),
        run("italic", false, true),
        run(" and ", false, false),
        run("both", true, true),
    ]);
    assert_eq!(markup.text(), "a bold and italic and both");
    assert_eq!(
        markup.to_pango(),
        "a <b>bold</b> and <i>italic</i> and <b><i>both</i></b>"
    );
    // The text is text: what looks like markup is escaped.
    let hostile = Markup::plain("<b>x</b> & <script>alert('x')</script> > &amp;");
    assert_eq!(
        hostile.to_pango(),
        "&lt;b&gt;x&lt;/b&gt; &amp; &lt;script&gt;alert('x')&lt;/script&gt; &gt; &amp;amp;"
    );
    let quoted = Markup::from_runs(vec![run("<i>", true, true)]);
    assert_eq!(quoted.to_pango(), "<b><i>&lt;i&gt;</i></b>");
}

#[test]
fn equal_texts_are_equal_values_whatever_the_runs_they_were_made_of() {
    let merged = Markup::from_runs(vec![
        run("", true, false),
        run("ab", false, false),
        run("cd", false, false),
        run("", false, true),
        run("e", true, false),
        run("f", true, false),
    ]);
    assert_eq!(
        merged.runs(),
        [run("abcd", false, false), run("ef", true, false)]
    );
    assert_eq!(
        merged,
        Markup::from_runs(vec![run("abcd", false, false), run("ef", true, false)])
    );
    assert_eq!(merged.text(), "abcdef");
    assert!(!merged.is_empty());
    for nothing in [
        Markup::default(),
        Markup::plain(""),
        Markup::from_runs(vec![run("", true, true)]),
    ] {
        assert!(nothing.is_empty());
        assert_eq!(nothing.to_pango(), "");
        assert_eq!(nothing, Markup::default());
    }
}
