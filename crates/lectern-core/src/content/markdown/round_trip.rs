// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Random pages, turned into Markdown and read back by a Markdown parser:
//! whatever a page shows must be read in the same order, under the same
//! marks, in the same links and in the same blocks, with a space, a new line
//! or a new block between the same things. The descriptions of the images are
//! compared too.
//!
//! What is not compared: how many spaces there are, also in code; whether the
//! lines of a cell were blocks; which marks a formula and an image are under,
//! but for links; and the language of code.
//!
//! A page is written at the same time as what is expected of it. Its text is
//! made of pieces that mean something to Markdown, which is where a
//! converter goes wrong. The pages are the same on every run.
//!
//! What such pages found is what they are kept for: a `~~` beside a tilde of
//! the text; asterisks meant to open a mark, read as the end of another; a
//! list that does not start at 1, read as the text before it; and a link at
//! the start of a paragraph, read as the definition of an address. The last
//! is too rare for this few pages, and has a test of its own.

use std::fmt::Write;

use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};
use url::Url;

use super::{balance::balance, options, Markdown};

/// Something a page shows: a character, an image by its address and its
/// description, a formula, a reference to a footnote, a rule, or the start of
/// an item of a list or of a cell of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    what: String,
    /// What is between it and the one before.
    gap: Gap,
    /// The marks and the blocks around it.
    around: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
    #[default]
    Nothing,
    Space,
    Line,
    Block,
}

impl Shown {
    fn new(what: &str, gap: Gap, around: &[String]) -> Self {
        let is_any = |names: &[&str]| around.iter().any(|name| names.contains(&name.as_str()));
        // Bold already, in the page and in the Markdown.
        let is_bold = is_any(&["h1", "h2", "h3", "h4", "h5", "h6", "th"]);
        let is_text = what.chars().count() == 1;
        let mut around: Vec<String> = around
            .iter()
            .filter(|name| match name.as_str() {
                "caption" | "heading" | "p" | "raw" | "tbody" | "thead" | "tr" => false,
                "strong" => is_text && !is_bold,
                // Of the marks, only a link is on an image too.
                "code" => is_text && !is_any(&["pre"]),
                "del" | "em" | "sub" | "sup" => is_text,
                _ => true,
            })
            .cloned()
            .collect();
        around.sort();
        // A mark twice is the mark; a list twice is a list in a list.
        around.dedup_by(|a, b| a == b && !matches!(a.as_str(), "blockquote" | "li" | "ul"));
        // The blocks of a cell are lines in a Markdown table.
        let gap = if is_any(&["td", "th"]) && gap == Gap::Block {
            Gap::Line
        } else {
            gap
        };
        Self {
            what: what.to_owned(),
            gap,
            around,
        }
    }
}

// --- The pages ---------------------------------------------------------------

/// The pieces of text: words, spaces, and what Markdown would read as marks,
/// blocks, links, HTML or escapes.
const PIECES: &[&str] = &[
    "a",
    "word",
    "é",
    "漢字",
    " ",
    " ",
    " ",
    "\n\n",
    "\u{a0}",
    "*",
    "**",
    "_",
    "`",
    "```",
    "~",
    "~~",
    "~~~",
    "# ",
    "##",
    "- ",
    "-",
    "---",
    "+ ",
    "1. ",
    "2) ",
    "> ",
    "<b>",
    "</div>",
    "[",
    "]",
    "(",
    ")",
    "](x)",
    "![",
    ":",
    "|",
    "| - |",
    "\\",
    "&",
    "&amp;",
    "&#42;",
    "=",
    "===",
    "“",
    "”",
    ".",
    ",",
    "$",
    "[^1]",
    "[x]: y",
    "https://a.example/b_c_d",
];

