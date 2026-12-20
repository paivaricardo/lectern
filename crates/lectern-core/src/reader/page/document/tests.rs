// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

use jiff::Timestamp;

use super::*;
use crate::library::types::{ContentSource, ItemId, Origin, Residence};
use crate::reader::ReaderError;

fn item(title: Option<&str>) -> Item {
    Item {
        id: ItemId(1),
        origin: Origin::Url,
        residence: Residence::Local,
        remote_id: None,
        url: Some("https://example.org/a".to_owned()),
        domain: Some("example.org".to_owned()),
        title: title.map(str::to_owned),
        author: Some("Somebody".to_owned()),
        description: None,
        image_url: None,
        folder_id: None,
        archived: false,
        liked: false,
        progress: None,
        seen: None,
        saved_at: Timestamp::UNIX_EPOCH,
        published_at: None,
    }
}

fn content(markdown: &str, language: Option<&str>, direction: Option<TextDirection>) -> Content {
    Content {
        markdown: markdown.to_owned(),
        plain_text: String::new(),
        words: None,
        paywalled: false,
        direction,
        language: language.map(str::to_owned),
        images: vec![],
        source: ContentSource::Local,
        fetched_at: Timestamp::UNIX_EPOCH,
    }
}

fn make(
    title: Option<&str>,
    markdown: &str,
    language: Option<&str>,
    direction: Option<TextDirection>,
    words: &Header,
) -> Document {
    let highlight = |_: &str, _: Option<&str>| Err(ReaderError::NotBuilt);
    let mathml = |_: &str, _: bool| Err(ReaderError::NotBuilt);
    let picture = |_: &str| None;
    let clock = || std::time::Duration::ZERO;
    let tools = Tools {
        highlight: &highlight,
        mathml: &mathml,
        picture: &picture,
        clock: &clock,
        budget: std::time::Duration::from_secs(3),
    };
    build(
        &item(title),
        &content(markdown, language, direction),
        words,
        &tools,
    )
}

fn plain(title: Option<&str>, markdown: &str) -> String {
    make(
        title,
        markdown,
        Some("en"),
        Some(TextDirection::LeftToRight),
        &Header::default(),
    )
    .html
}

#[test]
fn a_document_has_its_language_and_its_direction_and_a_title_and_the_text() {
    let document = make(
        Some("The title"),
        "A *word*.",
        Some("pt"),
        Some(TextDirection::LeftToRight),
        &Header::default(),
    );
    assert_eq!(
        document.html,
        "<!doctype html>\n<html lang=\"pt\" dir=\"ltr\">\n<head>\n<meta charset=\"utf-8\">\n<title>The title</title>\n</head>\n<body>\n<article class=\"reader\">\n<header class=\"reader-head\">\n<h1 class=\"reader-title\" dir=\"auto\">The title</h1>\n</header>\n<div class=\"reader-body\">\n<p>A <em>word</em>.</p>\n</div>\n</article>\n</body>\n</html>\n"
    );
    assert_eq!(document.language.as_deref(), Some("pt"));
    assert_eq!(document.direction, TextDirection::LeftToRight);
}

#[test]
fn a_text_from_right_to_left_is_written_so() {
    let document = make(
        None,
        "مرحبا",
        Some("ar"),
        Some(TextDirection::RightToLeft),
        &Header::default(),
    );
    assert!(document
        .html
        .starts_with("<!doctype html>\n<html lang=\"ar\" dir=\"rtl\">\n"));
    assert!(document.html.contains("<p>مرحبا</p>"));
    assert_eq!(document.direction, TextDirection::RightToLeft);
}

#[test]
fn a_text_whose_direction_is_not_known_asks_for_it_block_by_block() {
    let document = make(None, "a\n\n- b", Some("en"), None, &Header::default());
    assert!(document.html.contains("<html lang=\"en\" dir=\"ltr\">"));
    assert!(document.html.contains("<p dir=\"auto\">a</p>"));
    assert!(document.html.contains("<li dir=\"auto\">b</li>"));
    assert_eq!(document.direction, TextDirection::LeftToRight);
}

#[test]
fn a_language_that_is_not_known_or_not_a_language_is_not_written() {
    for language in [
        None,
        Some(""),
        Some("e"),
        Some("english"),
        Some("en\" onload=\"ran()"),
        Some("e n"),
        Some("p1"),
        Some("é"),
    ] {
        let document = make(
            None,
            "a",
            language,
            Some(TextDirection::LeftToRight),
            &Header::default(),
        );
        assert!(document.html.contains("<html dir=\"ltr\">"), "{language:?}");
        assert_eq!(document.language, None, "{language:?}");
    }
    let document = make(
        None,
        "a",
        Some("PT"),
        Some(TextDirection::LeftToRight),
        &Header::default(),
    );
    assert!(document.html.contains("<html lang=\"pt\" dir=\"ltr\">"));
    assert_eq!(document.language.as_deref(), Some("pt"));
    let document = make(
        None,
        "a",
        Some("fil"),
        Some(TextDirection::LeftToRight),
        &Header::default(),
    );
    assert_eq!(document.language.as_deref(), Some("fil"));
}

