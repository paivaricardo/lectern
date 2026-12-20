// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The body of an article: its Markdown made into the HTML of the page.
//!
//! This is where the text of somebody else becomes markup, so **nothing is
//! copied**. The Markdown is read into events and each event is written as an
//! element of the page's own list; the text and the values of every attribute
//! are escaped; and the raw HTML that the Markdown holds (the conversion of an
//! article writes some, `content::markdown`: `<sub>`, `<sup>`, `<br>`, the
//! tables that GFM cannot hold) is read by [`markup::tokens`] and rebuilt, tag
//! by tag, from [`RAW`]: a tag of the list comes out with the attributes of
//! its row and nothing else, any other tag comes out as text, a comment comes
//! out as nothing, and what a block left open is closed with it.
//!
//! What may leave is in `plans/TAR-092.md`, "What can leave the generator".
//!
//! The code and the formulas are written by other parts of the reader
//! ([`Tools`]), and the page reads what they wrote again before it takes it
//! ([`markup::clean_spans`], [`markup::clean_math`]): one that fails, or is
//! not there, is the code plain and whole and the formula as its source.

use std::collections::{HashMap, HashSet};
use std::mem;
use std::time::Duration;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Parser, Tag, TagEnd};
use url::Url;

use super::markup::{self, Open, Token};
use super::sizes::MAX_IMAGE_PIXELS;
use crate::content::markdown;
use crate::reader::ReaderError;

/// How many elements may be open at once in a body; what is deeper is
/// written flat. An article is at most 256 levels deep when the conversion
/// makes it, and the DOM of WebKit gives up a long time before 10,000.
pub(super) const MAX_DEPTH: usize = 128;

/// The longest address that a link may have and keep it.
const MAX_LINK: usize = 8 * 1024;

/// The most characters of the `id` of a heading, apart from its prefix.
const MAX_SLUG: usize = 64;

/// The longest name of a language that a block of code may have.
const MAX_LANGUAGE: usize = 40;

/// The largest value of `colspan` that HTML takes.
const MAX_SPAN: u32 = 1_000;

/// The elements that the Markdown of an article may hold as HTML, and what
/// closes each one. `h1` is written as `h2`: the title is the only level 1.
const RAW: &[(&str, &str)] = &[
    ("a", "</a>"),
    ("blockquote", "</blockquote>"),
    ("br", ""),
    ("caption", "</caption>"),
    ("code", "</code>"),
    ("del", "</del>"),
    ("em", "</em>"),
    ("h1", "</h2>"),
    ("h2", "</h2>"),
    ("h3", "</h3>"),
    ("h4", "</h4>"),
    ("h5", "</h5>"),
    ("h6", "</h6>"),
    ("hr", ""),
    ("img", ""),
    ("li", "</li>"),
    ("ol", "</ol>"),
    ("p", "</p>"),
    ("pre", "</pre>"),
    ("strong", "</strong>"),
    ("sub", "</sub>"),
    ("sup", "</sup>"),
    ("table", "</table></div>"),
    ("tbody", "</tbody>"),
    ("td", "</td>"),
    ("tfoot", "</tfoot>"),
    ("th", "</th>"),
    ("thead", "</thead>"),
    ("tr", "</tr>"),
    ("ul", "</ul>"),
];

/// What opens a block of ours, for what an HTML block of the Markdown starts
/// with: any other start is text, and goes in a paragraph.
const BLOCKS: &[&str] = &[
    "<div class=\"table-wrap\"",
    "<p>",
    "<p ",
    "<ul>",
    "<ol",
    "<blockquote>",
    "<pre ",
    "<h2",
    "<h3",
    "<h4",
    "<h5",
    "<h6",
    "<hr>",
];

/// What closes the headings of level 2 to 6.
const HEADING_CLOSE: [&str; 5] = ["</h2>\n", "</h3>\n", "</h4>\n", "</h5>\n", "</h6>\n"];

/// What a highlighter answers: the spans of the code, or why not.
pub(super) type Spans = Result<String, ReaderError>;

/// The pieces that the page asks of other parts of the reader.
pub(super) struct Tools<'a> {
    /// The spans of the code, in the language of the fence, or an error and
    /// the block is plain.
    pub highlight: &'a dyn Fn(&str, Option<&str>) -> Spans,
    /// The `MathML` of a formula, or an error and it is shown as its source.
    pub mathml: &'a dyn Fn(&str, bool) -> Result<String, ReaderError>,
    /// How an image of a web address is shown, or `None` and its alternative
    /// text is.
    pub picture: &'a dyn Fn(&str) -> Option<Picture>,
    /// The time, from any moment that does not change: the page reads it before
    /// and after each block of code and each formula.
    pub clock: &'a dyn Fn() -> Duration,
    /// How much time the code and the formulas of a whole article may take
    /// together. The limits of each block, or each formula, hold for one: a
    /// hundred that are each just under theirs would take minutes. Once the
    /// time is spent, the code that is left is plain and whole, the formulas
    /// are their source, and nothing is cut.
    pub budget: Duration,
}

