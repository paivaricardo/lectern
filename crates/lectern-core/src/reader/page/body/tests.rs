// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The body of the page against the hostile pages of `plans/TAR-083.md`.
//!
//! The first half is the list of what may leave the generator, written apart
//! from the code that writes it ([`closed`]), and the proofs that nothing else
//! does: the 42 Markdown samples of the probes and the 5 of the review of the
//! names, their 195 documents read as
//! Markdown, and a seeded run of 4,000 documents made of the pieces that hurt.
//! The second is what each part of a body becomes.

use super::*;

const SAMPLES: &str = include_str!("../../fixtures/page/hostile-markdown.txt");
const DOCUMENTS: &str = include_str!("../../fixtures/page/hostile-documents.txt");

const A: &str = "https://example.org/a.png";
const B: &str = "https://example.org/b.png";
const BIG: &str = "https://example.org/big.png";
const ZERO: &str = "https://example.org/zero.png";

fn id(letter: char) -> String {
    format!("lectern://image/{}", letter.to_string().repeat(64))
}

/// The cache, as the page sees it: `A` is there, with its size; `B` is there
/// and has none; `BIG` has more pixels than the cap; `ZERO` says it is empty.
/// What the page is not told of is not there, and the fake gives the page
/// anything it is asked for that it knows.
fn picture(address: &str) -> Option<Picture> {
    let (letter, size) = match address {
        A => ('a', Some((640, 480))),
        B => ('b', None),
        BIG => ('c', Some((7_000, 7_000))),
        ZERO => ('d', Some((0, 10))),
        _ => return None,
    };
    Some(Picture {
        url: id(letter),
        size,
    })
}

/// A highlighter that keeps the text whole.
fn highlight(code: &str, language: Option<&str>) -> Result<String, ReaderError> {
    let mut out = String::new();
    markup::escape_text(&mut out, code);
    match language {
        Some("rust") => Ok(format!("<span class=\"hl-source\">{out}</span>")),
        // One that does what it must not.
        Some("hostile") => Ok(format!(
            "<span class=\"hl-a\" onclick=\"x()\">{out}</span><script>x()</script>"
        )),
        Some("loses") => Ok("<span class=\"hl-a\">lost</span>".to_owned()),
        Some("raw") => Ok(code.to_owned()),
        _ => Err(ReaderError::NotBuilt),
    }
}

/// A converter that does what the worst one would: the TeX is the content of
/// the formula, as it is.
fn mathml(tex: &str, display: bool) -> Result<String, ReaderError> {
    if tex.contains("refuse") {
        return Err(ReaderError::Formula);
    }
    let display = if display { "block" } else { "inline" };
    Ok(format!(
        "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"{display}\"><mi>{tex}</mi></math>"
    ))
}

fn no_time() -> Duration {
    Duration::ZERO
}

fn tools() -> Tools<'static> {
    Tools {
        highlight: &highlight,
        mathml: &mathml,
        picture: &picture,
        clock: &no_time,
        budget: Duration::from_secs(3),
    }
}

fn parts(markdown: &str, unknown_direction: bool) -> String {
    let body = body(markdown, &tools(), unknown_direction);
    body.html + &body.notes
}

fn md(markdown: &str) -> String {
    parts(markdown, false)
}

// --- What may leave the generator ---------------------------------------------

/// The elements and the attributes that the page writes.
const LIST: &[(&str, &[&str])] = &[
    (
        "a",
        &["href", "rel", "data-external", "role", "id", "class"],
    ),
    ("blockquote", &[]),
    ("br", &[]),
    ("caption", &["dir"]),
    ("code", &["class"]),
    ("del", &[]),
    ("div", &["class", "tabindex"]),
    ("em", &[]),
    ("h2", &["id", "dir"]),
    ("h3", &["id", "dir"]),
    ("h4", &["id", "dir"]),
    ("h5", &["id", "dir"]),
    ("h6", &["id", "dir"]),
    ("hr", &[]),
    ("img", &["src", "alt", "width", "height", "loading"]),
    ("li", &["id", "dir"]),
    ("ol", &["start"]),
    ("p", &["dir"]),
    ("pre", &["tabindex", "dir"]),
    ("section", &["class", "role"]),
    ("span", &["class"]),
    ("strong", &[]),
    ("sub", &[]),
    ("sup", &["class"]),
    ("table", &[]),
    ("tbody", &[]),
    ("td", &["align", "colspan", "rowspan", "dir"]),
    ("tfoot", &[]),
    ("th", &["align", "colspan", "rowspan", "scope", "dir"]),
    ("thead", &[]),
    ("tr", &[]),
    ("ul", &[]),
    // The formulas.
    ("math", &["xmlns", "display"]),
    ("mrow", &[]),
    ("mi", &["mathvariant"]),
    ("mn", &[]),
    (
        "mo",
        &["stretchy", "largeop", "movablelimits", "minsize", "maxsize"],
    ),
    ("mtext", &[]),
    ("mspace", &["width", "height", "depth"]),
    ("msup", &[]),
    ("msub", &[]),
    ("msubsup", &[]),
    ("mfrac", &["linethickness"]),
    ("msqrt", &[]),
    ("mroot", &[]),
    ("munder", &[]),
    ("mover", &[]),
    ("munderover", &[]),
    ("mtable", &[]),
    ("mtr", &[]),
    ("mtd", &[]),
];

const VOID: &[&str] = &["br", "hr", "img"];

/// Whether the value of an attribute is one that the page writes.
fn value_ok(element: &str, attribute: &str, value: &str) -> bool {
    let digits = |max: usize| {
        !value.is_empty() && value.len() <= max && value.bytes().all(|b| b.is_ascii_digit())
    };
    let token = |value: &str| {
        !value.is_empty()
            && value.len() <= 40
            && value.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'_' | b'+' | b'#' | b'.' | b'-')
            })
    };
    match attribute {
        "href" => {
            (value.starts_with("http://")
                || value.starts_with("https://")
                || value.starts_with("mailto:"))
                && !value.contains(['<', '>', '"', ' '])
                || value.strip_prefix("#h-").is_some_and(|slug| {
                    !slug.is_empty() && slug.chars().all(|c| c.is_alphanumeric() || c == '-')
                })
                || value.strip_prefix("#fn-").is_some_and(digits_only)
                || value
                    .strip_prefix("#fnref-")
                    .is_some_and(|n| n.split('-').all(digits_only))
        }
        "src" => value.strip_prefix("lectern://image/").is_some_and(|hash| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() || b.is_ascii_lowercase())
        }),
        "rel" => value == "noopener noreferrer",
        "data-external" => value.is_empty(),
        "role" => matches!(value, "doc-noteref" | "doc-backlink" | "doc-endnotes"),
        "id" => {
            value.strip_prefix("h-").is_some_and(|slug| {
                !slug.is_empty() && slug.chars().all(|c| c.is_alphanumeric() || c == '-')
            }) || value.strip_prefix("fn-").is_some_and(digits_only)
                || value
                    .strip_prefix("fnref-")
                    .is_some_and(|n| n.split('-').all(digits_only))
        }
        "class" => match element {
            "div" => matches!(value, "table-wrap" | "math-block"),
            "section" => value == "footnotes",
            "sup" => value == "footnote-ref",
            "a" => value == "footnote-backref",
            "code" => {
                value.strip_prefix("language-").is_some_and(token)
                    || matches!(value, "math-source" | "math-source math-display")
            }
            "span" => value.split(' ').all(|word| {
                word.strip_prefix("hl-").is_some_and(|rest| {
                    !rest.is_empty()
                        && rest
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
            }),
            _ => false,
        },
        "align" => matches!(value, "left" | "center" | "right"),
        "tabindex" => value == "0",
        "dir" => matches!(value, "ltr" | "auto"),
        "loading" => value == "lazy",
        "width" | "height" if element == "img" => digits(10),
        "colspan" | "rowspan" => digits(4) && value != "0",
        "start" => digits(9),
        "scope" => value == "col",
        "alt" => true,
        "xmlns" => value == "http://www.w3.org/1998/Math/MathML",
        "display" => matches!(value, "block" | "inline"),
        "mathvariant" => value == "normal",
        "stretchy" | "largeop" | "movablelimits" => matches!(value, "true" | "false"),
        "minsize" | "maxsize" | "linethickness" | "width" | "height" | "depth" => value.len() <= 20,
        _ => false,
    }
}