#[test]
fn a_title_is_text_whatever_it_says() {
    let html = plain(
        Some("</title><script>ran()</script><h1 onclick=\"x\">\u{0}a\nb\r\nc"),
        "a",
    );
    assert!(html.contains(
        "<title>&lt;/title&gt;&lt;script&gt;ran()&lt;/script&gt;&lt;h1 onclick=\"x\"&gt;\u{fffd}a b  c</title>"
    ), "{html}");
    assert!(
        html.contains("<h1 class=\"reader-title\" dir=\"auto\">&lt;/title&gt;"),
        "{html}"
    );
    assert_eq!(html.matches("<script").count(), 0);
    assert_eq!(html.matches("<title>").count(), 1);
    assert_eq!(html.matches("<h1").count(), 1);
}

#[test]
fn an_article_without_a_title_has_none_and_no_head() {
    let html = plain(None, "a");
    assert!(html.contains("<title></title>"));
    assert!(!html.contains("<h1"));
    assert!(!html.contains("<header"));
    let html = plain(Some("  \n "), "a");
    assert!(!html.contains("<h1"));
    assert!(!html.contains("<header"));
}

#[test]
fn a_very_long_title_is_cut() {
    let html = plain(Some(&"x".repeat(5_000)), "a");
    assert!(html.contains(&format!("<title>{}</title>", "x".repeat(MAX_WORD))));
}

#[test]
fn the_head_has_the_words_that_the_interface_wrote_and_only_those() {
    let tags = vec!["one".to_owned(), "two".to_owned()];
    let words = Header {
        source: Some("example.org".to_owned()),
        tile: None,
        author: Some("Somebody".to_owned()),
        date: Some("3 May 2026".to_owned()),
        reading_time: Some("5 min".to_owned()),
        tags,
    };
    let document = make(
        Some("T"),
        "a",
        Some("en"),
        Some(TextDirection::LeftToRight),
        &words,
    );
    assert!(
        document.html.contains(
            "<header class=\"reader-head\">\n<p class=\"reader-source\" dir=\"auto\">example.org</p>\n<h1 class=\"reader-title\" dir=\"auto\">T</h1>\n<div class=\"reader-byline\">\n<span class=\"author\" dir=\"auto\">Somebody</span>\n<span class=\"dim\" dir=\"auto\">3 May 2026</span>\n<span class=\"dim\" dir=\"auto\">5 min</span>\n<span class=\"chips\"><span class=\"chip\" dir=\"auto\">one</span><span class=\"chip\" dir=\"auto\">two</span></span>\n</div>\n</header>\n"
        ),
        "{}",
        document.html
    );
}

#[test]
fn what_the_article_has_not_leaves_no_hole() {
    let words = Header {
        author: Some("Somebody".to_owned()),
        reading_time: Some("   ".to_owned()),
        date: Some(String::new()),
        source: None,
        tile: None,
        tags: vec![String::new(), "  ".to_owned()],
    };
    let html = make(
        Some("T"),
        "a",
        Some("en"),
        Some(TextDirection::LeftToRight),
        &words,
    )
    .html;
    assert!(html.contains(
        "<div class=\"reader-byline\">\n<span class=\"author\" dir=\"auto\">Somebody</span>\n</div>\n"
    ), "{html}");
    assert!(!html.contains("reader-source"));
    assert!(!html.contains("chips"));
    assert!(!html.contains("dim"));
}

#[test]
fn the_words_of_the_head_are_text_and_have_a_limit() {
    let tags: Vec<String> = (0..100).map(|n| format!("t<{n}>")).collect();
    let words = Header {
        source: Some("<script>ran()</script>".to_owned()),
        tile: None,
        author: Some("\"><img src=x onerror=ran()>".to_owned()),
        date: Some("a\nb".to_owned()),
        reading_time: Some("y".repeat(5_000)),
        tags,
    };
    let html = make(
        Some("T"),
        "a",
        Some("en"),
        Some(TextDirection::LeftToRight),
        &words,
    )
    .html;
    assert!(html.contains(
        "<p class=\"reader-source\" dir=\"auto\">&lt;script&gt;ran()&lt;/script&gt;</p>"
    ));
    assert!(html.contains(
        "<span class=\"author\" dir=\"auto\">\"&gt;&lt;img src=x onerror=ran()&gt;</span>"
    ));
    assert!(html.contains("<span class=\"dim\" dir=\"auto\">a b</span>"));
    assert!(html.contains(&format!(
        "<span class=\"dim\" dir=\"auto\">{}</span>",
        "y".repeat(MAX_WORD)
    )));
    assert_eq!(html.matches("class=\"chip\"").count(), MAX_TAGS);
    assert!(html.contains("<span class=\"chip\" dir=\"auto\">t&lt;0&gt;</span>"));
    assert!(!html.contains("t<"));
    assert!(!html.contains("<script"));
    assert!(!html.contains("<img"));
}