/// An image that the page shows.
pub(super) struct Picture {
    /// Its address in the reader, `lectern://image/…`.
    pub url: String,
    /// Its width and height, when its file says them.
    pub size: Option<(u32, u32)>,
}

/// The HTML of a body, and of its notes at the end.
pub(super) struct Body {
    pub html: String,
    pub notes: String,
}

/// The body of `source`, a Markdown. With `unknown_direction`, each block of
/// text asks the browser for its own direction.
pub(super) fn body(source: &str, tools: &Tools<'_>, unknown_direction: bool) -> Body {
    let mut writer = Writer::new(source.len(), tools, unknown_direction);
    for event in Parser::new_ext(source, markdown::options()) {
        writer.event(event);
    }
    writer.finish()
}

/// What an open element is, for a formula in a block, which is a `div` and so
/// cannot be inside a paragraph.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A paragraph: a block formula ends it and the text after it starts
    /// another.
    Paragraph,
    /// An element that holds blocks: a block formula goes inside it as it is.
    Flow,
    /// An element of a phrase, which holds no block: a formula goes inside it
    /// bare, and a table is text.
    Phrasing,
    /// Any other: the formula goes inside it bare.
    Other,
}

/// The elements of HTML that are a block, or a part of one: they are text in a
/// phrase, where the parser would end the phrase before them.
const BLOCK: &[&str] = &[
    "blockquote",
    "caption",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "li",
    "ol",
    "p",
    "pre",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// The elements of HTML that hold a phrase and no block.
const PHRASING: &[&str] = &[
    "a", "code", "del", "em", "h1", "h2", "h3", "h4", "h5", "h6", "p", "pre", "strong", "sub",
    "sup",
];

/// An element that is open: its closing, and the name that a closing tag of
/// raw HTML has to give to close it.
struct Frame {
    raw: Option<&'static str>,
    close: &'static str,
    role: Role,
    /// Where a paragraph's opening tag starts, in the output.
    at: usize,
}

/// A block of code, until its end.
struct Code {
    language: Option<String>,
    text: String,
}

/// An image, until its end: the words that describe it are its text.
struct Alt {
    address: String,
    text: String,
    depth: usize,
}

/// A table, as far as its cells need to know.
struct Table {
    alignments: Vec<Alignment>,
    in_head: bool,
    column: usize,
    body_open: bool,
}

/// A heading, until its end: where its `id` goes and what it says.
struct Heading {
    at: usize,
    text: String,
}

struct Writer<'a> {
    tools: &'a Tools<'a>,
    /// ` dir="auto"` when the direction of the article is not known.
    direction: &'static str,
    out: String,
    open: Vec<Frame>,
    /// The text written so far, while a note is written apart from it.
    aside: Vec<String>,
    ids: Ids,
    notes: Notes,
    code: Option<Code>,
    image: Option<Alt>,
    html: Option<String>,
    table: Option<Table>,
    heading: Option<Heading>,
    /// The label of the note that is being written.
    note: Option<String>,
    /// A block formula ended the paragraph on top, and the text that comes
    /// after it, if any, starts another.
    reopen: bool,
    /// The time that the code and the formulas took so far.
    spent: Duration,
    /// Where a link of the article to one of its own anchors goes: the `id`
    /// that we wrote for the heading that the anchor names.
    anchors: Anchors,
}

impl<'a> Writer<'a> {
    fn new(length: usize, tools: &'a Tools<'a>, unknown_direction: bool) -> Self {
        Self {
            tools,
            direction: if unknown_direction {
                " dir=\"auto\""
            } else {
                ""
            },
            out: String::with_capacity(length + length / 2),
            open: Vec::new(),
            aside: Vec::new(),
            ids: Ids::default(),
            notes: Notes::default(),
            code: None,
            image: None,
            html: None,
            table: None,
            heading: None,
            note: None,
            reopen: false,
            spent: Duration::ZERO,
            anchors: Anchors::default(),
        }
    }

    fn finish(mut self) -> Body {
        self.close_raw();
        while let Some(frame) = self.open.pop() {
            self.out.push_str(frame.close);
        }
        Body {
            html: self.anchors.resolve(self.out),
            notes: self.anchors.resolve(self.notes.render()),
        }
    }

    // --- The events -----------------------------------------------------------

