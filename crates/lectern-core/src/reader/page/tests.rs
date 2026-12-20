// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;

use super::*;
use crate::library::types::{ContentSource, ItemId, Origin, Residence};
use crate::testing;

fn item() -> Item {
    Item {
        id: ItemId(1),
        origin: Origin::Url,
        residence: Residence::Local,
        remote_id: None,
        url: Some("https://example.org/a".to_owned()),
        domain: Some("example.org".to_owned()),
        title: Some("A title".to_owned()),
        author: None,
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

/// [`super::render`] on a clock that stands still, so that the code and the
/// formulas of a test are never short of time because the machine is busy, and
/// one page at a time: the highlighter has four places for the whole process,
/// and the tests that run side by side would take them from each other.
fn render(
    item: &Item,
    content: &Content,
    sizes: &ImageSizes,
    header: &Header,
) -> Result<Page, ReaderError> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    make(
        item,
        content,
        sizes,
        header,
        &patient,
        &|| Duration::ZERO,
        BUDGET,
    )
}

/// The real highlighter, asked again when a block of a language that it knows
/// comes out plain: a machine that is busy can take more than the second that a
/// block has, or have the four places taken, and what these tests prove is the
/// page, not the speed of the machine. The limits of the highlighter have their
/// tests in its own module.
fn patient(code: &str, language: Option<&str>) -> body::Spans {
    let mut spans = highlight::highlight(code, language);
    for _ in 0..40 {
        if !matches!(&spans, Ok(html) if !html.contains("<span")) {
            break;
        }
        spans = highlight::highlight(code, language);
    }
    spans
}

fn content(markdown: &str) -> Content {
    Content {
        markdown: markdown.to_owned(),
        plain_text: String::new(),
        words: None,
        paywalled: false,
        direction: Some(TextDirection::LeftToRight),
        language: Some("en".to_owned()),
        images: vec![],
        source: ContentSource::Local,
        fetched_at: Timestamp::UNIX_EPOCH,
    }
}

#[test]
fn a_page_is_the_document_of_the_article() {
    let page = super::render(
        &item(),
        &content("Hello, *world*."),
        &ImageSizes::new(),
        &Header::default(),
    )
    .expect("a page");
    assert!(page
        .html
        .starts_with("<!doctype html>\n<html lang=\"en\" dir=\"ltr\">\n"));
    assert!(page.html.contains("<p>Hello, <em>world</em>.</p>"));
    assert!(page.html.ends_with("</html>\n"));
    assert_eq!(page.language.as_deref(), Some("en"));
    assert_eq!(page.direction, TextDirection::LeftToRight);
}

/// The text of the HTML of a block of code: the tags out, the references read.
fn text_of(html: &str) -> String {
    let mut text = String::new();
    let mut tag = false;
    for character in html.chars() {
        match character {
            '<' => tag = true,
            '>' if tag => tag = false,
            character if !tag => text.push(character),
            _ => {}
        }
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn code_of(page: &Page) -> &str {
    let start = page.html.find("<code").expect("a block of code");
    let end = page.html[start..].find("</code>").expect("its end") + start;
    &page.html[start..end]
}

#[test]
fn code_has_the_spans_of_the_highlighter_and_all_of_its_text() {
    let code = "fn main() {\n    let a = 1 < 2 && \"</code><script>ran()</script>\"; // done\n}\n";
    let page = render(
        &item(),
        &content(&format!("```rust\n{code}```\n")),
        &ImageSizes::new(),
        &Header::default(),
    )
    .expect("a page");
    assert!(
        page.html
            .contains("<pre tabindex=\"0\" dir=\"ltr\"><code class=\"language-rust\">"),
        "{}",
        page.html
    );
    let block = code_of(&page);
    assert!(
        block.contains("<span class=\"hl-keyword\">fn</span>"),
        "{block}"
    );
    assert!(block.contains("<span class=\"hl-comment\">"), "{block}");
    assert_eq!(text_of(block), code);
    assert!(!page.html.contains("<script"));
}

#[test]
fn code_in_a_language_that_nobody_knows_is_plain_and_whole() {
    for language in ["nothing-like-it", "x"] {
        let page = render(
            &item(),
            &content(&format!("```{language}\na < b && c\n```\n")),
            &ImageSizes::new(),
            &Header::default(),
        )
        .expect("a page");
        assert!(
            page.html.contains(&format!(
                "<pre tabindex=\"0\" dir=\"ltr\"><code class=\"language-{language}\">a &lt; b &amp;&amp; c\n</code></pre>"
            )),
            "{}",
            page.html
        );
    }
    // With no language it is not even asked.
    let page = render(
        &item(),
        &content("```\nlet a = 1;\n```\n"),
        &ImageSizes::new(),
        &Header::default(),
    )
    .expect("a page");
    assert!(
        page.html.contains("<code>let a = 1;\n</code>"),
        "{}",
        page.html
    );
}

#[test]
fn a_block_over_the_limits_of_the_highlighter_is_plain_and_whole_and_the_page_goes_on() {
    let code = "let a = 1;\n".repeat(30_000);
    assert!(code.len() > 200 * 1024);
    let page = render(
        &item(),
        &content(&format!("```rust\n{code}```\n\nafter\n")),
        &ImageSizes::new(),
        &Header::default(),
    )
    .expect("a page");
    let block = code_of(&page);
    assert!(!block.contains("<span"));
    assert_eq!(text_of(block), code);
    assert!(page.html.contains("<p>after</p>"));
}

#[test]
fn a_formula_is_mathml_and_one_that_cannot_be_read_is_its_source() {
    let refused = "\\nosuch<img src=x onerror=alert(1)>";
    assert!(math::mathml(refused, false).is_err());
    let page = render(
        &item(),
        &content(&format!(
            "The $x^2$ and\n\n$$\\frac{{a}}{{b}}$$\n\nand ${refused}$ and\n\n$${refused}$$\n"
        )),
        &ImageSizes::new(),
        &Header::default(),
    )
    .expect("a page");
    assert!(
        page.html.contains("<math display=\"inline\"><msup>"),
        "{}",
        page.html
    );
    assert!(
        page.html
            .contains("<div class=\"math-block\"><math display=\"block\"><mfrac>"),
        "{}",
        page.html
    );
    let source = "<code class=\"math-source\">\\nosuch&lt;img src=x onerror=alert(1)&gt;</code>";
    assert!(page.html.contains(source), "{}", page.html);
    assert!(
        page.html.contains(&format!(
            "<div class=\"math-block\">{}</div>",
            source.replace("math-source", "math-source math-display")
        )),
        "{}",
        page.html
    );
    assert!(!page.html.contains("<img"));
}

fn corpus(file: &str) -> Vec<String> {
    file.lines()
        .filter(|line| !line.starts_with('%') && !line.trim().is_empty())
        .map(|line| line.replace("\\u{0}", "\0").replace("\\u{c}", "\u{c}"))
        .collect()
}

#[test]
fn the_page_takes_every_good_formula_of_the_converter_and_never_one_that_is_off_the_list() {
    let good = [
        corpus(include_str!("../fixtures/math/good-review.txt")),
        corpus(include_str!("../fixtures/math/good-own.txt")),
    ]
    .concat();
    assert!(good.len() >= 94, "{}", good.len());
    let mut refused = Vec::new();
    for tex in &good {
        for display in [false, true] {
            match math::mathml(tex, display) {
                Ok(mathml) => {
                    let rebuilt =
                        markup::clean_math(&mathml).unwrap_or_else(|| panic!("{tex:?}: {mathml}"));
                    assert!(rebuilt.starts_with("<math"), "{rebuilt}");
                    assert!(rebuilt.ends_with("</math>"), "{rebuilt}");
                }
                Err(_) => refused.push((tex.as_str(), display)),
            }
        }
    }
    // The page never refuses what the converter wrote. The converter refuses
    // some of the good ones, which is its list and not the page's: the page
    // shows each of those as its source. They are 8 today (`\boxed`, `\rule`,
    // `\phantom`, `\mod`, `\ce`, `\tag`, `\color{rgb()}`, `\fbox`), so that a
    // change that refuses more is seen.
    let mut distinct: Vec<&str> = refused.iter().map(|(tex, _)| *tex).collect();
    distinct.sort_unstable();
    distinct.dedup();
    assert!(distinct.len() <= 8, "{distinct:?}");
    for tex in distinct {
        if tex.contains('$') || tex.contains('\n') {
            continue;
        }
        let markdown = format!("before ${tex}$ after\n");
        let page = render(
            &item(),
            &content(&markdown),
            &ImageSizes::new(),
            &Header::default(),
        )
        .expect("a page");
        assert!(
            page.html.contains("<code class=\"math-source\">"),
            "{tex}: {}",
            page.html
        );
        assert!(
            page.html.contains("before ") && page.html.contains(" after"),
            "{tex}"
        );
    }
    // The hostile ones are refused by the converter, or let through by it and
    // then accepted by the page: the page never takes less than it was given
    // and never more than the list.
    let hostile = corpus(include_str!("../fixtures/math/hostile.txt"));
    assert!(hostile.len() >= 69, "{}", hostile.len());
    for tex in &hostile {
        for display in [false, true] {
            if let Ok(mathml) = math::mathml(tex, display) {
                assert!(markup::clean_math(&mathml).is_some(), "{tex:?}: {mathml}");
            }
        }
    }
}

#[test]
fn the_page_takes_the_spans_of_the_highlighter_for_every_language_of_a_sample() {
    let samples = [
        (
            "rust",
            "fn a<'b>(x: &'b str) -> Option<&'b str> { /* c */ Some(x) } // \"<&>\"\n",
        ),
        (
            "python",
            "def f(a: int = 1) -> str:\n    \"\"\"doc <b>\"\"\"\n    return f'{a}' # c\n",
        ),
        (
            "javascript",
            "const a = (x) => `t ${x}` + /re[<]/.test(\"</script>\"); // c\n",
        ),
        (
            "html",
            "<!doctype html><a href=\"x\" onclick='y'>t &amp; <b>u</b></a><script>a<b</script>\n",
        ),
        (
            "css",
            "a > b::before { content: \"<\"; color: #fff } /* c */\n",
        ),
        ("json", "{\"a\": [1, 2.5e3, true, null, \"<x>\"]}\n"),
        ("yaml", "a: &x [1, 2]\nb: *x # c\nc: \"<d>\"\n"),
        ("diff", "--- a\n+++ b\n@@ -1 +1 @@\n-old <b>\n+new &amp;\n"),
        (
            "bash",
            "for f in *.rs; do echo \"$f\" | grep '<x>' > /dev/null; done # c\n",
        ),
        (
            "c",
            "#include <stdio.h>\nint main(void) { return a < b && c > d; } // c\n",
        ),
        ("sql", "SELECT a, 'b<c' FROM t WHERE x <> 1; -- c\n"),
        ("markdown", "# a <b>\n\n* [x](<y>) `z`\n"),
    ];
    for (language, code) in samples {
        let page = render(
            &item(),
            &content(&format!("```{language}\n{code}```\n")),
            &ImageSizes::new(),
            &Header::default(),
        )
        .expect("a page");
        let block = code_of(&page);
        assert_eq!(text_of(block), code, "{language}: {block}");
        assert!(block.contains("<span class=\"hl-"), "{language}: {block}");
        for forbidden in ["<script", "<a ", "<b>", "<img", " on"] {
            assert!(
                !block.contains(forbidden),
                "{language}: {forbidden} in {block}"
            );
        }
    }
}

#[test]
fn an_article_that_is_too_big_is_not_made_into_a_page() {
    let big = "a\n\n".repeat(MAX_MARKDOWN / 3 + 1);
    assert_eq!(
        render(
            &item(),
            &content(&big),
            &ImageSizes::new(),
            &Header::default()
        ),
        Err(ReaderError::Page)
    );
    let fits = "a\n\n".repeat(1_000);
    assert!(render(
        &item(),
        &content(&fits),
        &ImageSizes::new(),
        &Header::default()
    )
    .is_ok());
}

#[test]
fn a_panic_in_the_conversion_is_an_error_of_the_page_and_the_log_says_where_and_not_what() {
    let (result, log) = testing::logged(|| {
        guarded(|| {
            let secret = "SECRET-ARTICLE-TEXT-7731";
            panic!("the text was {secret}");
        })
    });
    assert_eq!(result, Err(ReaderError::Page));
    assert!(!log.contains("SECRET-ARTICLE-TEXT-7731"), "{log}");
    assert!(log.contains("the page of an article panicked"), "{log}");
    assert!(log.contains("page/tests.rs"), "{log}");
}

#[test]
fn what_does_not_panic_is_what_it_gave_and_the_next_panic_is_still_caught() {
    assert_eq!(guarded(|| 7), Ok(7));
    assert_eq!(
        guarded(|| -> u8 { panic!("again") }),
        Err(ReaderError::Page)
    );
    assert_eq!(guarded(|| 8), Ok(8));
    assert!(!MAKING.with(Cell::get));
}

#[test]
fn a_hostile_article_is_a_page_without_anything_that_runs() {
    let hostile = "<script>ran()</script>\n\n<img src=x onerror=ran()>\n\n[x](javascript:ran())\n\n![x](http://127.0.0.1:9/v/x)\n";
    let page = render(
        &item(),
        &content(hostile),
        &ImageSizes::new(),
        &Header::default(),
    )
    .expect("a page");
    for forbidden in [
        "<script",
        "<style",
        " style=",
        " on",
        "javascript:",
        "<iframe",
        "<img",
    ] {
        assert!(!page.html.contains(forbidden), "{forbidden}: {}", page.html);
    }
}

#[test]
fn the_head_has_the_words_that_the_interface_gave() {
    let header = Header {
        source: Some("example.org".to_owned()),
        tile: None,
        author: Some("An <b>Author</b>".to_owned()),
        date: Some("3 May 2026".to_owned()),
        reading_time: Some("5 min".to_owned()),
        tags: vec!["one".to_owned()],
    };
    let page = render(&item(), &content("a"), &ImageSizes::new(), &header).expect("a page");
    assert!(page
        .html
        .contains("<p class=\"reader-source\" dir=\"auto\">example.org</p>"));
    assert!(page
        .html
        .contains("<span class=\"author\" dir=\"auto\">An &lt;b&gt;Author&lt;/b&gt;</span>"));
    assert!(page
        .html
        .contains("<span class=\"dim\" dir=\"auto\">5 min</span>"));
    assert!(page
        .html
        .contains("<span class=\"chip\" dir=\"auto\">one</span>"));
}

#[test]
fn an_image_that_is_not_in_the_map_is_its_alternative_text() {
    let page = render(
        &item(),
        &content("![the alt](https://example.org/a.png)"),
        &ImageSizes::new(),
        &Header::default(),
    )
    .expect("a page");
    assert!(page.html.contains("<p>the alt</p>"), "{}", page.html);
    assert!(!page.html.contains("<img"));
}

#[test]
fn the_bombs_of_the_formulas_are_the_source_in_a_page_that_has_all_its_text() {
    // 2,452 and 8,729 characters of macros that took the process down when
    // the crate was given them (the review of TAR-092): the page has the text
    // before and after, and the formula as its source, at once.
    let started = std::time::Instant::now();
    for bomb in [
        include_str!("../fixtures/math/bombs/membomb.tex"),
        include_str!("../fixtures/math/bombs/stackbomb.tex"),
    ] {
        let bomb = bomb.trim();
        let markdown = format!(
            "# Before\n\nText before ${bomb}$ text after.\n\nAnd before $${bomb}$$ and after.\n\n- an item\n\nThe end.\n"
        );
        let page = render(
            &item(),
            &content(&markdown),
            &ImageSizes::new(),
            &Header::default(),
        )
        .expect("a page");
        for text in [
            "Text before ",
            " text after.",
            "And before ",
            " and after.",
            "an item",
            "The end.",
        ] {
            assert!(page.html.contains(text), "{text}");
        }
        assert_eq!(page.html.matches("<code class=\"math-source\">").count(), 1);
        assert_eq!(page.html.matches("math-source math-display").count(), 1);
        assert!(
            !page.html.contains("<math"),
            "a formula that is a bomb is not MathML"
        );
    }
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}

// --- The pages, as a whole ----------------------------------------------------------

const PT: &str = include_str!("../fixtures/page/article-pt.md");
const EN: &str = include_str!("../fixtures/page/article-en.md");
const AR: &str = include_str!("../fixtures/page/article-ar.md");
const HOSTILE: &str = include_str!("../fixtures/page/hostile-page.md");

/// What a page of the whole generator comes to, kept in `reader/snapshots`
/// under a name that begins with `page_`.
fn snapshot(name: &str, html: &str) {
    insta::with_settings!({
        snapshot_path => "../snapshots",
        prepend_module_to_snapshot => false,
    }, {
        insta::assert_snapshot!(name, html);
    });
}

const ELEMENTS: &[&str] = &[
    "html",
    "head",
    "meta",
    "title",
    "body",
    "article",
    "header",
    "div",
    "p",
    "span",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "a",
    "img",
    "em",
    "strong",
    "del",
    "sub",
    "sup",
    "code",
    "pre",
    "blockquote",
    "ul",
    "ol",
    "li",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "th",
    "td",
    "caption",
    "br",
    "hr",
    "section",
    "math",
    "mrow",
    "mi",
    "mn",
    "mo",
    "mtext",
    "mspace",
    "msup",
    "msub",
    "msubsup",
    "mfrac",
    "msqrt",
    "mroot",
    "munder",
    "mover",
    "munderover",
    "mtable",
    "mtr",
    "mtd",
];
const ATTRIBUTES: &[&str] = &[
    "displaystyle",
    "scriptlevel",
    "symmetric",
    "lang",
    "dir",
    "charset",
    "class",
    "href",
    "rel",
    "data-external",
    "role",
    "id",
    "src",
    "alt",
    "width",
    "height",
    "loading",
    "tabindex",
    "start",
    "colspan",
    "rowspan",
    "align",
    "scope",
    "aria-hidden",
    "xmlns",
    "display",
    "mathvariant",
    "stretchy",
    "largeop",
    "movablelimits",
    "minsize",
    "maxsize",
    "linethickness",
    "depth",
];

/// The elements and the attributes that a whole document has: the closed list
/// of the body (`page/body/tests.rs` checks each value) and what the document
/// adds. The tags are read the way a parser would, with the quotes.
fn assert_only_ours(html: &str) {
    assert!(html.starts_with("<!doctype html>\n"));
    for piece in html.split('<').skip(1) {
        let (tag, _) = piece.split_once('>').expect("a tag ends");
        let name = tag.trim_start_matches('/');
        let name = name.split(|c: char| c.is_whitespace()).next().unwrap_or("");
        if name.starts_with('!') {
            continue;
        }
        assert!(ELEMENTS.contains(&name), "an element off the list: <{tag}>");
        // A close tag has no attributes.
        if tag.starts_with('/') {
            assert_eq!(tag.trim(), format!("/{name}"));
            continue;
        }
        // The names of the attributes, outside the quotes.
        let mut quoted = false;
        let mut word = String::new();
        for character in tag.chars().skip(name.len()) {
            match character {
                '"' => quoted = !quoted,
                _ if quoted => {}
                '=' => {
                    assert!(ATTRIBUTES.contains(&word.as_str()), "{word} in <{tag}>");
                    word.clear();
                }
                c if c.is_whitespace() => {
                    // An attribute with no value.
                    if !word.is_empty() {
                        assert!(ATTRIBUTES.contains(&word.as_str()), "{word} in <{tag}>");
                    }
                    word.clear();
                }
                c => word.push(c),
            }
        }
        if !word.is_empty() && word != "/" {
            assert!(ATTRIBUTES.contains(&word.as_str()), "{word} in <{tag}>");
        }
    }
    for never in ["javascript:", "<script", "<style", "<link"] {
        assert!(!html.contains(never), "{never}");
    }
    // Neither a `data:` nor a `file:` address is the value of anything.
    for (tag, _) in html
        .split('<')
        .skip(1)
        .filter_map(|piece| piece.split_once('>'))
    {
        assert!(
            !tag.contains("=\"data:") && !tag.contains("=\"file:"),
            "{tag}"
        );
    }
}

/// The sizes that the cache would have for these addresses.
fn sizes(known: &[(&str, Option<(u32, u32)>)]) -> ImageSizes {
    known
        .iter()
        .map(|(address, size)| (ImageId::of(address).expect("an id"), *size))
        .collect()
}

fn words(
    source: &str,
    author: &str,
    date: &str,
    reading_time: &str,
    tags: &[&str],
    tile: (&str, usize),
) -> Header {
    Header {
        source: Some(source.to_owned()),
        tile: Some(Tile {
            letter: tile.0.to_owned(),
            color: TileColor::new(tile.1).expect("a colour"),
        }),
        author: Some(author.to_owned()),
        date: Some(date.to_owned()),
        reading_time: Some(reading_time.to_owned()),
        tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
    }
}

fn whole(markdown: &str, language: &str, direction: Option<TextDirection>, title: &str) -> Page {
    let mut content = content(markdown);
    content.language = Some(language.to_owned());
    content.direction = direction;
    let mut item = item();
    item.title = Some(title.to_owned());
    let header = match language {
        "pt" => words(
            "Oficina Aberta",
            "Ana Souza",
            "12 de março de 2026",
            "6 min de leitura",
            &["madeira", "oficina"],
            ("O", 2),
        ),
        "ar" => words(
            "المكتبة",
            "سلمى",
            "١٢ مارس ٢٠٢٦",
            "٣ دقائق",
            &["قراءة"],
            ("م", 4),
        ),
        _ => words(
            "example.org",
            "Sam Rivers",
            "March 12, 2026",
            "4 min read",
            &["data structures", "queues", "audio"],
            ("E", 0),
        ),
    };
    let sizes = sizes(&[
        ("https://example.org/imagens/mesa.png", Some((1600, 900))),
        ("https://example.org/figures/ring.svg", None),
    ]);
    render(&item, &content, &sizes, &header).expect("a page")
}

#[test]
fn page_pt() {
    let page = whole(
        PT,
        "pt",
        Some(TextDirection::LeftToRight),
        "A mesa de nogueira",
    );
    assert_only_ours(&page.html);
    // The image of the cache, with its size; the link to a heading, and the one
    // that goes nowhere; the code, the formulas and the table.
    assert!(page.html.contains("width=\"1600\" height=\"900\""));
    assert!(page.html.contains("<a href=\"#h-medidas\">Medidas</a>"));
    assert!(page.html.contains("<a>rodapé do texto</a>"));
    assert!(page.html.contains("<math display=\"block\">"));
    assert!(page.html.contains("<span class=\"hl-keyword\">fn</span>"));
    assert!(page.html.contains("align=\"center\""));
    snapshot("page_pt", &page.html);
}

#[test]
fn page_en() {
    let page = whole(EN, "en", None, "Notes on a small queue");
    assert_only_ours(&page.html);
    assert!(page.html.contains("dir=\"auto\""));
    assert_eq!(page.direction, TextDirection::LeftToRight);
    snapshot("page_en", &page.html);
}

#[test]
fn page_ar() {
    let page = whole(AR, "ar", Some(TextDirection::RightToLeft), "جدول الأحكام");
    assert_only_ours(&page.html);
    assert!(page
        .html
        .starts_with("<!doctype html>\n<html lang=\"ar\" dir=\"rtl\">"));
    assert_eq!(page.direction, TextDirection::RightToLeft);
    // Code is left to right, in a page that is not.
    assert!(page.html.contains("<pre tabindex=\"0\" dir=\"ltr\">"));
    snapshot("page_ar", &page.html);
}

#[test]
fn page_hostile() {
    let page = whole(HOSTILE, "en", None, "Hostile <script>x()</script> page");
    assert_only_ours(&page.html);
    // The ones that are about the names: the page has none of its own, and the
    // links to its headings go to ours.
    assert!(page.html.contains("id=\"h-createrange\""));
    assert!(page.html.contains("<a href=\"#h-createrange\">a name</a>"));
    assert!(page.html.contains("<a href=\"#h-body\">an id</a>"));
    // The formula that defines a macro is its source, and the text is all there.
    assert!(page.html.contains("<code class=\"math-source\">\\def"));
    assert!(page.html.contains("Done"));
    snapshot("page_hostile", &page.html);
}

// --- A long article -----------------------------------------------------------------

/// An article of about 130 KiB of Markdown (some 18,000 words) with 100 blocks
/// of code in five languages, 400 formulas, 34 tables, 34 images and a note:
/// longer than the articles that a person reads, so that what the page spends
/// on the code and the formulas is the part that shows.
fn long_article() -> (String, usize, usize) {
    use std::fmt::Write as _;

    const CODE: [(&str, &str); 5] = [
        (
            "rust",
            "fn area(width: f64, height: f64) -> f64 {\n    // The box of a page.\n    let side = width.max(height);\n    if side < 1.0 { return 0.0; }\n    width * height\n}\n",
        ),
        (
            "python",
            "def area(width, height):\n    \"\"\"The box of a page.\"\"\"\n    side = max(width, height)\n    if side < 1:\n        return 0\n    return width * height\n",
        ),
        (
            "javascript",
            "const area = (width, height) => {\n  // The box of a page.\n  const side = Math.max(width, height);\n  return side < 1 ? 0 : width * height;\n};\n",
        ),
        (
            "c",
            "double area(double width, double height) {\n    /* The box of a page. */\n    double side = width > height ? width : height;\n    return side < 1.0 ? 0.0 : width * height;\n}\n",
        ),
        (
            "go",
            "func area(width, height float64) float64 {\n\t// The box of a page.\n\tif math.Max(width, height) < 1 {\n\t\treturn 0\n\t}\n\treturn width * height\n}\n",
        ),
    ];
    let mut markdown = String::new();
    let (mut blocks, mut formulas) = (0, 0);
    for n in 0..100 {
        let _ = write!(markdown, "## Section {n}\n\n");
        for _ in 0..3 {
            markdown.push_str(
                "A paragraph of words that goes on, with *emphasis*, a [link](https://example.org/a?b=1&c=2), \
                 some `code` and a note.[^1] It has the length of a paragraph of a long read, and then some more. \
                 Another sentence follows, because paragraphs have more than one. And one more, to be sure.\n\n",
            );
        }
        let (language, code) = CODE[n % CODE.len()];
        let _ = write!(markdown, "```{language}\n{code}```\n\n");
        blocks += 1;
        for k in 0..3 {
            let _ = write!(
                markdown,
                "The value $x_{{{k}}} = \\frac{{a_{n} + {k}}}{{b^2}} + \\sqrt{{{n}}}$ is inline.\n\n"
            );
            formulas += 1;
        }
        let _ = write!(
            markdown,
            "$$\\sum_{{i=0}}^{{{n}}} \\frac{{x^i}}{{i!}} = e^x \\quad \\int_0^1 t^{n}\\,dt$$\n\n"
        );
        formulas += 1;
        if n % 3 == 0 {
            markdown.push_str(
                "| Name | Value | Note |\n| :-- | --: | --- |\n| a | 1 | first |\n| b | 2 | second |\n| c | 3 | third |\n\n",
            );
            let _ = write!(
                markdown,
                "![figure {n}](https://example.org/figure-{n}.png)\n\n"
            );
        }
    }
    markdown.push_str("[^1]: A note.\n");
    (markdown, blocks, formulas)
}

#[test]
fn a_long_article_is_a_page_in_the_time_of_its_budget_and_nothing_of_it_is_cut() {
    let (markdown, blocks, formulas) = long_article();
    let started = std::time::Instant::now();
    let page = super::render(
        &item(),
        &content(&markdown),
        &ImageSizes::new(),
        &Header::default(),
    )
    .expect("a page");
    let elapsed = started.elapsed();
    let highlighted = page.html.matches("<span class=\"hl-").count();
    let converted = page.html.matches("<math").count();
    let sources = page.html.matches("<code class=\"math-source").count();
    println!(
        "{} KiB of Markdown, {blocks} blocks of code and {formulas} formulas: {elapsed:?} \
         ({highlighted} spans, {converted} of MathML, {sources} as source)",
        markdown.len() / 1024
    );
    // Nothing is cut: every block of code and every formula is in the page, as
    // what it became.
    assert_eq!(page.html.matches("<pre ").count(), blocks);
    assert_eq!(converted + sources, formulas);
    assert_eq!(
        page.html.matches("<h2 ").count() + page.html.matches("<h2>").count(),
        100
    );
    assert!(page.html.contains("<section class=\"footnotes\""));
    // The tools have 3 s of an article; the rest of the page is a small part of
    // that, even in a debug build (the limit is for a slow machine).
    assert!(elapsed < Duration::from_secs(30), "{elapsed:?}");
}

#[test]
fn the_code_and_the_formulas_of_an_article_have_three_seconds_together() {
    assert_eq!(BUDGET, Duration::from_secs(3));
}