/// Formulas, as the page writes their TeX and as it is read back, if it can
/// go between dollar signs.
const FORMULAS: &[(&str, Option<&str>)] = &[
    ("x^2", Some("x^2")),
    ("a_b*c*", Some("a_b*c*")),
    ("\\frac{a}{b}", Some("\\frac{a}{b}")),
    ("|a|", Some("|a|")),
    ("`a` \\\\", Some("`a` \\\\")),
    ("a&lt;b>", Some("a< b>")),
    ("[a]: b", Some("[a]: b")),
    ("[a](b)", Some("[a] (b)")),
    ("a$b", None),
    ("{a", None),
];

const MARKS: &[(&str, &str)] = &[
    ("b", "strong"),
    ("strong", "strong"),
    ("i", "em"),
    ("em", "em"),
    ("s", "del"),
    ("del", "del"),
    ("code", "code"),
    ("sub", "sub"),
    ("sup", "sup"),
    ("span", "p"),
];

/// The pages to try. Few, for the time they take: the rules they can tell
/// apart have tests of their own, and what these find is the next error.
const SEEDS: std::ops::Range<u64> = 275..875;

/// A page in the making.
struct Page {
    seed: u64,
    html: String,
    shown: Vec<Shown>,
    gap: Gap,
    around: Vec<String>,
    notes: usize,
}

impl Page {
    fn new(seed: u64) -> Self {
        let mut page = Self {
            // Far from each other, and never 0.
            seed: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            html: String::new(),
            shown: Vec::new(),
            gap: Gap::Block,
            around: Vec::new(),
            notes: 0,
        };
        // Marks go wrong most often, and one paragraph is enough for them.
        if seed.is_multiple_of(3) {
            page.blocks(2);
        } else {
            page.element("p", "p", |page| page.inline(3));
        }
        // A page without any text would be an error, and a heading right
        // before the footnotes would go as their title.
        page.element("p", "p", |page| {
            page.html.push('a');
            page.show("a");
        });
        for note in 1..=page.notes {
            write!(page.html, "<p id=\"n{note}\"><a href=\"#r{note}\">^</a> ").unwrap();
            page.gap = Gap::Block;
            page.within(&format!("note {note}"), |page| {
                page.inline(1);
                // A note that says nothing is none.
                page.html.push('a');
                page.show("a");
            });
            page.html.push_str("</p>");
        }
        page
    }

    /// The next number under `limit`, by xorshift.
    fn next(&mut self, limit: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        usize::try_from(self.seed >> 33).unwrap() % limit
    }

    fn within(&mut self, name: &str, write: impl FnOnce(&mut Self)) {
        self.around.push(name.to_owned());
        write(self);
        self.around.pop();
    }

    /// Writes `write` inside the element `tag`, which Markdown calls `name`.
    fn element(&mut self, tag: &str, name: &str, write: impl FnOnce(&mut Self)) {
        write!(self.html, "<{tag}>").unwrap();
        let tag = tag.split(' ').next().unwrap();
        let is_inline = tag == "a" || MARKS.iter().any(|(mark, _)| *mark == tag);
        let gap = if is_inline { Gap::Nothing } else { Gap::Block };
        self.gap = self.gap.max(gap);
        let start = self.shown.len();
        self.within(name, |page| {
            if matches!(tag, "td" | "th") {
                page.show("cell");
                page.gap = Gap::Block;
            }
            write(page);
            if tag == "li" {
                start_item(&mut page.shown, start, &page.around);
            }
        });
        self.gap = self.gap.max(gap);
        write!(self.html, "</{tag}>").unwrap();
    }

    fn is_in(&self, start: &str) -> bool {
        self.around.iter().any(|name| name.starts_with(start))
    }

    fn show(&mut self, what: &str) {
        let gap = std::mem::take(&mut self.gap);
        self.shown.push(Shown::new(what, gap, &self.around));
    }

    fn show_text(&mut self, text: &str) {
        for char in text.chars() {
            match char {
                '\n' if self.is_in("pre") => self.gap = self.gap.max(Gap::Line),
                _ if char.is_whitespace() => self.gap = self.gap.max(Gap::Space),
                _ => self.show(&char.to_string()),
            }
        }
    }