    fn event(&mut self, event: Event<'_>) {
        if self.reopen {
            // What is left of the line after a block formula is nothing.
            if event == Event::SoftBreak {
                return;
            }
            if !matches!(event, Event::End(_) | Event::DisplayMath(_)) {
                self.reopen_paragraph();
            }
        }
        if self.image.is_some() {
            self.in_image(&event);
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(end) => self.end(end),
            Event::Text(text) => match &mut self.code {
                Some(code) => code.text.push_str(&text),
                None => self.text(&text),
            },
            Event::Code(text) => {
                self.out.push_str("<code>");
                self.text(&text);
                self.out.push_str("</code>");
            }
            Event::InlineMath(tex) => self.math(&tex, false),
            Event::DisplayMath(tex) => self.math(&tex, true),
            Event::Html(html) => match &mut self.html {
                Some(block) => block.push_str(&html),
                None => self.raw(&html),
            },
            Event::InlineHtml(html) => self.raw(&html),
            Event::FootnoteReference(label) => self.reference(&label),
            Event::SoftBreak => self.text("\n"),
            Event::HardBreak => {
                self.out.push_str("<br>\n");
                if let Some(heading) = &mut self.heading {
                    heading.text.push(' ');
                }
            }
            Event::Rule => self.out.push_str("<hr>\n"),
            Event::TaskListMarker(_) => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        let direction = self.direction;
        match tag {
            Tag::Paragraph => self.paragraph(),
            Tag::Heading { level, .. } => {
                let level = (level as usize).max(2);
                self.out.push_str("<h");
                self.out.push_str(&level.to_string());
                self.out.push_str(direction);
                let at = self.out.len();
                self.out.push('>');
                self.heading = Some(Heading {
                    at,
                    text: String::new(),
                });
                self.push("", HEADING_CLOSE[level - 2]);
                self.mark(Role::Phrasing);
            }
            Tag::BlockQuote(_) => self.flow("<blockquote>\n", "</blockquote>\n"),
            Tag::CodeBlock(kind) => {
                self.code = Some(Code {
                    language: language(&kind),
                    text: String::new(),
                });
                self.push("", "");
            }
            Tag::HtmlBlock => {
                self.html = Some(String::new());
                self.push("", "");
            }
            Tag::List(None) => self.element("<ul>\n", "</ul>\n"),
            Tag::List(Some(start)) => match i32::try_from(start) {
                Ok(start) if start != 1 => {
                    self.element(&format!("<ol start=\"{start}\">\n"), "</ol>\n");
                }
                _ => self.element("<ol>\n", "</ol>\n"),
            },
            Tag::Item => self.flow(&format!("<li{direction}>"), "</li>\n"),
            Tag::FootnoteDefinition(label) => {
                self.aside.push(mem::take(&mut self.out));
                self.note = Some(label.into_string());
                self.push("", "");
            }
            Tag::Table(alignments) => {
                self.out
                    .push_str("<div class=\"table-wrap\" tabindex=\"0\"><table>\n");
                self.table = Some(Table {
                    alignments,
                    in_head: false,
                    column: 0,
                    body_open: false,
                });
                self.push("", "</table></div>\n");
            }
            Tag::TableHead => {
                self.out.push_str("<thead><tr>");
                if let Some(table) = &mut self.table {
                    table.in_head = true;
                    table.column = 0;
                }
                self.push("", "</tr></thead>\n");
            }
            Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    if !table.body_open {
                        table.body_open = true;
                        self.out.push_str("<tbody>\n");
                    }
                    table.column = 0;
                }
                self.out.push_str("<tr>");
                self.push("", "</tr>\n");
            }
            Tag::TableCell => self.cell(),
            Tag::Emphasis => self.inline("<em>", "</em>"),
            Tag::Strong => self.inline("<strong>", "</strong>"),
            Tag::Strikethrough => self.inline("<del>", "</del>"),
            Tag::Superscript => self.inline("<sup>", "</sup>"),
            Tag::Subscript => self.inline("<sub>", "</sub>"),
            Tag::Link { dest_url, .. } => {
                self.inline(&format!("<a{}>", link_attributes(&dest_url)), "</a>");
            }
            Tag::Image { dest_url, .. } => {
                self.image = Some(Alt {
                    address: dest_url.into_string(),
                    text: String::new(),
                    depth: 0,
                });
            }
            Tag::MetadataBlock(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition => self.push("", ""),
        }
    }