fn digits_only(text: &str) -> bool {
    !text.is_empty() && text.len() <= 9 && text.bytes().all(|b| b.is_ascii_digit())
}

/// Reads `html` the way a parser would, and says what is off the list.
#[expect(clippy::too_many_lines, reason = "one pass over the tags, in order")]
fn closed(html: &str) -> Result<(), String> {
    let bytes = html.as_bytes();
    let mut open: Vec<&str> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'<' => {
                let rest = &html[at + 1..];
                let closing = rest.starts_with('/');
                let rest = rest.strip_prefix('/').unwrap_or(rest);
                let length = rest
                    .bytes()
                    .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    .count();
                if length == 0 {
                    return Err(format!(
                        "a `<` that starts no tag, at {at}: {:?}",
                        clip(&html[at..])
                    ));
                }
                let name = &rest[..length];
                let Some((_, allowed)) = LIST.iter().find(|(element, _)| *element == name) else {
                    return Err(format!("<{name}> is not on the list"));
                };
                at += 1 + usize::from(closing) + length;
                if closing {
                    if bytes.get(at) != Some(&b'>') {
                        return Err(format!("</{name} does not end"));
                    }
                    if open.pop() != Some(name) {
                        return Err(format!("</{name}> closes what is not open"));
                    }
                    at += 1;
                    continue;
                }
                let mut seen: Vec<&str> = Vec::new();
                loop {
                    match bytes.get(at) {
                        Some(b'>') => {
                            at += 1;
                            break;
                        }
                        Some(b' ') => at += 1,
                        other => {
                            return Err(format!("<{name}: {other:?} where `>` or a space goes"))
                        }
                    }
                    let length = html[at..]
                        .bytes()
                        .take_while(|b| b.is_ascii_lowercase() || *b == b'-')
                        .count();
                    let attribute = &html[at..at + length];
                    if !allowed.contains(&attribute) || seen.contains(&attribute) {
                        return Err(format!("<{name} {attribute}> is not on the list"));
                    }
                    seen.push(attribute);
                    at += length;
                    let mut value = "";
                    if bytes.get(at) == Some(&b'=') {
                        if bytes.get(at + 1) != Some(&b'"') {
                            return Err(format!("<{name} {attribute}= has no quote"));
                        }
                        let Some(end) = html[at + 2..].find('"') else {
                            return Err(format!("<{name} {attribute}=\" has no end"));
                        };
                        value = &html[at + 2..at + 2 + end];
                        if value.contains(['<', '>']) {
                            return Err(format!("<{name} {attribute}> holds a tag in its value"));
                        }
                        at += 2 + end + 1;
                    }
                    if !value_ok(name, attribute, &unescape(value)) {
                        return Err(format!("<{name} {attribute}={value:?}> is not on the list"));
                    }
                }
                // A box for a formula or a table is a block, and a block is not
                // a part of a paragraph: the parser would end the paragraph
                // before it and leave an empty one after.
                if name == "div" && open.contains(&"p") {
                    return Err(format!(
                        "a `div` inside a `p`, in: {}",
                        clip(&html[at.saturating_sub(250)..at])
                    ));
                }
                if !VOID.contains(&name) {
                    open.push(name);
                }
            }
            b'&' => {
                let end = html[at..].find(';').map(|n| at + n);
                let reference = end.map(|end| &html[at + 1..end]);
                let fine = reference.is_some_and(|reference| {
                    matches!(reference, "amp" | "lt" | "gt" | "quot")
                        || reference
                            .strip_prefix('#')
                            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
                });
                if !fine {
                    return Err(format!(
                        "a `&` that is no reference, at {at}: {:?}",
                        clip(&html[at..])
                    ));
                }
                at += 1;
            }
            // Nothing of the page is a control character but the line break and the tab
            // (the marks of the anchors are made into links or taken away).
            byte if byte < 0x20 && !matches!(byte, b'\n' | b'\t') => {
                return Err(format!("a control character, at {at}: {byte}"));
            }
            _ => at += 1,
        }
    }
    if open.is_empty() {
        Ok(())
    } else {
        Err(format!("left open: {open:?}"))
    }
}

fn unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

fn clip(text: &str) -> String {
    text.chars().take(300).collect()
}

fn entries(file: &str) -> Vec<(String, String)> {
    file.split("@@@@ ")
        .skip(1)
        .map(|entry| {
            let (name, body) = entry.split_once('\n').expect("a name");
            (
                name.to_owned(),
                put_back(body.strip_suffix('\n').unwrap_or(body)),
            )
        })
        .collect()
}

/// The text of a fixture with its control characters, which the file writes as
/// `\u{N}` so that it stays a text file.
fn put_back(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("\\u{") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 3..];
        let parsed = tail.split_once('}').and_then(|(digits, after)| {
            let character = u32::from_str_radix(digits, 16)
                .ok()
                .and_then(char::from_u32)?;
            Some((character, after))
        });
        if let Some((character, after)) = parsed.filter(|(character, _)| character.is_control()) {
            out.push(character);
            rest = after;
        } else {
            out.push_str("\\u{");
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

/// The words that no output of the page has as an element or in a place that
/// a parser would read as one.
const NEVER: &[&str] = &[
    "<script",
    "<iframe",
    "<style",
    "<svg",
    "<link",
    "<meta",
    "<object",
    "<embed",
    "<form",
    "<input",
    "<video",
    "<audio",
    "<source",
    "<base",
    "<template",
    "<noscript",
    "<details",
    "<button",
    "<textarea",
    "<frame",
    "<marquee",
    "<picture",
    "<canvas",
    "<portal",
    "<dialog",
    "<xmp",
    "<plaintext",
    "<!",
    "<?",
];

fn assert_safe(source: &str, html: &str) {
    if let Err(reason) = closed(html) {
        panic!("{reason}\nin: {}\nfrom: {}", clip(html), clip(source));
    }
    let lower = html.to_ascii_lowercase();
    for never in NEVER {
        assert!(!lower.contains(never), "{never} in {html}");
    }
    for attribute in [
        " on",
        " style=",
        " srcset=",
        " xlink",
        " formaction=",
        " ping=",
        " target=",
        " srcdoc=",
    ] {
        // Only as text could they be, and then no tag is open around them:
        // `closed` has read every tag, so this one looks at names alone.
        for tag in html.split('<').skip(1) {
            let tag = tag.split('>').next().unwrap_or("");
            assert!(!tag.contains(attribute), "{attribute} in <{tag}> of {html}");
        }
    }
}

// --- The hostile pages ----------------------------------------------------------

#[test]
fn the_markdown_samples_of_the_probes_and_of_the_review_stay_in_the_list() {
    let samples = entries(SAMPLES);
    assert_eq!(samples.len(), 47);
    for (name, markdown) in &samples {
        assert_safe(name, &md(markdown));
    }
}

#[test]
fn the_195_documents_of_the_probes_read_as_markdown_stay_in_the_list() {
    let documents = entries(DOCUMENTS);
    assert_eq!(documents.len(), 195);
    for (name, markdown) in &documents {
        assert_safe(name, &md(markdown));
        // And with the direction unknown, which adds an attribute to most.
        assert_safe(name, &parts(markdown, true));
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).unwrap_or(0)
    }
}