    fn text(&mut self) {
        // A mark between letters is read as often as one beside a sign.
        let text = match self.next(3) {
            0 => "a",
            _ => PIECES[self.next(PIECES.len())],
        };
        self.html
            .push_str(&text.replace('&', "&amp;").replace('<', "&lt;"));
        self.show_text(text);
    }

    /// The images it shows, in order, each once.
    fn images(&self) -> Vec<&str> {
        let mut images: Vec<&str> = Vec::new();
        for Shown { what, .. } in &self.shown {
            let image = what.strip_prefix("image ");
            let address = image.and_then(|image| image.split(' ').next());
            if let Some(address) = address.filter(|address| !images.contains(address)) {
                images.push(address);
            }
        }
        images
    }

    /// An image, among `files` of which the fourth is not on the web.
    fn image(&mut self, files: usize) {
        let file = self.next(files);
        let mut description = String::new();
        for _ in 0..self.next(4) {
            description.push_str(PIECES[self.next(PIECES.len())]);
        }
        let written = description.replace('&', "&amp;");
        if file == 3 {
            write!(self.html, "<img src=\"data:,\" alt=\"{written}\">").unwrap();
            self.show_text(description.trim());
            return;
        }
        write!(self.html, "<img src=\"{file}_(*).png\" alt=\"{written}\">").unwrap();
        self.show(&image(
            &format!("https://example.com/{file}_(*).png"),
            &description,
        ));
    }

    fn line_break(&mut self) {
        self.html.push_str("<br>");
        let gap = if self.is_in("h") {
            // A heading has one line.
            Gap::Space
        } else if self.gap == Gap::Line && !self.is_in("caption") {
            // Two are a new paragraph.
            Gap::Block
        } else {
            Gap::Line
        };
        self.gap = self.gap.max(gap);
    }

    /// A formula, inside a line or as a block.
    fn formula(&mut self, is_display: bool) {
        let (written, read) = FORMULAS[self.next(FORMULAS.len())];
        let (display, sign) = if is_display {
            (" display=\"block\"", "$$")
        } else {
            ("", "$")
        };
        write!(
            self.html,
            "<math{display} alttext=\"{written}\"><mfrac><mi>x</mi><mi>y</mi></mfrac></math>"
        )
        .unwrap();
        let gap = if is_display { Gap::Block } else { Gap::Nothing };
        self.gap = self.gap.max(gap);
        let is_plain = ["raw", "pre", "code"].iter().any(|name| self.is_in(name));
        let read = read.filter(|tex| {
            !(is_plain
                || (self.is_in("table") && tex.contains('|'))
                || (self.is_in("a ") && tex.contains("]:")))
        });
        match read {
            Some(tex) => self.show(&format!("{sign}{tex}{sign}")),
            None => self.show_text("(x)/(y)"),
        }
        self.gap = self.gap.max(gap);
    }

    fn inline(&mut self, depth: usize) {
        for _ in 0..=self.next(5) {
            match self.next(20) {
                0..=7 if depth > 0 => {
                    let (tag, name) = MARKS[self.next(MARKS.len())];
                    self.element(tag, name, |page| page.inline(depth - 1));
                }
                8 if depth > 0 && !self.is_in("a ") => self.element(
                    "a href=\"/x|*_(y)[z]?a=1&amp;b=2\"",
                    "a https://example.com/x|*_(y)[z]?a=1&b=2",
                    |page| page.inline(depth - 1),
                ),
                9 => self.line_break(),
                // A heading that is only an image becomes the image.
                10 if !self.is_in("h") => self.image(4),
                11 => self.formula(false),
                _ => {
                    for _ in 0..=self.next(4) {
                        self.text();
                    }
                }
            }
        }
    }