    fn end(&mut self, end: TagEnd) {
        if end == TagEnd::HtmlBlock {
            self.finish_html();
        }
        self.close_raw();
        let Some(frame) = self.open.pop() else {
            return;
        };
        // A paragraph that a block formula ended is already closed.
        let closed = frame.role == Role::Paragraph && self.reopen;
        self.reopen = false;
        match end {
            TagEnd::Heading(_) => self.finish_heading(),
            TagEnd::CodeBlock => self.finish_code(),
            TagEnd::FootnoteDefinition => self.finish_note(),
            TagEnd::Table => {
                if self.table.take().is_some_and(|table| table.body_open) {
                    self.out.push_str("</tbody>");
                }
            }
            TagEnd::TableHead => {
                if let Some(table) = &mut self.table {
                    table.in_head = false;
                }
            }
            _ => {}
        }
        if !closed {
            self.out.push_str(frame.close);
        }
    }

    /// An element of the Markdown, flat when it is too deep.
    fn element(&mut self, open: &str, close: &'static str) {
        if self.open.len() >= MAX_DEPTH {
            self.push("", "");
        } else {
            self.push(open, close);
        }
    }

    /// An element that holds blocks.
    fn flow(&mut self, open: &str, close: &'static str) {
        self.element(open, close);
        self.mark(Role::Flow);
    }

    /// An element of a phrase.
    fn inline(&mut self, open: &str, close: &'static str) {
        self.element(open, close);
        self.mark(Role::Phrasing);
    }

    /// Says what the element on top is, unless it was written flat.
    fn mark(&mut self, role: Role) {
        if let Some(frame) = self.open.last_mut().filter(|frame| !frame.close.is_empty()) {
            frame.role = role;
        }
    }

    /// Whether what is open holds a phrase and no block.
    fn in_phrasing(&self) -> bool {
        self.open.iter().any(|frame| {
            matches!(frame.role, Role::Paragraph | Role::Phrasing)
                || frame.raw.is_some_and(|name| PHRASING.contains(&name))
        })
    }

    fn push(&mut self, open: &str, close: &'static str) {
        let at = self.out.len();
        self.out.push_str(open);
        self.open.push(Frame {
            raw: None,
            close,
            role: Role::Other,
            at,
        });
    }

    fn paragraph(&mut self) {
        let open = format!("<p{}>", self.direction);
        self.element(&open, "</p>\n");
        self.mark(Role::Paragraph);
    }

    /// Starts again the paragraph that a block formula ended.
    fn reopen_paragraph(&mut self) {
        self.reopen = false;
        let at = self.out.len();
        self.out.push_str("<p");
        self.out.push_str(self.direction);
        self.out.push('>');
        if let Some(frame) = self.open.last_mut() {
            frame.at = at;
        }
    }

    /// Closes what raw HTML left open inside the element that is being closed.
    fn close_raw(&mut self) {
        while self.open.last().is_some_and(|frame| frame.raw.is_some()) {
            if let Some(frame) = self.open.pop() {
                self.out.push_str(frame.close);
            }
        }
    }

    fn text(&mut self, text: &str) {
        if let Some(heading) = &mut self.heading {
            heading.text.push_str(text);
        }
        markup::escape_text(&mut self.out, text);
    }

    // --- Headings -------------------------------------------------------------

    fn finish_heading(&mut self) {
        let Some(heading) = self.heading.take() else {
            return;
        };
        let slug = slug(&heading.text);
        let id = self.ids.unique(&slug);
        self.anchors.add(slug, &id);
        self.out.insert_str(heading.at, &format!(" id=\"{id}\""));
    }

    // --- Code -----------------------------------------------------------------

    fn finish_code(&mut self) {
        let Some(code) = self.code.take() else {
            return;
        };
        self.out.push_str("<pre tabindex=\"0\" dir=\"ltr\"><code");
        if let Some(language) = &code.language {
            self.out.push_str(" class=\"language-");
            self.out.push_str(language);
            self.out.push('"');
        }
        self.out.push('>');
        // What the highlighter wrote is read again, and kept only if it is
        // the same text in spans of the list.
        let spans = code
            .language
            .as_deref()
            .and_then(|language| self.timed(|tools| (tools.highlight)(&code.text, Some(language))))
            .and_then(|spans| markup::clean_spans(&spans, &code.text));
        match spans {
            Some(spans) => self.out.push_str(&spans),
            None => markup::escape_text(&mut self.out, &code.text),
        }
        self.out.push_str("</code></pre>\n");
    }