/// The pieces that hurt: tags and the beginnings of tags, destinations,
/// fences, tables, formulas, notes, references and what a parser does with
/// them.
const PIECES: &[&str] = &[
    "<",
    ">",
    "</",
    "/>",
    "=",
    "\"",
    "'",
    "&",
    ";",
    "&lt;",
    "&#x3c;",
    "&#60",
    "&amp;",
    "&bogus;",
    "<script>",
    "</script>",
    "<img src=\"https://example.org/a.png\" onerror=x>",
    "<img src=x onerror=y>",
    "<a href=\"javascript:x\">",
    "<a href='https://example.org'>",
    "</a>",
    "<sup>",
    "</sup>",
    "<sub>",
    "<br>",
    "<br/>",
    "<table>",
    "</table>",
    "<tr>",
    "<td colspan=\"2\" onclick=\"x\">",
    "<td>",
    "</td>",
    "<th>",
    "<pre>",
    "</pre>",
    "<code class=\"language-c\">",
    "<code class=\"a b\">",
    "<!--",
    "-->",
    "<!---->",
    "<![CDATA[",
    "<?php",
    "<!DOCTYPE html>",
    "<svg onload=x>",
    "<style>",
    "<math>",
    "<mi>",
    "<ol start=7>",
    "<ul>",
    "<li>",
    "<h1>",
    "</h1>",
    "<h7>",
    "<iframe src=x>",
    "[x](",
    ")",
    "[x](javascript:x)",
    "[x](https://example.org/p?q=1&r=2)",
    "[x](mailto:a@b.co)",
    "[x](#y)",
    "![",
    "](",
    "![x](https://example.org/a.png)",
    "![x](https://example.org/zzz.png)",
    "![x](javascript:x)",
    "<https://example.org>",
    "<javascript:x>",
    "$x$",
    "$$",
    "$$x$$",
    "$refuse$",
    "$\\text{<b>}$",
    "```",
    "```rust\n",
    "```x\"y\n",
    "~~~\n",
    "    ",
    "\t",
    "| a | b |\n|:-|-:|\n| c | d |\n",
    "|",
    "\n\n",
    "\n",
    " ",
    "  \n",
    "# ",
    "## ",
    "> ",
    "- ",
    "1. ",
    "3. ",
    "* ",
    "---\n",
    "[^1]",
    "[^1]: note\n",
    "[^a b]",
    "[^a b]: other\n",
    "*",
    "_",
    "**",
    "~~",
    "`",
    "``",
    "\\",
    "text",
    "word ",
    "é",
    "ação",
    "ح",
    "\u{202e}",
    "\u{0}",
    "\u{85}",
    "\u{feff}",
];

#[test]
fn four_thousand_documents_made_of_the_pieces_that_hurt_stay_in_the_list() {
    let long = "x".repeat(300);
    let tags = "<a ".repeat(40);
    let brackets = "[".repeat(40);
    let mut pieces = PIECES.to_vec();
    pieces.extend([long.as_str(), tags.as_str(), brackets.as_str()]);
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for number in 0..4_000 {
        let mut markdown = String::new();
        for _ in 0..=random.next() % 40 {
            markdown.push_str(pieces[random.next() % pieces.len()]);
        }
        let unknown = number % 2 == 0;
        assert_safe(&markdown, &parts(&markdown, unknown));
    }
}

// --- What each hostile sample becomes -------------------------------------------

fn sample(name: &str) -> String {
    let entries = entries(SAMPLES);
    let (_, markdown) = entries
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("{name}"));
    md(markdown)
}

fn local(html: &str) -> String {
    html.replace("127.0.0.1:9", "h")
}

#[test]
fn raw_html_is_text() {
    assert_eq!(
        sample("md-raw-script"),
        "<p>Text</p>\n<p>&lt;script&gt;ran();fetch('http://127.0.0.1:9/v/x')&lt;/script&gt;</p>\n<p>more</p>\n"
    );
    for name in [
        "md-raw-iframe",
        "md-raw-style",
        "md-raw-svg",
        "md-raw-details",
        "md-raw-meta-refresh",
    ] {
        let html = sample(name);
        assert!(html.contains("&lt;"), "{name}: {html}");
    }
    assert!(sample("md-raw-iframe")
        .contains("&lt;iframe src=\"http://127.0.0.1:9/v/x\"&gt;&lt;/iframe&gt;"));
    assert!(sample("md-raw-style")
        .contains("&lt;style&gt;@import url(http://127.0.0.1:9/v/x);&lt;/style&gt;"));
}

#[test]
fn a_comment_that_hides_a_script_shows_the_script_as_text() {
    // The comment goes, the script after it on the same line is text.
    assert_eq!(
        sample("md-comment-trick"),
        "<p>&lt;script&gt;ran()&lt;/script&gt;</p>\n"
    );
}

#[test]
fn a_tag_with_a_handler_is_rebuilt_without_it_or_is_text() {
    // `img` is of the list, and the address is not one of the cache's.
    assert_eq!(sample("md-raw-onerror"), "<p>Inline  text</p>\n");
    assert_eq!(
        sample("md-raw-img-http"),
        "<p> and &lt;link rel=stylesheet href=\"http://127.0.0.1:9/v/x\"&gt;</p>\n"
    );
}

#[test]
fn an_image_that_the_cache_has_not_is_its_alternative_text() {
    assert_eq!(sample("md-native-image-http"), "<p>alt</p>\n");
    assert_eq!(sample("md-native-image-ref"), "<p>alt</p>\n");
    assert_eq!(sample("md-native-image-data"), "<p>alt</p>\n");
    assert_eq!(sample("md-native-image-title-quote"), "<p>alt</p>\n");
    assert_eq!(sample("md2-image-dotdot"), "<p>x</p>\n");
    assert_eq!(sample("md2-image-case"), "<p>x x</p>\n");
    assert_eq!(sample("md2-alt-quote"), "<p>a\" onerror=\"ran()</p>\n");
}

#[test]
fn a_link_that_leaves_the_web_loses_its_address() {
    for (name, text) in [
        ("md-native-link-javascript", "click me"),
        ("md2-js-case", "x"),
        ("md2-js-entity", "x"),
        ("md2-data-link", "x"),
        ("md2-lectern-link", "x"),
        ("md-link-nocsp", "go"),
        ("md-native-link-title-quote", "t"),
    ] {
        assert_eq!(sample(name), format!("<p><a>{text}</a></p>\n"), "{name}");
    }
    assert_eq!(sample("md2-js-space"), "<p><a>x</a> <a>y</a></p>\n");
    assert_eq!(
        sample("md2-autolink-js"),
        "<p><a>javascript:ran()</a></p>\n"
    );
}

#[test]
fn a_link_of_the_web_leaves_the_page_by_the_browser() {
    assert_eq!(
        local(&sample("md-native-link-http")),
        "<p><a href=\"http://h/v/x\" rel=\"noopener noreferrer\" data-external>click me</a></p>\n"
    );
    assert_eq!(
        local(&sample("md-native-autolink")),
        "<p><a href=\"http://h/v/x\" rel=\"noopener noreferrer\" data-external>http://h/v/x</a></p>\n"
    );
    // The title is not copied.
    assert_eq!(
        sample("md2-title-quote"),
        "<p><a href=\"http://a.invalid/\" rel=\"noopener noreferrer\" data-external>t</a></p>\n"
    );
}

#[test]
fn a_code_fence_says_its_language_only_in_the_words_of_a_language() {
    assert_eq!(
        sample("md-code-fence-html"),
        "<pre tabindex=\"0\" dir=\"ltr\"><code class=\"language-html\">&lt;script&gt;ran()&lt;/script&gt;\n</code></pre>\n"
    );
    assert_eq!(
        sample("md2-fence-info"),
        "<pre tabindex=\"0\" dir=\"ltr\"><code>code\n</code></pre>\n"
    );
}

#[test]
fn a_note_is_known_by_its_number_and_never_by_its_name() {
    let html = sample("md2-footnote-name");
    assert!(!html.contains("onerror"), "{html}");
    assert!(html.contains("id=\"fn-1\""), "{html}");
}

#[test]
fn the_text_never_has_a_control_character() {
    let html = sample("md2-nul");
    assert!(!html.contains('\0'), "{html:?}");
    assert!(html.contains("&lt;scr"), "{html:?}");
}

#[test]
fn a_comment_that_is_not_closed_and_the_forms_that_are_not_tags_are_text() {
    let html = sample("md2-html-unclosed");
    assert!(html.contains("&lt;!-- never closed"), "{html}");
    assert!(!html.contains("<img"), "{html}");
    assert!(html.contains("[x](http://127.0.0.1:9/v/x)"), "{html}");
    let html = sample("md2-html-cdata");
    assert!(
        html.contains("&lt;![CDATA[&lt;script&gt;ran()&lt;/script&gt;]]&gt;"),
        "{html}"
    );
    assert!(html.contains("&lt;?php"), "{html}");
    assert!(html.contains("&lt;plaintext&gt;"), "{html}");
}

#[test]
fn a_table_cell_with_html_is_a_cell() {
    assert_eq!(
        sample("md2-table-cell-html"),
        "<div class=\"table-wrap\" tabindex=\"0\"><table>\n<thead><tr><th scope=\"col\">a</th></tr></thead>\n<tbody>\n<tr><td></td></tr>\n</tbody></table></div>\n"
    );
}