    fn blocks(&mut self, depth: usize) {
        for _ in 0..=self.next(3) {
            match self.next(if depth > 0 { 17 } else { 6 }) {
                0..=3 => self.element("p", "p", |page| {
                    page.inline(3);
                    page.note();
                    page.text();
                }),
                4 => self.inline(2),
                5 => {
                    let tag = format!("h{}", 1 + self.next(6));
                    // A heading in the cell of an HTML table is bold.
                    let name = if self.is_in("table") { "strong" } else { &tag };
                    self.element(&tag, name, |page| {
                        page.within("heading", |page| page.inline(2));
                    });
                }
                6..=8 => {
                    let (tag, name) = [
                        ("ul", "ul"),
                        ("ol", "ol 1"),
                        ("ol start=\"7\"", "ol 7"),
                        ("ol start=\"0\"", "ol 0"),
                    ][self.next(4)];
                    self.element(tag, name, |page| {
                        for _ in 0..=page.next(3) {
                            page.element("li", "li", |page| {
                                page.text();
                                page.blocks(depth - 1);
                            });
                        }
                    });
                }
                9 => self.element("blockquote", "blockquote", |page| page.blocks(depth - 1)),
                10 => self.element("pre", "pre", |page| {
                    for _ in 0..page.next(9) {
                        page.text();
                    }
                }),
                11 => {
                    self.html.push_str("<hr>");
                    self.gap = Gap::Block;
                    self.show("rule");
                    self.gap = Gap::Block;
                }
                12 => self.element("figure", "p", |page| {
                    page.image(3);
                    page.html.push_str("<figcaption>");
                    page.gap = Gap::Line;
                    page.within("caption", |page| {
                        page.within("em", |page| page.inline(2));
                    });
                    page.html.push_str("</figcaption>");
                }),
                13 | 14 => self.table(depth),
                15 => self.formula(true),
                _ => self.element("div", "p", |page| page.blocks(depth - 1)),
            }
        }
    }

    /// A reference to a footnote of its own.
    fn note(&mut self) {
        // In a table that stays in HTML it is only a link.
        if self.next(4) == 0 && !self.is_in("table") {
            self.notes += 1;
            let note = self.notes;
            write!(
                self.html,
                "<sup id=\"r{note}\"><a href=\"#n{note}\">{note}</a></sup>"
            )
            .unwrap();
            self.show(&format!("[^{note}]"));
        }
    }

    /// A table that GFM can hold, or one with a merged cell.
    fn table(&mut self, depth: usize) {
        let is_merged = self.next(2) == 0;
        if is_merged {
            self.within("raw", |page| page.rows(depth, true));
        } else {
            self.rows(depth, false);
        }
    }

    fn rows(&mut self, depth: usize, is_merged: bool) {
        self.element("table", "table", |page| {
            page.element("tr", "tr", |page| {
                if is_merged {
                    page.element("th colspan=\"2\"", "th", |page| page.inline(1));
                } else {
                    page.element("th", "th", |page| page.inline(1));
                    page.element("th", "th", |page| page.inline(1));
                }
            });
            page.element("tr", "tr", |page| {
                page.element("td", "td", |page| page.inline(2));
                page.element("td", "td", |page| {
                    if is_merged {
                        page.blocks(depth - 1);
                    } else {
                        page.inline(2);
                    }
                });
            });
        });
    }
}

/// Puts an item of a list before what was shown since `start`, if anything.
fn start_item(shown: &mut Vec<Shown>, start: usize, around: &[String]) {
    if let Some(first) = shown.get_mut(start) {
        let gap = std::mem::replace(&mut first.gap, Gap::Nothing);
        shown.insert(start, Shown::new("item", gap, around));
    }
}

/// What is shown of an image.
fn image(address: &str, description: &str) -> String {
    let words: Vec<&str> = description.split_whitespace().collect();
    format!("image {address} {}", words.join(" "))
}

// --- The Markdown ------------------------------------------------------------

/// What a Markdown parser sees in the Markdown.
#[derive(Default)]
struct Reader {
    shown: Vec<Shown>,
    gap: Gap,
    around: Vec<String>,
    /// Where the items of the lists that are open start.
    items: Vec<usize>,
    /// The image whose description is being read.
    image: Option<(String, String)>,
}