    /// Asks a tool for its work, if the budget of the article has time left,
    /// and counts the time that it took. `None` when there was no time, or
    /// when the tool refused.
    fn timed<T>(&mut self, work: impl FnOnce(&Tools<'_>) -> Result<T, ReaderError>) -> Option<T> {
        let tools = self.tools;
        if self.spent >= tools.budget {
            return None;
        }
        let before = (tools.clock)();
        let answer = work(tools);
        self.spent += (tools.clock)().saturating_sub(before);
        answer.ok()
    }

    // --- Formulas -------------------------------------------------------------

    fn math(&mut self, tex: &str, display: bool) {
        let formula = self
            .timed(|tools| (tools.mathml)(tex, display))
            .and_then(|mathml| markup::clean_math(&mathml));
        let formula = formula.unwrap_or_else(|| {
            let mut source = String::from(if display {
                "<code class=\"math-source math-display\">"
            } else {
                "<code class=\"math-source\">"
            });
            markup::escape_text(&mut source, tex);
            source.push_str("</code>");
            source
        });
        if display {
            self.block(&formula);
        } else {
            self.out.push_str(&formula);
        }
    }

    /// A formula that stands alone, in a box that the style sheet scrolls
    /// (`WebKitGTK` ignores the width and the overflow of `<math>`). The box is
    /// a block, so it ends the paragraph that it is in; where it cannot be
    /// (inside a phrase, a heading) the formula is bare.
    fn block(&mut self, formula: &str) {
        let role = self.open.last().map(|frame| frame.role);
        if !matches!(role, None | Some(Role::Paragraph | Role::Flow)) {
            self.out.push_str(formula);
            return;
        }
        if role == Some(Role::Paragraph) && !self.reopen {
            let empty = self.open.last().is_some_and(|frame| {
                self.out.len() == frame.at + "<p".len() + self.direction.len() + ">".len()
            });
            if empty {
                if let Some(frame) = self.open.last() {
                    self.out.truncate(frame.at);
                }
            } else {
                self.out.push_str("</p>\n");
            }
            self.reopen = true;
        }
        self.out.push_str("<div class=\"math-block\">");
        self.out.push_str(formula);
        self.out.push_str("</div>\n");
    }

    // --- Tables ---------------------------------------------------------------

    fn cell(&mut self) {
        let direction = self.direction;
        let Some(table) = &mut self.table else {
            self.push("", "");
            return;
        };
        let head = table.in_head;
        let alignment = table.alignments.get(table.column).copied();
        table.column += 1;
        let tag = if head { "th" } else { "td" };
        let scope = if head { " scope=\"col\"" } else { "" };
        let align = match alignment {
            Some(Alignment::Left) => " align=\"left\"",
            Some(Alignment::Center) => " align=\"center\"",
            Some(Alignment::Right) => " align=\"right\"",
            _ => "",
        };
        for piece in ["<", tag, direction, scope, align, ">"] {
            self.out.push_str(piece);
        }
        self.push("", if head { "</th>" } else { "</td>" });
        if let Some(frame) = self.open.last_mut() {
            frame.role = Role::Flow;
        }
    }

    // --- Images ---------------------------------------------------------------

    /// What is inside an image is its description, as text and nothing else.
    fn in_image(&mut self, event: &Event<'_>) {
        let Some(image) = &mut self.image else {
            return;
        };
        match event {
            Event::Text(text)
            | Event::Code(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text) => image.text.push_str(text),
            Event::SoftBreak | Event::HardBreak => image.text.push(' '),
            Event::Start(Tag::Image { .. }) => image.depth += 1,
            Event::End(TagEnd::Image) if image.depth > 0 => image.depth -= 1,
            Event::End(TagEnd::Image) => {
                if let Some(image) = self.image.take() {
                    self.picture(&image.address, &image.text);
                }
            }
            _ => {}
        }
    }

    /// The image at `address`, or its description when the cache has not got
    /// it, it is not of the web, or it has more pixels than the cap.
    fn picture(&mut self, address: &str, description: &str) {
        let shown = is_web(address)
            .then(|| (self.tools.picture)(address))
            .flatten()
            .filter(|picture| picture.url.starts_with("lectern://image/"))
            .filter(|picture| {
                picture.size.is_none_or(|(width, height)| {
                    u64::from(width) * u64::from(height) <= MAX_IMAGE_PIXELS
                })
            });
        let Some(picture) = shown else {
            self.text(description);
            return;
        };
        self.out.push_str("<img src=\"");
        markup::escape_attribute(&mut self.out, &picture.url);
        self.out.push_str("\" alt=\"");
        markup::escape_attribute(&mut self.out, description);
        self.out.push('"');
        if let Some((width, height)) = picture
            .size
            .filter(|(width, height)| *width > 0 && *height > 0)
        {
            for piece in [
                " width=\"",
                &width.to_string(),
                "\" height=\"",
                &height.to_string(),
                "\"",
            ] {
                self.out.push_str(piece);
            }
        }
        self.out.push_str(" loading=\"lazy\">");
    }

    // --- Notes ----------------------------------------------------------------

    fn reference(&mut self, label: &str) {
        let (number, mark) = self.notes.mark(label);
        let id = if mark == 1 {
            format!("fnref-{number}")
        } else {
            format!("fnref-{number}-{mark}")
        };
        let number = number.to_string();
        for piece in [
            "<sup class=\"footnote-ref\"><a href=\"#fn-",
            &number,
            "\" id=\"",
            &id,
            "\" role=\"doc-noteref\">",
            &number,
            "</a></sup>",
        ] {
            self.out.push_str(piece);
        }
    }

    fn finish_note(&mut self) {
        let Some(label) = self.note.take() else {
            return;
        };
        let written = self.aside.pop().unwrap_or_default();
        let html = mem::replace(&mut self.out, written);
        self.notes.define(label, html);
    }

    // --- HTML -----------------------------------------------------------------

    /// An HTML block of the Markdown: what it holds is written like the HTML
    /// that comes in a line, and what starts with no block of ours is a
    /// paragraph.
    fn finish_html(&mut self) {
        let Some(source) = self.html.take() else {
            return;
        };
        let start = self.out.len();
        self.raw(&source);
        self.close_raw();
        if !self.out.ends_with('\n') && self.out.len() > start {
            self.out.push('\n');
        }
        let written = self.out[start..].trim();
        if written.is_empty() {
            self.out.truncate(start);
        } else if !BLOCKS.iter().any(|block| written.starts_with(block)) {
            // A paragraph holds no block: what was written is written again
            // with the paragraph open, where a block is text.
            self.out.truncate(start);
            let role = self
                .open
                .last_mut()
                .map(|frame| mem::replace(&mut frame.role, Role::Paragraph));
            self.out.push_str("<p");
            self.out.push_str(self.direction);
            self.out.push('>');
            let inside = self.out.len();
            self.raw(&source);
            self.close_raw();
            let content = self.out.split_off(inside);
            self.out.push_str(content.trim());
            self.out.push_str("</p>\n");
            if let (Some(frame), Some(role)) = (self.open.last_mut(), role) {
                frame.role = role;
            }
        }
    }

    fn raw(&mut self, source: &str) {
        for token in markup::tokens(source) {
            match token {
                Token::Text(text) => self.text(&markup::decode(text)),
                Token::Comment => {}
                Token::Open(tag) => self.raw_open(&tag),
                Token::Close { name, source } => self.raw_close(&name, source),
            }
        }
    }

    fn raw_open(&mut self, tag: &Open<'_>) {
        let Some(&(name, close)) = RAW.iter().find(|(name, _)| *name == tag.name) else {
            self.text(tag.source);
            return;
        };
        // A block is not in a phrase, where it is text.
        if BLOCK.contains(&name) && self.in_phrasing() {
            self.text(tag.source);
            return;
        }
        match name {
            "br" => {
                self.out.push_str("<br>");
                return;
            }
            "hr" => {
                self.out.push_str("<hr>\n");
                return;
            }
            "img" => {
                let address = tag.attribute("src").unwrap_or("");
                let description = tag.attribute("alt").unwrap_or("");
                self.picture(address, description);
                return;
            }
            _ => {}
        }
        if self.open.len() >= MAX_DEPTH {
            self.text(tag.source);
            return;
        }
        let direction = self.direction;
        let open = match name {
            "h1" => format!("<h2{direction}>"),
            "p" | "li" | "caption" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                format!("<{name}{direction}>")
            }
            "td" | "th" => {
                let mut open = format!("<{name}{direction}");
                for attribute in ["colspan", "rowspan"] {
                    if let Some(span) = span(tag, attribute) {
                        for piece in [" ", attribute, "=\"", &span.to_string(), "\""] {
                            open.push_str(piece);
                        }
                    }
                }
                open.push('>');
                open
            }
            "ol" => match tag
                .attribute("start")
                .and_then(|start| start.parse::<i32>().ok())
            {
                Some(start) => format!("<ol start=\"{start}\">"),
                None => "<ol>".to_owned(),
            },
            "a" => format!(
                "<a{}>",
                link_attributes(tag.attribute("href").unwrap_or(""))
            ),
            "code" => match tag.attribute("class").and_then(language_class) {
                Some(language) => format!("<code class=\"language-{language}\">"),
                None => "<code>".to_owned(),
            },
            "pre" => "<pre tabindex=\"0\" dir=\"ltr\">".to_owned(),
            "table" => "<div class=\"table-wrap\" tabindex=\"0\"><table>".to_owned(),
            _ => format!("<{name}>"),
        };
        let at = self.out.len();
        self.out.push_str(&open);
        self.open.push(Frame {
            raw: Some(name),
            close,
            role: Role::Other,
            at,
        });
    }