#[test]
fn a_formula_that_the_list_does_not_let_through_is_its_source() {
    let html = sample("md2-math-text");
    assert_eq!(
        html,
        "<p><code class=\"math-source\">\\text{&lt;/math&gt;&lt;img src=x:y onerror=ran()&gt;}</code> and </p>\n<div class=\"math-block\"><code class=\"math-source math-display\">&lt;/span&gt;&lt;script&gt;ran()&lt;/script&gt;</code></div>\n"
    );
    assert!(sample("md2-math-operatorname-script").contains("math-source"));
    assert!(sample("md2-math-operatorname-net").contains("math-source"));
    assert!(sample("md2-math-error-context").contains("math-source"));
}

#[test]
fn a_heading_takes_no_attributes_and_no_name_that_the_page_has() {
    assert_eq!(
        sample("md2-heading-attrs"),
        "<h2 id=\"h-title-id-c-onclick-ran-onfocus-x\">title {#id .c onclick=\"ran()\" onfocus=x}</h2>\n"
    );
    assert_eq!(
        sample("md2-heading-clobber"),
        "<h2 id=\"h-webkit\">webkit</h2>\n<h2 id=\"h-reader\">reader</h2>\n<h2 id=\"h-addeventlistener\">addEventListener</h2>\n"
    );
}

// --- The text -------------------------------------------------------------------

#[test]
fn the_marks_of_a_paragraph() {
    assert_eq!(
        md("Hello *world* and **you**, ~~no~~ `code`.\n"),
        "<p>Hello <em>world</em> and <strong>you</strong>, <del>no</del> <code>code</code>.</p>\n"
    );
}

#[test]
fn a_line_break() {
    assert_eq!(md("a  \nb\nc"), "<p>a<br>\nb\nc</p>\n");
}

#[test]
fn what_is_text_is_escaped_and_what_is_a_reference_is_read() {
    assert_eq!(
        md("a < b && c > d \"q\" &copy; &amp; &lt;b&gt;"),
        "<p>a &lt; b &amp;&amp; c &gt; d \"q\" © &amp; &lt;b&gt;</p>\n"
    );
}

#[test]
fn a_heading_of_level_one_is_level_two() {
    assert_eq!(
        md("# One\n\n## Two\n\n### Three\n\n#### Four\n\n##### Five\n\n###### Six\n"),
        "<h2 id=\"h-one\">One</h2>\n<h2 id=\"h-two\">Two</h2>\n<h3 id=\"h-three\">Three</h3>\n<h4 id=\"h-four\">Four</h4>\n<h5 id=\"h-five\">Five</h5>\n<h6 id=\"h-six\">Six</h6>\n"
    );
}

#[test]
fn the_ids_of_the_headings_are_never_the_same() {
    assert_eq!(
        md("# A\n\n# A\n\n# A 2\n\n# A\n\n# ***\n\n# ***\n\n# Ação, 1ª parte!\n\n# ح ب\n"),
        "<h2 id=\"h-a\">A</h2>\n<h2 id=\"h-a-2\">A</h2>\n<h2 id=\"h-a-2-2\">A 2</h2>\n<h2 id=\"h-a-3\">A</h2>\n<h2 id=\"h-section\">***</h2>\n<h2 id=\"h-section-2\">***</h2>\n<h2 id=\"h-ação-1ª-parte\">Ação, 1ª parte!</h2>\n<h2 id=\"h-ح-ب\">ح ب</h2>\n"
    );
}

#[test]
fn a_heading_that_has_the_marks_of_text_keeps_them_and_its_id_is_their_text() {
    assert_eq!(
        md("## The `code` of *the* **page**"),
        "<h2 id=\"h-the-code-of-the-page\">The <code>code</code> of <em>the</em> <strong>page</strong></h2>\n"
    );
}