impl Reader {
    fn read(markdown: &str) -> Vec<Shown> {
        let mut reader = Self::default();
        for event in Parser::new_ext(markdown, options()) {
            match event {
                Event::Start(Tag::Image { dest_url, .. }) => {
                    reader.image = Some((dest_url.into_string(), String::new()));
                }
                Event::End(TagEnd::Image) => {
                    let (address, description) = reader.image.take().unwrap();
                    reader.show(&image(&address, &description));
                }
                Event::Start(tag) => {
                    if is_block(tag.to_end()) {
                        reader.gap = Gap::Block;
                    }
                    reader.start(&name(&tag));
                    if tag == Tag::TableCell {
                        reader.show("cell");
                        reader.gap = Gap::Block;
                    }
                }
                Event::End(tag) => {
                    reader.end();
                    if is_block(tag) {
                        reader.gap = Gap::Block;
                    }
                }
                Event::Text(text) => reader.text(&text),
                Event::Code(text) => {
                    reader.around.push("code".to_owned());
                    reader.text(&text);
                    reader.around.pop();
                }
                Event::InlineMath(tex) => reader.show(&format!("${tex}$")),
                Event::DisplayMath(tex) => reader.show(&format!("$${tex}$$")),
                Event::SoftBreak => reader.text(" "),
                Event::HardBreak => reader.gap = reader.gap.max(Gap::Line),
                Event::Html(html) | Event::InlineHtml(html) => reader.html(&html),
                Event::FootnoteReference(note) => reader.show(&format!("[^{note}]")),
                Event::Rule => reader.rule(),
                Event::TaskListMarker(_) => unreachable!(),
            }
        }
        reader.shown
    }

    fn show(&mut self, what: &str) {
        let gap = std::mem::take(&mut self.gap);
        self.shown.push(Shown::new(what, gap, &self.around));
    }

    fn rule(&mut self) {
        self.gap = Gap::Block;
        self.show("rule");
        self.gap = Gap::Block;
    }

    fn start(&mut self, name: &str) {
        if name == "li" {
            self.items.push(self.shown.len());
        }
        self.around.push(name.to_owned());
    }

    fn end(&mut self) {
        if self.around.last().is_some_and(|name| name == "li") {
            let start = self.items.pop().unwrap();
            start_item(&mut self.shown, start, &self.around);
        }
        self.around.pop();
    }

    fn text(&mut self, text: &str) {
        if let Some((_, description)) = &mut self.image {
            description.push_str(text);
            return;
        }
        let is_code = self.around.iter().any(|name| name == "pre");
        for char in text.chars() {
            match char {
                '\n' if is_code => self.gap = self.gap.max(Gap::Line),
                _ if char.is_whitespace() => self.gap = self.gap.max(Gap::Space),
                _ => self.show(&char.to_string()),
            }
        }
    }

    /// The HTML that stays in the Markdown, which is strict.
    fn html(&mut self, html: &str) {
        let mut rest = html;
        while let Some((text, after)) = rest.split_once('<') {
            self.text(&decoded(text));
            let (tag, after) = after.split_once('>').unwrap();
            rest = after;
            let value = |name: &str| {
                let (_, value) = tag.split_once(&format!(" {name}=\""))?;
                Some(decoded(value.split('"').next()?))
            };
            let name = tag.split(' ').next().unwrap();
            let is_inline = |name: &str| name == "a" || MARKS.iter().any(|(tag, _)| *tag == name);
            match name {
                "!--" => {}
                "br" => self.gap = self.gap.max(Gap::Line),
                "hr" => self.rule(),
                "img" => {
                    let description = value("alt").unwrap_or_default();
                    self.show(&image(&value("src").unwrap(), &description));
                }
                "a" => self.start(&format!("a {}", value("href").unwrap())),
                "ol" => {
                    self.gap = Gap::Block;
                    let start = value("start").unwrap_or_else(|| "1".to_owned());
                    self.start(&format!("ol {start}"));
                }
                name => {
                    if !is_inline(name.trim_start_matches('/')) {
                        self.gap = Gap::Block;
                    }
                    if let Some(closed) = name.strip_prefix('/') {
                        // What is written here is strict.
                        let open = self.around.last();
                        if open.is_some_and(|open| open.split(' ').next() == Some(closed)) {
                            self.end();
                        } else {
                            self.show(tag);
                        }
                    } else {
                        self.start(name);
                        if matches!(name, "td" | "th") {
                            self.show("cell");
                            self.gap = Gap::Block;
                        }
                    }
                }
            }
        }
        self.text(&decoded(rest));
    }
}