    fn raw_close(&mut self, name: &str, source: &str) {
        let is_open = self
            .open
            .last()
            .is_some_and(|frame| frame.raw.is_some_and(|raw| raw == name));
        if !is_open {
            self.text(source);
            return;
        }
        if let Some(frame) = self.open.pop() {
            self.out.push_str(frame.close);
        }
    }
}

/// The value of `colspan` or `rowspan`, when it is a number that HTML takes.
fn span(tag: &Open<'_>, attribute: &str) -> Option<u32> {
    tag.attribute(attribute)
        .filter(|value| value.len() <= 4 && value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|span| (1..=MAX_SPAN).contains(span))
}

// --- Addresses ----------------------------------------------------------------

/// Whether `address` is one of the web, with a host.
fn is_web(address: &str) -> bool {
    Url::parse(address).is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
}

/// The attributes of a link to `address`, or none when the link goes nowhere
/// that the browser of the person should be asked to take it: only `http`,
/// `https` and `mailto` leave the page, written as the parser of addresses
/// writes them.
fn link_attributes(address: &str) -> String {
    if let Some(fragment) = address.strip_prefix('#') {
        return Anchors::mark(fragment);
    }
    let Some(url) = safe_link(address) else {
        return String::new();
    };
    let mut attributes = String::from(" href=\"");
    markup::escape_attribute(&mut attributes, &url);
    attributes.push_str("\" rel=\"noopener noreferrer\" data-external");
    attributes
}