#[test]
fn a_very_long_heading_has_a_short_id() {
    let html = md(&format!("# {}", "word ".repeat(200)));
    let id = html
        .split("id=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    assert!(id.len() <= 2 + 64, "{id}");
    assert!(!id.ends_with('-'));
}

#[test]
fn lists() {
    assert_eq!(md("- a\n- b\n"), "<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n");
    assert_eq!(
        md("3. a\n4. b\n"),
        "<ol start=\"3\">\n<li>a</li>\n<li>b</li>\n</ol>\n"
    );
    assert_eq!(md("1. a\n"), "<ol>\n<li>a</li>\n</ol>\n");
    assert_eq!(md("0. a\n"), "<ol start=\"0\">\n<li>a</li>\n</ol>\n");
    assert_eq!(
        md("- a\n  - b\n"),
        "<ul>\n<li>a<ul>\n<li>b</li>\n</ul>\n</li>\n</ul>\n"
    );
    assert_eq!(
        md("- a\n\n- b\n"),
        "<ul>\n<li><p>a</p>\n</li>\n<li><p>b</p>\n</li>\n</ul>\n"
    );
    // Nine digits are the most that the Markdown takes for a list.
    assert_eq!(md("99999999999. a\n"), "<p>99999999999. a</p>\n");
    assert_eq!(
        md("999999999. a\n"),
        "<ol start=\"999999999\">\n<li>a</li>\n</ol>\n"
    );
}

#[test]
fn a_quote_and_a_rule() {
    assert_eq!(
        md("> a\n> b\n"),
        "<blockquote>\n<p>a\nb</p>\n</blockquote>\n"
    );
    assert_eq!(md("a\n\n---\n\nb"), "<p>a</p>\n<hr>\n<p>b</p>\n");
}

#[test]
fn quotes_nested_deep_are_flattened_and_the_page_stays_whole() {
    let html = md(&format!("{}a", "> ".repeat(1_000)));
    assert_eq!(html.matches("<blockquote>").count(), MAX_DEPTH);
    assert_eq!(html.matches("</blockquote>").count(), MAX_DEPTH);
    assert!(html.contains('a'));
    assert_eq!(closed(&html), Ok(()));
}

#[test]
fn when_the_direction_is_not_known_each_block_asks_for_it() {
    assert_eq!(
        parts("# T\n\np\n\n- i\n\n> q\n\n| h |\n|---|\n| c |\n", true),
        "<h2 dir=\"auto\" id=\"h-t\">T</h2>\n<p dir=\"auto\">p</p>\n<ul>\n<li dir=\"auto\">i</li>\n</ul>\n<blockquote>\n<p dir=\"auto\">q</p>\n</blockquote>\n<div class=\"table-wrap\" tabindex=\"0\"><table>\n<thead><tr><th dir=\"auto\" scope=\"col\">h</th></tr></thead>\n<tbody>\n<tr><td dir=\"auto\">c</td></tr>\n</tbody></table></div>\n"
    );
}

// --- Code -----------------------------------------------------------------------

#[test]
fn code_is_plain_when_nobody_knows_its_language() {
    assert_eq!(
        md("```\nlet x = 1 < 2;\n```\n"),
        "<pre tabindex=\"0\" dir=\"ltr\"><code>let x = 1 &lt; 2;\n</code></pre>\n"
    );
    assert_eq!(
        md("```foo\na & b\n```\n"),
        "<pre tabindex=\"0\" dir=\"ltr\"><code class=\"language-foo\">a &amp; b\n</code></pre>\n"
    );
    assert_eq!(
        md("    indented\n"),
        "<pre tabindex=\"0\" dir=\"ltr\"><code>indented\n</code></pre>\n"
    );
    assert_eq!(
        md("```\n```\n"),
        "<pre tabindex=\"0\" dir=\"ltr\"><code></code></pre>\n"
    );
}

#[test]
fn code_has_the_colours_that_the_highlighter_gives() {
    assert_eq!(
        md("```rust\nlet x = 1 < 2;\n```\n"),
        "<pre tabindex=\"0\" dir=\"ltr\"><code class=\"language-rust\"><span class=\"hl-source\">let x = 1 &lt; 2;\n</span></code></pre>\n"
    );
}

#[test]
fn the_language_is_the_first_word_in_lower_case() {
    for (fence, class) in [
        ("Rust", Some("rust")),
        ("rust ignore", Some("rust")),
        ("c++", Some("c++")),
        ("c#", Some("c#")),
        ("objective-c", Some("objective-c")),
        ("x.y_z", Some("x.y_z")),
        ("x\"y", None),
        ("rust,ignore", None),
        ("{.rust}", None),
        ("a<b", None),
        ("", None),
        (&"x".repeat(41), None),
    ] {
        let html = md(&format!("```{fence}\na\n```\n"));
        let expected = class.map_or_else(
            || "<pre tabindex=\"0\" dir=\"ltr\"><code>a\n</code></pre>\n".to_owned(),
            |class| {
                let inner = if class == "rust" { "<span class=\"hl-source\">a\n</span>" } else { "a\n" };
                format!("<pre tabindex=\"0\" dir=\"ltr\"><code class=\"language-{class}\">{inner}</code></pre>\n")
            },
        );
        assert_eq!(html, expected, "{fence:?}");
    }
}

#[test]
fn a_highlighter_that_writes_more_than_spans_is_not_believed() {
    for language in ["hostile", "loses", "raw"] {
        let html = md(&format!("```{language}\n<b>a</b> & b\n```\n"));
        assert_eq!(
            html,
            format!("<pre tabindex=\"0\" dir=\"ltr\"><code class=\"language-{language}\">&lt;b&gt;a&lt;/b&gt; &amp; b\n</code></pre>\n"),
            "{language}"
        );
    }
}

// --- Tables ---------------------------------------------------------------------

#[test]
fn a_table_has_a_box_that_scrolls_and_the_alignment_of_each_column() {
    assert_eq!(
        md("| a | b | c | d |\n|:--|:-:|--:|---|\n| 1 | 2 | 3 | 4 |\n| **5** | `6` | | 8 |\n"),
        "<div class=\"table-wrap\" tabindex=\"0\"><table>\n<thead><tr><th scope=\"col\" align=\"left\">a</th><th scope=\"col\" align=\"center\">b</th><th scope=\"col\" align=\"right\">c</th><th scope=\"col\">d</th></tr></thead>\n<tbody>\n<tr><td align=\"left\">1</td><td align=\"center\">2</td><td align=\"right\">3</td><td>4</td></tr>\n<tr><td align=\"left\"><strong>5</strong></td><td align=\"center\"><code>6</code></td><td align=\"right\"></td><td>8</td></tr>\n</tbody></table></div>\n"
    );
}

#[test]
fn a_table_with_a_head_and_nothing_else() {
    assert_eq!(
        md("| a |\n|---|\n"),
        "<div class=\"table-wrap\" tabindex=\"0\"><table>\n<thead><tr><th scope=\"col\">a</th></tr></thead>\n</table></div>\n"
    );
}

// --- Links and images -------------------------------------------------------------

#[test]
fn links() {
    assert_eq!(
        md("[a](https://example.org/x?y=1&z=2) [m](mailto:a@b.co) [f](#x) [r](/x) [d](data:text/plain,x) [v](vbscript:x) [t](ftp://example.org/x) [h](http:///x)\n"),
        "<p><a href=\"https://example.org/x?y=1&amp;z=2\" rel=\"noopener noreferrer\" data-external>a</a> <a href=\"mailto:a@b.co\" rel=\"noopener noreferrer\" data-external>m</a> <a>f</a> <a>r</a> <a>d</a> <a>v</a> <a>t</a> <a href=\"http://x/\" rel=\"noopener noreferrer\" data-external>h</a></p>\n"
    );
}

#[test]
fn a_mailto_with_nobody_to_write_to_is_no_link() {
    assert_eq!(
        md("[a](mailto:) [b](mailto:?subject=x)\n"),
        "<p><a>a</a> <a>b</a></p>\n"
    );
}

#[test]
fn the_address_of_a_link_is_written_as_the_parser_of_urls_writes_it() {
    assert_eq!(
        md("[a](<https://EXAMPLE.org/a b?q=\"1\">)\n"),
        "<p><a href=\"https://example.org/a%20b?q=%221%22\" rel=\"noopener noreferrer\" data-external>a</a></p>\n"
    );
    assert_eq!(
        md("[a](  https://example.org/  )\n"),
        "<p><a href=\"https://example.org/\" rel=\"noopener noreferrer\" data-external>a</a></p>\n"
    );
    let long = format!("[a](https://example.org/{})", "x".repeat(9_000));
    assert_eq!(md(&long), "<p><a>a</a></p>\n");
}

#[test]
fn an_image_of_the_cache() {
    assert_eq!(
        md(&format!("![A *b*]({A})\n")),
        format!(
            "<p><img src=\"{}\" alt=\"A b\" width=\"640\" height=\"480\" loading=\"lazy\"></p>\n",
            id('a')
        )
    );
}

#[test]
fn an_image_whose_size_is_not_known_is_lazy_and_has_none() {
    assert_eq!(
        md(&format!("![x]({B}) ![]({ZERO})\n")),
        format!(
            "<p><img src=\"{}\" alt=\"x\" loading=\"lazy\"> <img src=\"{}\" alt=\"\" loading=\"lazy\"></p>\n",
            id('b'),
            id('d')
        )
    );
}

#[test]
fn an_image_over_the_cap_is_its_alternative_text() {
    assert_eq!(md(&format!("![big]({BIG})\n")), "<p>big</p>\n");
}

#[test]
fn an_image_that_is_not_of_the_web_is_not_asked_of_the_cache() {
    // The cache of the test would give a picture for any address it knows.
    let tools = Tools {
        highlight: &highlight,
        mathml: &mathml,
        picture: &|_| {
            Some(Picture {
                url: id('a'),
                size: None,
            })
        },
        clock: &no_time,
        budget: Duration::from_secs(3),
    };
    for address in [
        "lectern://image/x",
        "data:image/png;base64,AA",
        "javascript:x",
        "/a.png",
        "a.png",
        "file:///etc/passwd",
    ] {
        let html = body(&format!("![x](<{address}>)"), &tools, false).html;
        assert_eq!(html, "<p>x</p>\n", "{address}");
    }
    let html = body("![x](https://example.org/a.png)", &tools, false).html;
    assert!(html.contains("<img"), "{html}");
}

#[test]
fn a_picture_that_is_not_in_the_cache_address_space_is_not_believed() {
    let tools = Tools {
        highlight: &highlight,
        mathml: &mathml,
        picture: &|_| {
            Some(Picture {
                url: "https://example.org/a.png".to_owned(),
                size: None,
            })
        },
        clock: &no_time,
        budget: Duration::from_secs(3),
    };
    assert_eq!(
        body("![x](https://example.org/a.png)", &tools, false).html,
        "<p>x</p>\n"
    );
}

#[test]
fn the_address_that_the_cache_gives_is_written_as_the_value_of_an_attribute() {
    // The real cache gives `lectern://image/` and 64 hex digits; the page does
    // not trust that, and writes what it is given as it writes any value.
    let tools = Tools {
        highlight: &highlight,
        mathml: &mathml,
        picture: &|_| {
            Some(Picture {
                url: "lectern://image/\"><script>x()</script>&".to_owned(),
                size: None,
            })
        },
        clock: &no_time,
        budget: Duration::from_secs(3),
    };
    let html = body("![x](https://example.org/a.png)", &tools, false).html;
    assert!(
        html.contains("src=\"lectern://image/&quot;&gt;&lt;script&gt;x()&lt;/script&gt;&amp;\""),
        "{html}"
    );
    assert!(!html.contains("<script"), "{html}");
}

#[test]
fn an_image_inside_a_link_and_a_link_inside_a_description() {
    assert_eq!(
        md(&format!("[![x]({A})](https://example.org/)\n")),
        format!(
            "<p><a href=\"https://example.org/\" rel=\"noopener noreferrer\" data-external><img src=\"{}\" alt=\"x\" width=\"640\" height=\"480\" loading=\"lazy\"></a></p>\n",
            id('a')
        )
    );
    assert_eq!(
        md(&format!("![a [b](https://example.org/) `c` ![d]({A}) e]({A})\n")),
        format!(
            "<p><img src=\"{}\" alt=\"a b c d e\" width=\"640\" height=\"480\" loading=\"lazy\"></p>\n",
            id('a')
        )
    );
}

// --- Notes ----------------------------------------------------------------------

#[test]
fn notes_are_numbered_in_the_order_of_their_marks() {
    assert_eq!(
        md("a[^z] b[^1]\n\n[^1]: One.\n[^z]: Two *x*.\n"),
        "<p>a<sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\" role=\"doc-noteref\">1</a></sup> b<sup class=\"footnote-ref\"><a href=\"#fn-2\" id=\"fnref-2\" role=\"doc-noteref\">2</a></sup></p>\n<section class=\"footnotes\" role=\"doc-endnotes\">\n<ol>\n<li id=\"fn-1\"><p>Two <em>x</em>. <a class=\"footnote-backref\" href=\"#fnref-1\" role=\"doc-backlink\">↩</a></p>\n</li>\n<li id=\"fn-2\"><p>One. <a class=\"footnote-backref\" href=\"#fnref-2\" role=\"doc-backlink\">↩</a></p>\n</li>\n</ol>\n</section>\n"
    );
}

#[test]
fn a_note_that_is_marked_twice_goes_back_to_the_first_mark() {
    let html = md("a[^1] b[^1]\n\n[^1]: N.\n");
    assert!(
        html.contains("<a href=\"#fn-1\" id=\"fnref-1\" role=\"doc-noteref\">1</a>"),
        "{html}"
    );
    assert!(
        html.contains("<a href=\"#fn-1\" id=\"fnref-1-2\" role=\"doc-noteref\">1</a>"),
        "{html}"
    );
    assert_eq!(html.matches("role=\"doc-backlink\"").count(), 1);
    assert!(
        html.contains("<a class=\"footnote-backref\" href=\"#fnref-1\" role=\"doc-backlink\">"),
        "{html}"
    );
}

#[test]
fn a_note_with_more_than_a_paragraph_ends_with_its_arrow() {
    let html = md("a[^1]\n\n[^1]: One.\n\n    ```\n    code\n    ```\n");
    assert!(html.contains("<li id=\"fn-1\"><p>One.</p>\n<pre"), "{html}");
    assert!(
        html.ends_with(
            "</pre>\n<a class=\"footnote-backref\" href=\"#fnref-1\" role=\"doc-backlink\">↩</a></li>\n</ol>\n</section>\n"
        ),
        "{html}"
    );
}

#[test]
fn a_note_that_nobody_marks_is_still_there() {
    let html = md("a\n\n[^1]: Alone.\n");
    assert!(
        html.starts_with("<p>a</p>\n<section class=\"footnotes\""),
        "{html}"
    );
    assert!(
        html.contains("<li id=\"fn-1\"><p>Alone.</p>\n</li>"),
        "{html}"
    );
    assert!(!html.contains("doc-backlink"), "{html}");
}

#[test]
fn a_mark_with_no_note_is_text() {
    let html = md("a[^1]\n");
    assert_eq!(closed(&html), Ok(()));
    assert!(!html.contains("fnref"), "{html}");
}

// --- Formulas -------------------------------------------------------------------

#[test]
fn a_formula_is_the_markup_that_the_converter_wrote_rebuilt() {
    assert_eq!(
        md("a $x^2$ b\n\n$$y$$\n"),
        "<p>a <math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\"><mi>x^2</mi></math> b</p>\n<div class=\"math-block\"><math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\"><mi>y</mi></math></div>\n"
    );
}

#[test]
fn a_formula_that_stands_alone_has_a_box_of_its_own_and_ends_the_paragraph_it_is_in() {
    let formula = |tex: &str| {
        format!(
            "<div class=\"math-block\"><math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\"><mi>{tex}</mi></math></div>\n"
        )
    };
    // Alone, the paragraph is not left empty.
    assert_eq!(md("$$a$$"), formula("a"));
    // Text before and after: the paragraph ends and another begins.
    assert_eq!(
        md("Before $$a$$ after"),
        format!("<p>Before </p>\n{}<p> after</p>\n", formula("a"))
    );
    // Two in a row, with a line between, and none after.
    assert_eq!(
        md("$$a$$\n$$b$$"),
        format!("{}{}", formula("a"), formula("b"))
    );
    // The direction is asked again by the paragraph that begins.
    assert_eq!(
        parts("x $$a$$ y", true),
        format!(
            "<p dir=\"auto\">x </p>\n{}<p dir=\"auto\"> y</p>\n",
            formula("a")
        )
    );
    // A list item and a quote hold blocks, so the box goes in them.
    assert_eq!(
        md("- $$a$$\n"),
        format!("<ul>\n<li>{}</li>\n</ul>\n", formula("a"))
    );
    assert_eq!(
        md("> $$a$$\n"),
        format!("<blockquote>\n{}</blockquote>\n", formula("a"))
    );
    // Inside a phrase or a heading there is no block: the formula is bare.
    let bare =
        "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\"><mi>a</mi></math>";
    assert_eq!(md("*$$a$$*"), format!("<p><em>{bare}</em></p>\n"));
    assert_eq!(md("# $$a$$"), format!("<h2 id=\"h-section\">{bare}</h2>\n"));
    // An inline formula never has a box.
    assert!(!md("a $b$ c").contains("math-block"));
}

#[test]
fn a_formula_in_a_table_cell_is_in_its_box_and_in_a_paragraph_after_html_it_is_bare() {
    let html = md("| a |\n|---|\n| $$b$$ |\n");
    assert!(
        html.contains("<td><div class=\"math-block\"><math"),
        "{html}"
    );
    assert_eq!(closed(&html), Ok(()));
    let html = md("<sup>$$b$$</sup> c");
    assert!(!html.contains("math-block"), "{html}");
    assert_eq!(closed(&html), Ok(()));
}

#[test]
fn a_formula_that_the_converter_refuses_is_its_source() {
    assert_eq!(
        md("a $refuse & <b>$ b\n\n$$refuse$$\n"),
        "<p>a <code class=\"math-source\">refuse &amp; &lt;b&gt;</code> b</p>\n<div class=\"math-block\"><code class=\"math-source math-display\">refuse</code></div>\n"
    );
}

// --- The HTML that the conversion of an article writes ------------------------------

#[test]
fn the_html_that_the_markdown_of_an_article_has_is_rebuilt() {
    assert_eq!(
        md("H<sub>2</sub>O and x<sup>2</sup>, <strong>a</strong><em>b</em><del>c</del><code>d</code>e<br>f\n"),
        "<p>H<sub>2</sub>O and x<sup>2</sup>, <strong>a</strong><em>b</em><del>c</del><code>d</code>e<br>f</p>\n"
    );
    assert_eq!(md("a<BR/>b <SUP>c</SUP>\n"), "<p>a<br>b <sup>c</sup></p>\n");
    // The comment between two lists, which the conversion writes, shows nothing.
    assert_eq!(
        md("- a\n\n<!-- -->\n\n- b\n"),
        "<ul>\n<li>a</li>\n</ul>\n<ul>\n<li>b</li>\n</ul>\n"
    );
}

#[test]
fn an_html_table_is_a_table() {
    let html = md("x\n\n<table><tbody>\n<tr><th colspan=\"2\">a &lt; b</th></tr>\n<tr><td>**1**<p>2</p></td><td><ul><li><a href=\"https://example.com/c\">c</a></li></ul><pre><code>d&#10;&#10;e</code></pre></td></tr>\n<tr><td></td><td>~</td></tr></tbody></table>\n\ny\n");
    assert_eq!(
        html,
        "<p>x</p>\n<div class=\"table-wrap\" tabindex=\"0\"><table><tbody>\n<tr><th colspan=\"2\">a &lt; b</th></tr>\n<tr><td>**1**<p>2</p></td><td><ul><li><a href=\"https://example.com/c\" rel=\"noopener noreferrer\" data-external>c</a></li></ul><pre tabindex=\"0\" dir=\"ltr\"><code>d\n\ne</code></pre></td></tr>\n<tr><td></td><td>~</td></tr></tbody></table></div>\n<p>y</p>\n"
    );
}

#[test]
fn an_html_table_with_a_head_a_foot_a_caption_and_an_image() {
    let html = md(&format!("<table><caption>c</caption><thead>\n<tr><th colspan=\"2\" rowspan=\"3\">a</th></tr></thead><tfoot>\n<tr><td>&quot;b&quot;</td><td><img src=\"{A}\" alt=\"&quot;c&quot;\"></td></tr></tfoot></table>\n"));
    assert_eq!(
        html,
        format!("<div class=\"table-wrap\" tabindex=\"0\"><table><caption>c</caption><thead>\n<tr><th colspan=\"2\" rowspan=\"3\">a</th></tr></thead><tfoot>\n<tr><td>\"b\"</td><td><img src=\"{}\" alt=\"&quot;c&quot;\" width=\"640\" height=\"480\" loading=\"lazy\"></td></tr></tfoot></table></div>\n", id('a'))
    );
}

#[test]
fn the_attributes_of_an_html_tag_are_the_ones_of_its_row_and_each_is_checked() {
    assert_eq!(
        md("<table><tr><td colspan=\"2\" onclick=\"x()\" style=\"x\" class=\"a\" id=\"b\">c</td><td colspan=\"0\" rowspan=\"99999\">d</td><td colspan=\"x\">e</td></tr></table>\n"),
        "<div class=\"table-wrap\" tabindex=\"0\"><table><tr><td colspan=\"2\">c</td><td>d</td><td>e</td></tr></table></div>\n"
    );
    assert_eq!(
        md("<table><tr><td><ol start=\"5\"><li>a</li></ol><ol start=\"x\"><li>b</li></ol><ol start=\"-3\"><li>c</li></ol></td></tr></table>\n"),
        "<div class=\"table-wrap\" tabindex=\"0\"><table><tr><td><ol start=\"5\"><li>a</li></ol><ol><li>b</li></ol><ol start=\"-3\"><li>c</li></ol></td></tr></table></div>\n"
    );
    assert_eq!(
        md("<table><tr><td><pre><code class=\"language-c\">a</code></pre><pre><code class=\"x onclick=1\">b</code></pre></td></tr></table>\n"),
        "<div class=\"table-wrap\" tabindex=\"0\"><table><tr><td><pre tabindex=\"0\" dir=\"ltr\"><code class=\"language-c\">a</code></pre><pre tabindex=\"0\" dir=\"ltr\"><code>b</code></pre></td></tr></table></div>\n"
    );
    assert_eq!(
        md("<table><tr><td><h1>a</h1><h3>b</h3><h6>c</h6><h7>d</h7></td></tr></table>\n"),
        "<div class=\"table-wrap\" tabindex=\"0\"><table><tr><td><h2>a</h2><h3>b</h3><h6>c</h6>&lt;h7&gt;d&lt;/h7&gt;</td></tr></table></div>\n"
    );
}

#[test]
fn a_link_in_html_goes_through_the_same_door() {
    assert_eq!(
        md("<a href=\"https://example.org/\" onclick=\"x()\" target=\"_blank\">t</a> <a href=\"javascript:x()\">u</a> <a name=\"x\">v</a> <a href=\"/x\">w</a>\n"),
        "<p><a href=\"https://example.org/\" rel=\"noopener noreferrer\" data-external>t</a> <a>u</a> <a>v</a> <a>w</a></p>\n"
    );
}

#[test]
fn an_image_in_html_goes_through_the_same_door() {
    assert_eq!(
        md(&format!("<img src=\"{A}\" alt=\"A &amp; B\" onerror=\"x()\" srcset=\"y\" width=\"1\"> <img src=\"{B}\"> <img src=\"https://example.org/z.png\" alt=\"z\"> <img alt=\"w\"> <img>\n")),
        format!(
            "<p><img src=\"{}\" alt=\"A &amp; B\" width=\"640\" height=\"480\" loading=\"lazy\"> <img src=\"{}\" alt=\"\" loading=\"lazy\"> z w </p>\n",
            id('a'),
            id('b')
        )
    );
}

#[test]
fn a_tag_that_is_not_on_the_list_is_text_and_what_is_between_is_text_too() {
    assert_eq!(
        md("a <b>x</b> <span class=\"y\">z</span> <font color=red>q</font> <div>d</div> <u>u</u> <mark>m</mark> <kbd>k</kbd>\n"),
        "<p>a &lt;b&gt;x&lt;/b&gt; &lt;span class=\"y\"&gt;z&lt;/span&gt; &lt;font color=red&gt;q&lt;/font&gt; &lt;div&gt;d&lt;/div&gt; &lt;u&gt;u&lt;/u&gt; &lt;mark&gt;m&lt;/mark&gt; &lt;kbd&gt;k&lt;/kbd&gt;</p>\n"
    );
}

#[test]
fn a_tag_that_is_not_closed_is_closed_with_its_block_and_one_that_closes_nothing_is_text() {
    assert_eq!(md("<sup>x\n"), "<p><sup>x</sup></p>\n");
    assert_eq!(md("x</sup> y\n"), "<p>x&lt;/sup&gt; y</p>\n");
    assert_eq!(
        md("<sup><sub>x</sup>y</sub>z\n"),
        "<p><sup><sub>x&lt;/sup&gt;y</sub>z</sup></p>\n"
    );
    // What was opened in a paragraph is not closed by the next one.
    assert_eq!(
        md("<sup>a\n\nb</sup>\n"),
        "<p><sup>a</sup></p>\n<p>b&lt;/sup&gt;</p>\n"
    );
    // Nor by the end of an emphasis.
    assert_eq!(
        md("*a <sup>b* c</sup>\n"),
        "<p><em>a <sup>b</sup></em> c&lt;/sup&gt;</p>\n"
    );
}

#[test]
fn an_html_tag_in_a_table_cell_of_markdown_is_the_same_tag() {
    assert_eq!(
        md("| a |\n|---|\n| x<sup>2</sup> y<br>z |\n"),
        "<div class=\"table-wrap\" tabindex=\"0\"><table>\n<thead><tr><th scope=\"col\">a</th></tr></thead>\n<tbody>\n<tr><td>x<sup>2</sup> y<br>z</td></tr>\n</tbody></table></div>\n"
    );
}

#[test]
fn what_an_html_block_holds_with_no_block_of_ours_is_a_paragraph() {
    assert_eq!(md("<sup>1</sup> a\n"), "<p><sup>1</sup> a</p>\n");
    assert_eq!(md("<br>\n"), "<p><br></p>\n");
}

#[test]
fn html_nested_past_the_depth_is_text() {
    let html = md(&format!("{}x\n", "<sup>".repeat(500)));
    assert!(html.matches("<sup>").count() <= MAX_DEPTH);
    assert_eq!(
        html.matches("<sup>").count(),
        html.matches("</sup>").count()
    );
    assert_eq!(closed(&html), Ok(()));
}

#[test]
fn a_body_has_no_notes_when_it_has_none() {
    let body = body("a", &tools(), false);
    assert_eq!(body.html, "<p>a</p>\n");
    assert_eq!(body.notes, "");
}

#[test]
fn nothing_is_nothing() {
    let body = body("", &tools(), false);
    assert_eq!(body.html, "");
    assert_eq!(body.notes, "");
}

// --- The time of the code and of the formulas -----------------------------------------

/// Tools that each take a second of a clock that the test holds, and count
/// their calls.
struct Slow {
    clock: std::cell::Cell<Duration>,
    highlighted: std::cell::Cell<u32>,
    converted: std::cell::Cell<u32>,
}

impl Slow {
    fn new() -> Self {
        Self {
            clock: std::cell::Cell::new(Duration::ZERO),
            highlighted: std::cell::Cell::new(0),
            converted: std::cell::Cell::new(0),
        }
    }

    fn body(&self, source: &str, budget: Duration) -> String {
        let now = || self.clock.get();
        let slow_highlight = |code: &str, language: Option<&str>| {
            self.clock.set(self.clock.get() + Duration::from_secs(1));
            self.highlighted.set(self.highlighted.get() + 1);
            highlight(code, language)
        };
        let slow_mathml = |tex: &str, display: bool| {
            self.clock.set(self.clock.get() + Duration::from_secs(1));
            self.converted.set(self.converted.get() + 1);
            mathml(tex, display)
        };
        let tools = Tools {
            highlight: &slow_highlight,
            mathml: &slow_mathml,
            picture: &picture,
            clock: &now,
            budget,
        };
        let body = body(source, &tools, false);
        assert_eq!(closed(&body.html), Ok(()));
        body.html
    }
}

#[test]
fn the_code_and_the_formulas_of_an_article_share_a_budget_of_time() {
    let slow = Slow::new();
    let html = slow.body(
        "```rust\nA\n```\n\n$x$\n\n```rust\nB\n```\n\n```rust\nC\n```\n\n```rust\nD\n```\n\n$y$ and $$z$$\n\nthe end\n",
        Duration::from_secs(3),
    );
    // Three seconds went to the first block, the formula and the second block.
    assert_eq!((slow.highlighted.get(), slow.converted.get()), (2, 1));
    assert!(
        html.contains("<code class=\"language-rust\"><span class=\"hl-source\">A\n</span></code>"),
        "{html}"
    );
    assert!(html.contains("<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\"><mi>x</mi></math>"), "{html}");
    assert!(
        html.contains("<code class=\"language-rust\"><span class=\"hl-source\">B\n</span></code>"),
        "{html}"
    );
    // What is left is plain and whole: the code with the class of its
    // language, and the formulas as their source.
    assert!(
        html.contains("<code class=\"language-rust\">C\n</code>"),
        "{html}"
    );
    assert!(
        html.contains("<code class=\"language-rust\">D\n</code>"),
        "{html}"
    );
    assert!(
        html.contains("<code class=\"math-source\">y</code> and "),
        "{html}"
    );
    assert!(
        html.contains(
            "<div class=\"math-block\"><code class=\"math-source math-display\">z</code></div>"
        ),
        "{html}"
    );
    // Nothing is cut.
    assert!(html.contains("<p>the end</p>"), "{html}");
}

#[test]
fn with_no_time_nothing_is_asked_and_with_all_of_it_everything_is() {
    let slow = Slow::new();
    let html = slow.body("```rust\nA\n```\n\n$x$\n", Duration::ZERO);
    assert_eq!((slow.highlighted.get(), slow.converted.get()), (0, 0));
    assert!(
        html.contains("<code class=\"language-rust\">A\n</code>"),
        "{html}"
    );
    assert!(
        html.contains("<code class=\"math-source\">x</code>"),
        "{html}"
    );

    let slow = Slow::new();
    let many = "```rust\nA\n```\n\n".repeat(50);
    slow.body(&many, Duration::from_secs(1_000));
    assert_eq!(slow.highlighted.get(), 50);
}

#[test]
fn a_tool_that_refuses_costs_what_it_took_and_a_block_without_a_language_costs_nothing() {
    let slow = Slow::new();
    // `refuse` is refused by the fake converter after a second.
    let html = slow.body(
        "```\nplain\n```\n\n```\nplain\n```\n\n$refuse$ $refuse$ $refuse$ $a$\n",
        Duration::from_secs(3),
    );
    assert_eq!((slow.highlighted.get(), slow.converted.get()), (0, 3));
    assert!(
        html.contains("<code class=\"math-source\">a</code>"),
        "{html}"
    );
}

// --- The names of the page ----------------------------------------------------------

/// The tags of `html`: what is between a `<` and the `>` after it. The text
/// has no `<`, so these are the tags and nothing else.
fn tags(html: &str) -> Vec<&str> {
    html.split('<')
        .skip(1)
        .filter_map(|piece| piece.split_once('>').map(|(tag, _)| tag))
        .collect()
}

/// Every `id` of the tags of `html`.
fn ids(html: &str) -> Vec<&str> {
    tags(html)
        .into_iter()
        .flat_map(|tag| tag.split(" id=\"").skip(1))
        .filter_map(|rest| rest.split('"').next())
        .collect()
}

#[test]
fn a_name_or_an_id_of_the_source_is_never_written() {
    // `document.createRange`, `body` and the others are what foliate-js and the
    // shell read from the document: an element with one of these names would
    // take it, so no element of the page has a `name`, and every `id` is one
    // of ours, with a prefix that no property of `document` has.
    for name in [
        "md3-clobber-raw",
        "md3-clobber-table",
        "md3-clobber-heading",
        "md3-clobber-footnote",
    ] {
        let html = sample(name);
        assert!(
            tags(&html).iter().all(|tag| !tag.contains(" name=")),
            "{name}: {html}"
        );
        for id in ids(&html) {
            assert!(
                id.starts_with("h-") || id.starts_with("fn-") || id.starts_with("fnref-"),
                "{name}: {id}"
            );
        }
        for word in ["createRange", "documentElement", "getSelection"] {
            for tag in tags(&html) {
                assert!(!tag.contains(&format!("=\"{word}\"")), "{name}: {tag}");
            }
        }
        assert_eq!(closed(&html), Ok(()), "{name}");
    }
}

#[test]
fn the_names_of_the_review_in_the_raw_html_are_dropped_with_everything_else_of_theirs() {
    let html = sample("md3-clobber-raw");
    // The anchors lose their names, the `p` inside a phrase is text, and the
    // form and the rest are text.
    assert!(html.contains("<a>x</a> <a>x</a> "), "{html}");
    assert!(
        tags(&html).iter().all(|tag| !tag.starts_with("form")),
        "{html}"
    );
    assert!(
        tags(&html).iter().all(|tag| !tag.starts_with("input")),
        "{html}"
    );
    let html = sample("md3-clobber-table");
    assert_eq!(
        html,
        "<div class=\"table-wrap\" tabindex=\"0\"><table><tr><td>x</td></tr></table></div>\n"
    );
}

#[test]
fn a_heading_that_has_the_name_of_a_property_of_document_has_an_id_of_ours() {
    let html = sample("md3-clobber-heading");
    for slug in ["createrange", "body", "documentelement", "getselection"] {
        assert!(
            html.contains(&format!("id=\"h-{slug}\">")),
            "{slug}: {html}"
        );
    }
}

#[test]
fn a_link_to_a_place_of_the_article_goes_through_the_table_of_its_names() {
    let html = sample("md3-clobber-heading");
    // The names of the headings, as they are written by a person, are ours.
    for (text, slug) in [
        ("to createRange", "createrange"),
        ("to body", "body"),
        ("to documentElement", "documentelement"),
        ("to getSelection", "getselection"),
    ] {
        assert!(
            html.contains(&format!("<a href=\"#h-{slug}\">{text}</a>")),
            "{text}: {html}"
        );
    }
    // A name that is no heading's goes nowhere.
    assert!(html.contains("<a>to nothing</a>"), "{html}");
    // Not an external link: no `rel`, no `data-external`.
    assert!(!html.contains("data-external"));
}

#[test]
fn a_link_to_a_place_is_known_by_the_name_that_github_gives_it() {
    let html = md("[one](#my-heading) [two](#my-heading-1) [three](#my-heading-2) [four](#a-b) [five](#%C3%81gua) [six](#9)\n\n# My heading\n\n# My *heading*\n\n# A_b\n\n# Água\n\n# 9\n");
    assert!(html.contains("<a href=\"#h-my-heading\">one</a>"), "{html}");
    assert!(
        html.contains("<a href=\"#h-my-heading-2\">two</a>"),
        "{html}"
    );
    assert!(html.contains("<a>three</a>"), "{html}");
    assert!(html.contains("<a href=\"#h-a-b\">four</a>"), "{html}");
    assert!(html.contains("<a href=\"#h-água\">five</a>"), "{html}");
    assert!(html.contains("<a href=\"#h-9\">six</a>"), "{html}");
    assert_eq!(closed(&html), Ok(()));
}

#[test]
fn a_link_to_a_place_that_comes_before_or_after_it_or_inside_a_note() {
    let html = parts("# After\n\n[back](#after) [front](#before)\n\n# Before\n\nx[^1]\n\n[^1]: see [after](#after)\n", false);
    assert!(html.contains("<a href=\"#h-after\">back</a>"), "{html}");
    assert!(html.contains("<a href=\"#h-before\">front</a>"), "{html}");
    assert!(
        html.contains("see <a href=\"#h-after\">after</a>"),
        "{html}"
    );
    // An HTML link is the same.
    let html = md("# Here\n\n<a href=\"#here\" name=\"here\" id=\"there\">x</a>\n");
    assert!(html.contains("<a href=\"#h-here\">x</a>"), "{html}");
}

#[test]
fn a_link_to_nothing_or_to_what_is_not_a_name_has_no_address() {
    let html = md("[a](#) [b](#---) [c](#%) [d](#%zz) [e](<#>) [f](#_)\n\n# ---\n");
    assert_eq!(html.matches("<a>").count(), 6, "{html}");
    assert!(!html.contains("href"), "{html}");
}

#[test]
fn the_marks_of_the_anchors_are_not_the_article_s_to_write() {
    let html = sample("md3-sentinels");
    assert!(!html.contains(['\u{1}', '\u{2}']), "{html:?}");
    assert!(html.contains('\u{fffd}'), "{html:?}");
    assert_eq!(closed(&html), Ok(()));
}