fn is_block(tag: TagEnd) -> bool {
    !matches!(
        tag,
        TagEnd::Emphasis
            | TagEnd::HtmlBlock
            | TagEnd::Image
            | TagEnd::Link
            | TagEnd::Strikethrough
            | TagEnd::Strong
    )
}

fn name(tag: &Tag<'_>) -> String {
    match tag {
        Tag::Heading { level, .. } => level.to_string(),
        Tag::BlockQuote(_) => "blockquote".to_owned(),
        Tag::CodeBlock(CodeBlockKind::Fenced(_)) => "pre".to_owned(),
        Tag::List(Some(start)) => format!("ol {start}"),
        Tag::List(None) => "ul".to_owned(),
        Tag::Item => "li".to_owned(),
        Tag::FootnoteDefinition(note) => format!("note {note}"),
        Tag::Table(_) => "table".to_owned(),
        Tag::TableHead => "th".to_owned(),
        Tag::TableRow => "td".to_owned(),
        Tag::Emphasis => "em".to_owned(),
        Tag::Strong => "strong".to_owned(),
        Tag::Strikethrough => "del".to_owned(),
        Tag::Link { dest_url, .. } => format!("a {dest_url}"),
        _ => "p".to_owned(),
    }
}

fn decoded(html: &str) -> String {
    html.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#10;", "\n")
        .replace("&amp;", "&")
}

/// So the article of a page that was balanced to be extracted is the same.
#[test]
fn a_page_balanced_before_is_balanced() {
    let random = SEEDS.map(|seed| Page::new(seed).html);
    let fixtures = [
        include_str!("../fixtures/encyclopedia.html"),
        include_str!("../fixtures/figure-video.html"),
        include_str!("../fixtures/instapaper-parse.html"),
        include_str!("../fixtures/news.html"),
        include_str!("../fixtures/tech-blog.html"),
    ];
    for html in fixtures.into_iter().map(str::to_owned).chain(random) {
        let balanced = balance(&html);
        assert_eq!(balance(&balanced), balanced);
        assert_eq!(
            super::from_html(&balanced, None),
            super::from_html(&html, None)
        );
    }
}

#[test]
fn a_markdown_parser_reads_back_what_the_page_shows() {
    let base = Url::parse("https://example.com/post").unwrap();
    let mut shortest: Option<(Page, Markdown)> = None;
    for seed in SEEDS {
        let page = Page::new(seed);
        let markdown = super::from_html(&page.html, Some(&base)).unwrap_or_default();
        let length = shortest
            .as_ref()
            .map_or(usize::MAX, |(page, _)| page.html.len());
        let is_same =
            Reader::read(&markdown.text) == page.shown && markdown.images == page.images();
        if !is_same && page.html.len() < length {
            shortest = Some((page, markdown));
        }
    }
    if let Some((page, markdown)) = shortest {
        let read = Reader::read(&markdown.text);
        let same = read.iter().zip(&page.shown).take_while(|(a, b)| a == b);
        let at = same.count();
        panic!(
            "{}\n\n{}\n\nread     {:?}\nexpected {:?}\nimages   {:?}",
            page.html,
            markdown.text,
            read.get(at),
            page.shown.get(at),
            markdown.images
        );
    }
}