fn safe_link(address: &str) -> Option<String> {
    if address.len() > MAX_LINK {
        return None;
    }
    let url = Url::parse(address).ok()?;
    let fine = match url.scheme() {
        "http" | "https" => url.has_host(),
        "mailto" => !url.path().is_empty(),
        _ => false,
    };
    fine.then(|| url.into())
}

// --- Code ---------------------------------------------------------------------

/// The language of a fence: its first word, in lower case, when it is made of
/// what the name of a language is made of.
fn language(kind: &CodeBlockKind<'_>) -> Option<String> {
    let CodeBlockKind::Fenced(info) = kind else {
        return None;
    };
    let word = info.split_whitespace().next()?;
    is_language(word).then(|| word.to_ascii_lowercase())
}

/// What a `class="language-…"` of the HTML of the Markdown says.
fn language_class(class: &str) -> Option<String> {
    let word = class.strip_prefix("language-")?;
    is_language(word).then(|| word.to_ascii_lowercase())
}

fn is_language(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= MAX_LANGUAGE
        && word.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'+' | b'#' | b'.' | b'-')
        })
}

// --- Headings -----------------------------------------------------------------

/// The words of a text, in lower case, joined by hyphens; `section` when it has
/// none.
fn slug(text: &str) -> String {
    let mut slug = String::new();
    let mut length = 0;
    let mut gap = false;
    for character in text.chars() {
        if !character.is_alphanumeric() {
            gap = true;
            continue;
        }
        if length >= MAX_SLUG {
            break;
        }
        if gap && !slug.is_empty() {
            slug.push('-');
            length += 1;
        }
        gap = false;
        slug.extend(character.to_lowercase());
        length += 1;
    }
    if slug.is_empty() {
        "section".to_owned()
    } else {
        slug
    }
}

/// The `id`s of the headings. Every one starts with `h-`, which no name that
/// the window or the document has does, so no heading takes its place.
#[derive(Default)]
struct Ids {
    used: HashSet<String>,
    next: HashMap<String, usize>,
}

impl Ids {
    fn unique(&mut self, slug: &str) -> String {
        let base = format!("h-{slug}");
        if self.used.insert(base.clone()) {
            return base;
        }
        loop {
            let count = self.next.entry(base.clone()).or_insert(1);
            *count += 1;
            let candidate = format!("{base}-{count}");
            if self.used.insert(candidate.clone()) {
                return candidate;
            }
        }
    }
}

// --- Anchors ------------------------------------------------------------------

/// What a link to a place of the same article goes through. The source names
/// its places as it likes (an `id` or a `name` on any element, which can be
/// `createRange` or `body`, and so take a method of `document` for its own),
/// and **none of those names is written**. A link to one is written with a
/// mark, and at the end the mark becomes the `id` that was written for the
/// heading with that name, as GitHub names it (`#my-heading`, `#my-heading-1`
/// for the second of them), or is taken away when there is none.
#[derive(Default)]
struct Anchors {
    /// The name that a link may use, and the `id` of the heading.
    names: HashMap<String, String>,
    /// How many headings had each slug.
    seen: HashMap<String, usize>,
}

/// The characters that frame the name of an anchor in the output. They are
/// control characters, which the page never writes (the escapes change them),
/// so nothing of the article can be taken for a mark.
const MARK: (char, char) = ('\u{1}', '\u{2}');

impl Anchors {
    /// The mark that a link puts in place of its address: the slug of the
    /// fragment, or nothing when the fragment names nothing.
    fn mark(fragment: &str) -> String {
        let name = percent_decoded(fragment.get(..MAX_LINK).unwrap_or(fragment));
        if !name.chars().any(char::is_alphanumeric) {
            return String::new();
        }
        format!("{}{}{}", MARK.0, slug(&name), MARK.1)
    }