#[test]
fn the_notes_come_after_the_text_inside_the_article() {
    let html = plain(Some("T"), "a[^1]\n\n[^1]: Note.\n");
    let text = html
        .find("</div>\n<section class=\"footnotes\"")
        .expect("the notes");
    let end = html.find("</article>").expect("the end");
    assert!(text < end);
    assert!(html.contains(
        "<li id=\"fn-1\"><p>Note. <a class=\"footnote-backref\" href=\"#fnref-1\" role=\"doc-backlink\">↩</a></p>\n</li>"
    ));
}

#[test]
fn the_document_has_nothing_of_its_own_that_runs_or_styles() {
    let tags = vec!["a".to_owned()];
    let words = Header {
        source: Some("s".to_owned()),
        tile: None,
        author: Some("a".to_owned()),
        date: Some("d".to_owned()),
        reading_time: Some("r".to_owned()),
        tags,
    };
    let html = make(
        Some("T"),
        "# A\n\ntext [l](https://example.org/)\n\n```rust\nx\n```\n\n| a |\n|---|\n| b |\n\n$x$\n",
        Some("en"),
        None,
        &words,
    )
    .html;
    for forbidden in [
        "<script",
        "<style",
        " style=",
        "<link",
        "<base",
        "<meta http",
        "<iframe",
        "<form",
        " on",
        "javascript:",
    ] {
        assert!(!html.contains(forbidden), "{forbidden}: {html}");
    }
    assert_eq!(html.matches("<meta").count(), 1);
}

fn head_with_tile(letter: &str, color: usize, source: Option<&str>) -> String {
    let header = Header {
        source: source.map(str::to_owned),
        tile: Some(crate::reader::page::Tile {
            letter: letter.to_owned(),
            color: crate::reader::page::TileColor::new(color).expect("a colour"),
        }),
        ..Header::default()
    };
    make(
        None,
        "a",
        Some("en"),
        Some(TextDirection::LeftToRight),
        &header,
    )
    .html
}

#[test]
fn the_tile_of_the_site_is_inside_the_source_before_its_name() {
    let html = head_with_tile("F", 3, Some("example.org"));
    assert!(
        html.contains("<header class=\"reader-head\">\n<p class=\"reader-source\" dir=\"auto\"><span class=\"reader-tile tile-3\" aria-hidden=\"true\">F</span>example.org</p>\n</header>\n"),
        "{html}"
    );
    for color in 0..8 {
        assert!(head_with_tile("A", color, None)
            .contains(&format!("class=\"reader-tile tile-{color}\"")));
    }
    // With no name, the tile is still there.
    assert!(head_with_tile("F", 0, None).contains("<p class=\"reader-source\" dir=\"auto\"><span class=\"reader-tile tile-0\" aria-hidden=\"true\">F</span></p>"));
}

#[test]
fn the_letter_of_the_tile_is_one_character_that_shows_and_is_text() {
    for (letter, shown) in [
        ("Foo", "F"),
        ("  \n x", "x"),
        ("<script>", "&lt;"),
        ("&amp;", "&amp;"),
        ("\"onload=\"x", "\""),
        ("E\u{301}tude", "E\u{301}"),
        ("e\u{301}\u{302}\u{303}x", "e\u{301}\u{302}\u{303}"),
        (
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}!",
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
        ),
        ("\u{1f44d}\u{1f3fd}x", "\u{1f44d}\u{1f3fd}"),
        ("\u{0}\u{7}Z", "Z"),
    ] {
        let html = head_with_tile(letter, 1, Some("s"));
        assert!(
            html.contains(&format!("aria-hidden=\"true\">{shown}</span>s</p>")),
            "{letter:?}: {html}"
        );
    }
    // A letter with an accent that never ends is cut.
    let html = head_with_tile(&format!("e{}", "\u{301}".repeat(100)), 1, Some("s"));
    assert!(html.contains(&format!(
        "aria-hidden=\"true\">e{}</span>",
        "\u{301}".repeat(7)
    )));
}

#[test]
fn a_letter_with_nothing_to_show_is_no_tile() {
    for letter in ["", "   ", "\n\t", "\u{0}"] {
        let html = head_with_tile(letter, 1, Some("example.org"));
        assert!(!html.contains("reader-tile"), "{letter:?}");
        assert!(html.contains("<p class=\"reader-source\" dir=\"auto\">example.org</p>"));
    }
    assert!(!head_with_tile("", 1, None).contains("<header"));
}