    fn add(&mut self, slug: String, id: &str) {
        let seen = self.seen.entry(slug.clone()).or_insert(0);
        let name = if *seen == 0 {
            slug
        } else {
            format!("{slug}-{seen}")
        };
        *seen += 1;
        self.names.entry(name).or_insert_with(|| id.to_owned());
    }

    /// `html` with each mark made into the `href` of its heading, or nothing.
    fn resolve(&self, html: String) -> String {
        if !html.contains(MARK.0) {
            return html;
        }
        let mut out = String::with_capacity(html.len());
        let mut rest = html.as_str();
        while let Some(start) = rest.find(MARK.0) {
            out.push_str(&rest[..start]);
            rest = &rest[start + MARK.0.len_utf8()..];
            let Some(end) = rest.find(MARK.1) else {
                break;
            };
            if let Some(id) = self.names.get(&rest[..end]) {
                out.push_str(" href=\"#");
                out.push_str(id);
                out.push('"');
            }
            rest = &rest[end + MARK.1.len_utf8()..];
        }
        out.push_str(rest);
        out
    }
}

/// `text` with its `%` escapes read, as far as they make UTF-8.
fn percent_decoded(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let hex = |at: usize| {
            bytes
                .get(at)
                .and_then(|digit| char::from(*digit).to_digit(16))
        };
        if let (b'%', Some(high), Some(low)) = (byte, hex(at + 1), hex(at + 2)) {
            decoded.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
            at += 3;
        } else {
            decoded.push(byte);
            at += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

// --- Notes --------------------------------------------------------------------

/// The notes of an article, numbered in the order of their marks, which is
/// the only name that the page gives them: the label is the author's, and
/// goes nowhere.
#[derive(Default)]
struct Notes {
    /// The number of each label, less one.
    numbers: HashMap<String, usize>,
    /// The labels in the order of their first mark.
    order: Vec<String>,
    /// How many times each label was marked.
    marks: HashMap<String, usize>,
    /// The labels in the order that their notes were written, and the notes.
    defined: Vec<String>,
    definitions: HashMap<String, String>,
}

impl Notes {
    /// The number of the note and the order of this mark among its marks.
    fn mark(&mut self, label: &str) -> (usize, usize) {
        let number = if let Some(&index) = self.numbers.get(label) {
            index + 1
        } else {
            self.numbers.insert(label.to_owned(), self.order.len());
            self.order.push(label.to_owned());
            self.order.len()
        };
        let mark = self.marks.entry(label.to_owned()).or_insert(0);
        *mark += 1;
        (number, *mark)
    }

    /// The first note with a label is the note; one that comes after it is not.
    fn define(&mut self, label: String, html: String) {
        if !self.definitions.contains_key(&label) {
            self.defined.push(label.clone());
            self.definitions.insert(label, html);
        }
    }

    /// The section of the notes at the end of the article: first those that
    /// have a mark, each with an arrow back to the first of its marks, then
    /// those that have none.
    fn render(&self) -> String {
        let mut items = String::new();
        for (index, label) in self.order.iter().enumerate() {
            let html = self.definitions.get(label).map_or("", String::as_str);
            item(&mut items, index + 1, html, true);
        }
        let mut number = self.order.len();
        for label in self
            .defined
            .iter()
            .filter(|label| !self.numbers.contains_key(*label))
        {
            number += 1;
            let html = self.definitions.get(label).map_or("", String::as_str);
            item(&mut items, number, html, false);
        }
        if items.is_empty() {
            return items;
        }
        format!(
            "<section class=\"footnotes\" role=\"doc-endnotes\">\n<ol>\n{items}</ol>\n</section>\n"
        )
    }
}

/// One note of the list. The arrow goes at the end of its last paragraph.
fn item(items: &mut String, number: usize, html: &str, backlink: bool) {
    items.push_str("<li id=\"fn-");
    items.push_str(&number.to_string());
    items.push_str("\">");
    let arrow = format!(
        "<a class=\"footnote-backref\" href=\"#fnref-{number}\" role=\"doc-backlink\">↩</a>"
    );
    match (backlink, html.strip_suffix("</p>\n")) {
        (true, Some(paragraphs)) => {
            items.push_str(paragraphs);
            items.push(' ');
            items.push_str(&arrow);
            items.push_str("</p>\n");
        }
        (true, None) => {
            items.push_str(html);
            items.push_str(&arrow);
        }
        (false, _) => items.push_str(html),
    }
    items.push_str("</li>\n");
}

#[cfg(test)]
mod tests;
