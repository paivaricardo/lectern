// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tags of a page, balanced and bounded, for an HTML parser to read: the
//! first step of everything that does, here and in the extraction of an
//! article.
//!
//! html5ever, under ammonia, htmd and the readers of whole pages, follows the
//! HTML standard, which sets no limits, and what walks its tree often recurses.
//! A page of a few hundred kilobytes can so take minutes, gigabytes or the
//! whole stack. [`balance`] reads the tags once, in the time of the page's
//! length, and writes a page that cannot:
//!
//! - no element is deeper than the caller allows, [`MAX_DEPTH`] at most. What is
//!   deeper stays, as text and void elements of the one around it;
//! - every element has its end tag, where the standard would end it: a
//!   paragraph before a block, an item before the next one. An end tag that
//!   closes nothing is gone. An unclosed `<b>` would be opened again in each
//!   paragraph after it;
//! - a tag with more than 4 KiB of attributes keeps the first 64, without those
//!   longer than 16 KiB;
//! - a long text full of `&` is cut by empty comments, which show nothing.
//!
//! What comes out is at most four times as long as the page, and going through
//! here again changes nothing.
//!
//! The text of the page, its other elements and their attributes stay as they
//! are, but for what no article shows:
//!
//! - scripts, and with them the metadata in JSON-LD; styles; comments; the
//!   `<title>`; a `<textarea>`; the inside of a frame; and inline SVG. Whoever
//!   wants one of them reads it from the page itself, with [`Tokens`];
//! - the tags `<html>`, `<head>` and `<body>`, with their attributes, and those
//!   that only change how letters look, such as `<font>`. What is inside them
//!   stays, and so do the `<meta>` and the `<link>` of the head;
//! - the tags of SVG and `MathML` (`<mi>`, `<g>`), where no `<svg>` or `<math>` is
//!   around: ammonia would take their text with them (see `foreign`);
//! - a row or a cell that is in no table, of which the content stays.
//!
//! And these are written in another way, for the next steps:
//!
//! - of a `<noscript>`, whose text speaks of JavaScript, only the images, with
//!   the attribute [`NOSCRIPT`]: they are the real ones of a lazy page;
//! - a `<math>`, and the TeX that `MathJax` draws from a script, as the
//!   elements of `formulas`, with its texts: a parser gives `<math>` rules of
//!   its own, and ammonia takes it apart;
//! - a `</b>` inside a block that started after the `<b>`, which no balanced
//!   tags can say, as a `<wbr>` with the attribute [`ENDS`];
//! - an `<xmp>` as the `<pre>` it is.
//!
//! This is about time and memory, never about safety: what comes out of here
//! is as hostile as the page, and ammonia still has to read it.

use std::borrow::Cow;

use super::foreign::is_foreign;
use super::formulas::{DISPLAY, MATH, SCRIPT, TEX};
use super::mathml;

/// What marks an image that came from a `<noscript>`.
pub(in crate::content) const NOSCRIPT: &str = "data-noscript";

/// The tag whose element ends for the text, though its blocks go on.
pub(in crate::content) const ENDS: &str = "data-ends";

/// How deep elements nest. Beyond it a start tag is dropped and its content
/// stays, in the element around. Browsers stop at 512; of 156 real pages the
/// deepest had 36. What is cut loses its paragraphs, so the limit is no lower
/// than it has to be: the extraction, whose time is the square of the depth,
/// asks for less (`extract::MAX_DEPTH`).
pub(in crate::content) const MAX_DEPTH: usize = 256;

/// How many bytes of attributes a tag has before they are counted: then the
/// first [`MAX_ATTRIBUTES`] stay, without those longer than
/// [`MAX_ATTRIBUTE`], which are images written into the address.
const MANY_ATTRIBUTES: usize = 4 * 1024;
const MAX_ATTRIBUTES: usize = 64;
const MAX_ATTRIBUTE: usize = 16 * 1024;

/// How many bytes of text go together. For each `&` or no-break space of a
/// text, html5ever's serializer looks for a `<` up to the end of the text. An
/// empty comment, which ammonia takes away, cuts it.
const MAX_TEXT: usize = 4 * 1024;

/// The elements whose content is raw text, dropped whole; of an `<iframe>`
/// the empty element stays.
pub(in crate::content) const RAW_TEXT: &[&str] = &[
    "iframe", "noembed", "noframes", "script", "style", "textarea", "title", "xmp",
];

/// The tags dropped alone: the content is the article's, or is not known to
/// be anything else.
const DROPPED: &[&str] = &[
    "basefont",
    "big",
    "body",
    "font",
    "frameset",
    "head",
    "html",
    "nobr",
    "plaintext",
    "small",
    "u",
];

pub(in crate::content) const VOID: &[&str] = &[
    "area", "base", "bgsound", "br", "col", "embed", "frame", "hr", "image", "img", "input",
    "keygen", "link", "meta", "param", "source", "track", "wbr",
];

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// The elements that an end tag of something outside never closes.
const CELLS: &[&str] = &[
    "applet", "caption", "marquee", "object", "table", "td", "template", "th",
];

/// The page `html`, or a part of one, balanced and bounded: see the module.
/// The conversion and the extraction of an article (TAR-041) need a limit and
/// call [`balance_within`]; this one has none, and the tests call it.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the tests call it: the others set a limit")
)]
pub(in crate::content) fn balance(html: &str) -> String {
    balance_within(html, usize::MAX, MAX_DEPTH).unwrap_or_default()
}

/// [`balance`], but `None` as soon as what it writes is longer than `limit`
/// bytes: the rest of the page is not read. What a page needs to say is what
/// comes out of here, since the scripts, the styles and the drawings that
/// weigh most are gone. No element of it is more than `depth` deep.
pub(in crate::content) fn balance_within(html: &str, limit: usize, depth: usize) -> Option<String> {
    balance_reading(html, limit, depth).0
}

/// [`balance_within`], and how far into the page it read.
fn balance_reading(html: &str, limit: usize, depth: usize) -> (Option<String>, usize) {
    let mut balancer = Balancer {
        html,
        limit,
        depth,
        out: String::with_capacity(html.len().min(limit)),
        open: Vec::new(),
        beyond: 0,
        text: 0,
        noscript: false,
        last_svg_end: None,
    };
    let mut tokens = Tokens::new(html);
    while let Some(token) = tokens.next_token() {
        match token {
            Token::Text(text) => balancer.text(text),
            Token::Start { name, attributes } => {
                balancer.start(&mut tokens, name, attributes);
            }
            Token::End(name) => balancer.end(&name),
            Token::Comment => {}
        }
        if balancer.out.len() > limit {
            return (None, tokens.at);
        }
    }
    balancer.close_to(0);
    (
        (balancer.out.len() <= limit).then_some(balancer.out),
        tokens.at,
    )
}

struct Open<'a> {
    name: Cow<'a, str>,
    over: Option<Over>,
    /// What the name is for the rules of the standard, see [`classify`], and
    /// its hash: found once, and not on each of the end and start tags that
    /// look for it.
    class: u32,
    hash: u64,
}

impl<'a> Open<'a> {
    fn new(name: Cow<'a, str>) -> Self {
        Self {
            class: classify(&name),
            hash: hash(&name),
            name,
            over: None,
        }
    }

    fn is(&self, name: &str, hash: u64) -> bool {
        self.hash == hash && self.name == name
    }
}

const P: u32 = 1;
const LI: u32 = 1 << 1;
const DT_DD: u32 = 1 << 2;
const RT_RP: u32 = 1 << 3;
const A: u32 = 1 << 4;
const HEADING: u32 = 1 << 5;
const TR: u32 = 1 << 6;
const ROW_GROUP: u32 = 1 << 7;
const TABLE: u32 = 1 << 8;
const TEMPLATE: u32 = 1 << 9;
/// An element of [`CELLS`].
const CELL: u32 = 1 << 10;
const BUTTON: u32 = 1 << 11;
const LIST: u32 = 1 << 12;
const SPECIAL: u32 = 1 << 13;
/// A special element, but `address`, `div` and `p`.
const BLOCK: u32 = 1 << 14;

/// The rules that a name takes part in, one bit for each.
fn classify(name: &str) -> u32 {
    let special = is_special(name);
    [
        (name == "p", P),
        (name == "li", LI),
        (matches!(name, "dt" | "dd"), DT_DD),
        (matches!(name, "rt" | "rp"), RT_RP),
        (name == "a", A),
        (HEADINGS.contains(&name), HEADING),
        (name == "tr", TR),
        (matches!(name, "thead" | "tbody" | "tfoot"), ROW_GROUP),
        (name == "table", TABLE),
        (name == "template", TEMPLATE),
        (CELLS.contains(&name), CELL),
        (name == "button", BUTTON),
        (matches!(name, "ul" | "ol"), LIST),
        (special, SPECIAL),
        (special && !matches!(name, "address" | "div" | "p"), BLOCK),
    ]
    .into_iter()
    .filter(|(is_set, _)| *is_set)
    .fold(0, |class, (_, bit)| class | bit)
}

/// `text` for what is written as text, `&` and `<` escaped. Not so where the
/// text alone is longer than the `room` that the limit leaves: the page is
/// refused in any case, and what it takes to say so is not five times the
/// text.
fn escape_within(text: &str, room: usize) -> Cow<'_, str> {
    if text.len() > room {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.replace('&', "&amp;").replace('<', "&lt;"))
    }
}

/// A name as a number, to compare names that differ without reading them.
fn hash(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// How an element ended for the text, though its blocks go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Over {
    /// By its end tag: another one is for the element around it.
    EndTag,
    /// By the [`ENDS`] of a page that was balanced already: its end tag is
    /// still to come.
    Mark,
}

struct Balancer<'a> {
    html: &'a str,
    limit: usize,
    /// How many elements may be open at once.
    depth: usize,
    out: String,
    open: Vec<Open<'a>>,
    /// The start tags dropped for being too deep whose end tags are still to
    /// come.
    beyond: usize,
    /// The bytes of text since the last tag or cut.
    text: usize,
    noscript: bool,
    /// Where the last `</svg>` of the page starts: looked for at the first
    /// drawing or formula, since most pages have neither.
    last_svg_end: Option<usize>,
}

impl<'a> Balancer<'a> {
    fn last_svg_end(&mut self) -> usize {
        let html = self.html;
        *self
            .last_svg_end
            .get_or_insert_with(|| last_end_tag(html, "svg"))
    }

    fn text(&mut self, text: &str) {
        if self.noscript {
            return;
        }
        // A `<` that opens no tag: escaped, so that it opens none after what
        // followed it is dropped.
        let mut text = if text == "<" { "&lt;" } else { text };
        while self.text + text.len() > MAX_TEXT {
            // Only where no character nor `&amp;` is split.
            let from = MAX_TEXT.saturating_sub(self.text);
            let cut = text
                .bytes()
                .skip(from)
                .position(|byte| byte == b'&' || byte >= 0xc0);
            let Some(cut) = cut else {
                break;
            };
            let (before, after) = text.split_at(from + cut);
            self.out.push_str(before);
            self.out.push_str("<!---->");
            self.text = 0;
            text = after;
        }
        self.out.push_str(text);
        self.text += text.len();
    }

    fn start(&mut self, tokens: &mut Tokens<'a>, name: Cow<'a, str>, attributes: &str) {
        let tag: &str = &name;
        if RAW_TEXT.contains(&tag) {
            let text = tokens.skip_raw_text(tag);
            if tag == "script" {
                self.script(attributes, text);
            }
            if tag == "xmp" && !self.noscript {
                // A block of code, of when the tags in it needed no escapes.
                self.start(tokens, Cow::Borrowed("pre"), "");
                self.text(&escape_within(
                    text,
                    self.limit.saturating_sub(self.out.len()),
                ));
                self.end("pre");
            }
            if tag == "iframe" && !self.noscript && self.open.len() < self.depth {
                self.out.push_str("<iframe");
                self.attributes(attributes);
                self.out.push_str("></iframe>");
                self.text = 0;
            }
            return;
        }
        if tag == "svg" {
            if !attributes.ends_with('/') {
                tokens.skip_svg(self.last_svg_end());
            }
            return;
        }
        if tag == "math" && !attributes.ends_with('/') {
            let math = mathml::read(tokens, self.last_svg_end());
            let is_display = attribute(attributes, "display")
                .is_some_and(|display| display.trim().eq_ignore_ascii_case("block"));
            let tex = if math.is_broken {
                String::new()
            } else if math.tex.trim().is_empty() {
                let tex = attribute(attributes, "alttext").unwrap_or_default();
                tex.replace('<', "&lt;")
            } else {
                math.tex
            };
            self.formula(&tex, &math.plain, &[(DISPLAY, is_display)]);
            return;
        }
        if tag == "noscript" {
            self.noscript = true;
            return;
        }
        if DROPPED.contains(&tag)
            || is_foreign(tag)
            || (self.noscript && !matches!(tag, "img" | "picture" | "source"))
            || !self.make_room_for(tag)
        {
            return;
        }
        let void = VOID.contains(&tag);
        if !void && self.open.len() >= self.depth {
            self.beyond += 1;
            return;
        }
        self.out.push('<');
        self.out.push_str(tag);
        if self.noscript {
            self.attributes(&[" ", NOSCRIPT, attributes].concat());
        } else {
            self.attributes(attributes);
        }
        self.out.push('>');
        self.text = 0;
        if !void {
            self.open.push(Open::new(name));
        } else if tag == "wbr" {
            let ended = attribute(attributes, ENDS);
            if let Some(at) = ended.and_then(|name| self.find_named(name, CELL)) {
                self.open[at].over = Some(Over::Mark);
            }
        }
    }

    /// Of the scripts, only the TeX that `MathJax` draws is text.
    fn script(&mut self, attributes: &str, text: &str) {
        let kind = attribute(attributes, "type").unwrap_or_default();
        let kind = kind.trim().to_ascii_lowercase();
        if let Some(mode) = kind.strip_prefix("math/tex") {
            let room = self.limit.saturating_sub(self.out.len());
            let tex = escape_within(text, room);
            let is_display = mode.contains("display");
            self.formula(&tex, "", &[(SCRIPT, true), (DISPLAY, is_display)]);
        }
    }

    /// Writes a formula as elements that no HTML parser knows, and so reads
    /// without rules of their own.
    fn formula(&mut self, tex: &str, plain: &str, attributes: &[(&str, bool)]) {
        let (has_tex, has_plain) = (!tex.trim().is_empty(), !plain.trim().is_empty());
        if self.noscript || !(has_tex || has_plain) {
            return;
        }
        if self.open.len() + 2 > self.depth {
            self.text(if has_plain { plain } else { tex });
            return;
        }
        self.out.extend(["<", MATH]);
        for (name, _) in attributes.iter().filter(|(_, is_set)| *is_set) {
            self.out.extend([" ", name]);
        }
        self.out.push('>');
        self.text = 0;
        if has_tex {
            self.out.extend(["<", TEX, ">"]);
            self.text(tex);
            self.out.extend(["</", TEX, ">"]);
            self.text = 0;
        }
        self.text(plain);
        self.out.extend(["</", MATH, ">"]);
        self.text = 0;
    }

    fn attributes(&mut self, attributes: &str) {
        if attributes.len() <= MANY_ATTRIBUTES {
            self.out.push_str(attributes);
            return;
        }
        for attribute in split_attributes(attributes)
            .filter(|attribute| attribute.len() <= MAX_ATTRIBUTE)
            .take(MAX_ATTRIBUTES)
        {
            self.out.push(' ');
            self.out.push_str(attribute);
        }
    }

    fn end(&mut self, name: &str) {
        if name == "noscript" {
            self.noscript = false;
            return;
        }
        if name == "br" && !self.noscript {
            self.out.push_str("<br>");
            self.text = 0;
            return;
        }
        if is_foreign(name)
            || [DROPPED, RAW_TEXT, VOID]
                .iter()
                .any(|names| names.contains(&name))
        {
            return;
        }
        if self.beyond > 0 {
            self.beyond -= 1;
            return;
        }
        let found = if matches!(
            name,
            "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th" | "caption"
        ) {
            self.find_end(name, TABLE | TEMPLATE)
        } else if name == "li" {
            self.find_end(name, CELL | LIST)
        } else if is_special(name) {
            self.find_end(name, CELL)
        } else {
            self.find_end(name, SPECIAL)
        };
        if let Some(at) = found {
            self.close_to(at);
        } else if !is_special(name) {
            // A block is in the way, but not for the text.
            if let Some(at) = self.find_named(name, CELL) {
                self.open[at].over = Some(Over::EndTag);
                self.out.extend(["<wbr ", ENDS, "=\"", name, "\">"]);
                self.text = 0;
            }
        }
    }

    /// Closes what the standard closes by itself when `tag` starts. False
    /// when the tag has no place here: a row or a cell outside a table.
    fn make_room_for(&mut self, tag: &str) -> bool {
        let parents = match tag {
            "td" | "th" => TR | ROW_GROUP | TABLE,
            "tr" => ROW_GROUP | TABLE,
            "thead" | "tbody" | "tfoot" | "caption" | "colgroup" => TABLE,
            _ => 0,
        };
        if parents != 0 {
            let Some(parent) = self.find(parents, TEMPLATE) else {
                return false;
            };
            self.close_to(parent + 1);
            return true;
        }
        // First the paragraph, which may hide a sibling around it.
        if closes_paragraph(tag) {
            if let Some(paragraph) = self.find(P, CELL | BUTTON) {
                self.close_to(paragraph);
            }
        }
        let siblings = match tag {
            "li" => LI,
            "dt" | "dd" => DT_DD,
            "rt" | "rp" => RT_RP,
            "a" => A,
            _ if HEADINGS.contains(&tag) => HEADING,
            _ => 0,
        };
        if siblings != 0 {
            if let Some(sibling) = self.find(siblings, BLOCK) {
                self.close_to(sibling);
            }
        }
        true
    }

    /// The innermost element of one of the `classes` that goes on, looking no
    /// further than the first one of the `barrier` classes.
    fn find(&self, classes: u32, barrier: u32) -> Option<usize> {
        self.find_where(
            |open| open.over.is_none() && open.class & classes != 0,
            barrier,
        )
    }

    /// The innermost element called `name` that goes on, as far as the same.
    fn find_named(&self, name: &str, barrier: u32) -> Option<usize> {
        let hash = hash(name);
        self.find_where(|open| open.over.is_none() && open.is(name, hash), barrier)
    }

    /// The element that the end tag `name` closes, looking as far.
    fn find_end(&self, name: &str, barrier: u32) -> Option<usize> {
        let hash = hash(name);
        self.find_where(
            |open| open.over != Some(Over::EndTag) && open.is(name, hash),
            barrier,
        )
    }

    fn find_where(&self, is_it: impl Fn(&Open<'_>) -> bool, barrier: u32) -> Option<usize> {
        for (at, open) in self.open.iter().enumerate().rev() {
            if is_it(open) {
                return Some(at);
            }
            if open.class & barrier != 0 {
                return None;
            }
        }
        None
    }

    fn close_to(&mut self, depth: usize) {
        while self.open.len() > depth {
            if let Some(Open { name, .. }) = self.open.pop() {
                self.out.push_str("</");
                self.out.push_str(&name);
                self.out.push('>');
                self.text = 0;
            }
            self.beyond = 0;
        }
    }
}

/// The start tags before which an open paragraph ends.
pub(super) fn closes_paragraph(tag: &str) -> bool {
    HEADINGS.contains(&tag)
        || matches!(
            tag,
            "address"
                | "article"
                | "aside"
                | "blockquote"
                | "center"
                | "dd"
                | "details"
                | "dialog"
                | "dir"
                | "div"
                | "dl"
                | "dt"
                | "fieldset"
                | "figcaption"
                | "figure"
                | "footer"
                | "form"
                | "header"
                | "hgroup"
                | "hr"
                | "li"
                | "listing"
                | "main"
                | "menu"
                | "nav"
                | "ol"
                | "p"
                | "pre"
                | "search"
                | "section"
                | "summary"
                | "table"
                | "ul"
        )
}

/// The elements the standard calls special: an end tag of an ordinary
/// element, such as `</b>`, does not reach past them.
pub(super) fn is_special(tag: &str) -> bool {
    closes_paragraph(tag)
        || CELLS.contains(&tag)
        || matches!(
            tag,
            "button" | "colgroup" | "select" | "tbody" | "tfoot" | "thead" | "tr"
        )
}

/// Whether the start of `tag` ends an SVG or a formula that was not closed:
/// the list of the standard. `attributes` are the tag's.
pub(super) fn ends_foreign(tag: &str, attributes: &str) -> bool {
    HEADINGS.contains(&tag)
        || matches!(
            tag,
            "b" | "big"
                | "blockquote"
                | "body"
                | "br"
                | "center"
                | "code"
                | "dd"
                | "div"
                | "dl"
                | "dt"
                | "em"
                | "embed"
                | "head"
                | "hr"
                | "i"
                | "img"
                | "li"
                | "listing"
                | "menu"
                | "meta"
                | "nobr"
                | "ol"
                | "p"
                | "pre"
                | "ruby"
                | "s"
                | "small"
                | "span"
                | "strike"
                | "strong"
                | "sub"
                | "sup"
                | "table"
                | "tt"
                | "u"
                | "ul"
                | "var"
        )
        || (tag == "font"
            && split_attributes(attributes).any(|attribute| {
                ["color", "face", "size"]
                    .iter()
                    .any(|name| is_attribute(attribute, name))
            }))
}

/// The value of the attribute `name` of a tag, as the page escaped it, given
/// the `attributes` of its [`Token::Start`].
pub(in crate::content) fn attribute<'a>(attributes: &'a str, name: &str) -> Option<&'a str> {
    let written = split_attributes(attributes).find(|written| is_attribute(written, name))?;
    let value = written.split_once('=')?.1.trim_start();
    let quoted = ['"', '\''].iter().find_map(|&quote| {
        let value = value.strip_prefix(quote)?;
        Some(value.strip_suffix(quote).unwrap_or(value))
    });
    Some(quoted.unwrap_or(value))
}

/// Whether `attribute`, as written in a tag, is the one called `name`.
fn is_attribute(attribute: &str, name: &str) -> bool {
    attribute
        .split(|char: char| char.is_ascii_whitespace() || char == '=')
        .next()
        .is_some_and(|written| written.eq_ignore_ascii_case(name))
}

/// Where the last `</name>` of `html` starts, or 0.
fn last_end_tag(html: &str, name: &str) -> usize {
    html.rmatch_indices("</")
        .find(|(at, _)| starts_with_name(&html[at + 2..], name))
        .map_or(0, |(at, _)| at)
}

fn starts_with_name(text: &str, name: &str) -> bool {
    let bytes = text.as_bytes();
    bytes
        .get(..name.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(name.as_bytes()))
        && bytes
            .get(name.len())
            .is_none_or(|&next| is_space(next) || matches!(next, b'/' | b'>'))
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}

/// A piece of a page, as the standard reads it.
pub(in crate::content) enum Token<'a> {
    /// Text between tags, or a lone `<` that opens none.
    Text(&'a str),
    Start {
        name: Cow<'a, str>,
        /// What the tag holds after its name, as written.
        attributes: &'a str,
    },
    End(Cow<'a, str>),
    /// A comment, a doctype or anything else the standard reads as one.
    Comment,
}

/// The HTML standard's tokenizer, as far as telling tags from text goes: no
/// text is decoded, and no tag is checked against another. After the start of
/// an element whose content is raw text, such as `<script>` or `<title>`, the
/// caller asks for that text with [`Self::skip_raw_text`]; its tags would be
/// read as tags otherwise.
pub(in crate::content) struct Tokens<'a> {
    pub(super) html: &'a str,
    pub(super) at: usize,
}

impl<'a> Tokens<'a> {
    pub(in crate::content) fn new(html: &'a str) -> Self {
        Self { html, at: 0 }
    }

    pub(in crate::content) fn next_token(&mut self) -> Option<Token<'a>> {
        let html = self.html;
        let rest = html.get(self.at..).filter(|rest| !rest.is_empty())?;
        let Some(after) = rest.strip_prefix('<') else {
            let end = rest.find('<').unwrap_or(rest.len());
            self.at += end;
            return Some(Token::Text(&rest[..end]));
        };
        let (closing, body) = match after.strip_prefix('/') {
            Some(body) => (true, body),
            None => (false, after),
        };
        match body.bytes().next() {
            Some(first) if first.is_ascii_alphabetic() => {
                let Some((name, attributes)) = split_tag(body) else {
                    // The end of the page inside a tag: the standard drops it.
                    self.at = html.len();
                    return None;
                };
                let name = if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
                    Cow::Owned(name.to_ascii_lowercase())
                } else {
                    Cow::Borrowed(name)
                };
                self.at += 1 + usize::from(closing) + name.len() + attributes.len() + 1;
                Some(if closing {
                    Token::End(name)
                } else {
                    Token::Start { name, attributes }
                })
            }
            _ if closing || after.starts_with(['!', '?']) => {
                let end = match after.strip_prefix("!--") {
                    Some(comment) => comment_end(comment).map(|end| end + 3),
                    None => after.find('>').map(|end| end + 1),
                };
                self.at = end.map_or(html.len(), |end| self.at + 1 + end);
                Some(Token::Comment)
            }
            _ => {
                self.at += 1;
                Some(Token::Text("<"))
            }
        }
    }

    /// Skips the text of the raw text element `name`, in lower case, up to its
    /// end tag, and gives it as written.
    pub(in crate::content) fn skip_raw_text(&mut self, name: &str) -> &'a str {
        let rest = &self.html[self.at..];
        let end = rest
            .match_indices("</")
            .find(|(at, _)| starts_with_name(&rest[at + 2..], name));
        let text = &rest[..end.map_or(rest.len(), |(at, _)| at)];
        self.at += text.len();
        text
    }

    /// Skips an inline SVG, whose start tag was just read, with its end tag.
    /// One that the page forgot to close ends before the first tag that has
    /// no place in it; `last_end` is where the last `</svg>` starts.
    pub(super) fn skip_svg(&mut self, last_end: usize) {
        // For each `<svg>` open, the elements in it that hold HTML again.
        let mut open = vec![0_usize];
        while self.at <= last_end {
            let Some(holds_html) = open.last_mut() else {
                return;
            };
            let start = self.at;
            match self.next_token() {
                Some(Token::Start { name, attributes }) => {
                    if *holds_html == 0 && ends_foreign(&name, attributes) {
                        self.at = start;
                        return;
                    }
                    if attributes.ends_with('/') {
                        continue;
                    }
                    if name == "svg" {
                        open.push(0);
                    } else if matches!(&*name, "desc" | "foreignobject" | "title") {
                        *holds_html += 1;
                    }
                }
                Some(Token::End(name)) => {
                    if name == "svg" {
                        open.pop();
                    } else if matches!(&*name, "desc" | "foreignobject" | "title") {
                        *holds_html = holds_html.saturating_sub(1);
                    } else if *holds_html == 0 && (name == "br" || is_special(&name)) {
                        self.at = start;
                        return;
                    }
                }
                Some(_) => {}
                None => return,
            }
        }
    }
}

/// The name and the attributes of the tag whose name `body` starts with.
fn split_tag(body: &str) -> Option<(&str, &str)> {
    let name = body
        .bytes()
        .position(|byte| is_space(byte) || matches!(byte, b'/' | b'>'))?;
    let bytes = body.as_bytes();
    let mut at = name;
    loop {
        match bytes.get(at)? {
            b'>' => return Some((&body[..name], &body[name..at])),
            b'/' => at += 1,
            &byte if is_space(byte) => at += 1,
            _ => at = attribute_end(bytes, at)?,
        }
    }
}

/// The attributes of a tag, each as written.
pub(super) fn split_attributes(attributes: &str) -> impl Iterator<Item = &str> {
    let bytes = attributes.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while is_space(*bytes.get(at)?) || bytes[at] == b'/' {
            at += 1;
        }
        let start = at;
        at = attribute_end(bytes, start).unwrap_or(bytes.len());
        Some(&attributes[start..at])
    })
}

/// The end of the attribute that starts at `at`, its value included.
fn attribute_end(bytes: &[u8], at: usize) -> Option<usize> {
    let skip = |from: usize, wanted: &dyn Fn(u8) -> bool| {
        bytes[from..]
            .iter()
            .position(|&byte| !wanted(byte))
            .map(|len| from + len)
    };
    // A `=` here is the name's first letter.
    let name_end = skip(at + 1, &|byte| {
        !is_space(byte) && !matches!(byte, b'/' | b'>' | b'=')
    })?;
    let equals = skip(name_end, &is_space)?;
    if bytes[equals] != b'=' {
        return Some(name_end);
    }
    let value = skip(equals + 1, &is_space)?;
    match bytes[value] {
        quote @ (b'"' | b'\'') => Some(skip(value + 1, &|byte| byte != quote)? + 1),
        _ => skip(value, &|byte| !is_space(byte) && byte != b'>'),
    }
}

/// The end of the comment whose text, after `<!--`, is `text`.
fn comment_end(text: &str) -> Option<usize> {
    if text.starts_with('>') {
        return Some(1);
    }
    if text.starts_with("->") {
        return Some(2);
    }
    let mut from = 0;
    loop {
        let dashes = from + text[from..].find("--")?;
        let after = &text[dashes + 2..];
        if after.starts_with('>') {
            return Some(dashes + 3);
        }
        if after.starts_with("!>") {
            return Some(dashes + 4);
        }
        from = dashes + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depth(html: &str) -> usize {
        let mut tokens = Tokens::new(html);
        let (mut depth, mut deepest) = (0_usize, 0);
        while let Some(token) = tokens.next_token() {
            match token {
                Token::Start { name, .. } if !VOID.contains(&&*name) => {
                    depth += 1;
                    deepest = deepest.max(depth);
                }
                Token::End(_) => depth -= 1,
                _ => {}
            }
        }
        assert_eq!(depth, 0, "unbalanced");
        deepest
    }

    #[test]
    fn balanced_html_stays_as_it_is() {
        for html in [
            "<p>One <b class=\"x\">two</b> &amp; three.</p>",
            "<ul><li>a<ul><li>b</li></ul></li><li>c</li></ul>",
            "<table><tbody><tr><td>1</td></tr></tbody></table>",
            "<a title='a > b' href=x>a</a><img src=/a.png alt=\"<b>\"><br/>",
        ] {
            assert_eq!(balance(html), html);
        }
    }

    #[test]
    fn closes_what_the_standard_closes_by_itself() {
        for (html, balanced) in [
            ("<p>a<p>b", "<p>a</p><p>b</p>"),
            ("<p>a<div>b</div>", "<p>a</p><div>b</div>"),
            ("<ul><li>a<li>b</ul>", "<ul><li>a</li><li>b</li></ul>"),
            ("<dl><dt>a<dd>b</dl>", "<dl><dt>a</dt><dd>b</dd></dl>"),
            (
                "<table><tr><td>a<td>b<tr><td>c</table>",
                "<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table>",
            ),
            (
                "<ruby>a<rp>(<rt>b<rp>)</ruby>",
                "<ruby>a<rp>(</rp><rt>b</rt><rp>)</rp></ruby>",
            ),
            (
                "<h2>a<h3>b</h3><a href=1>c<a href=2>d",
                "<h2>a</h2><h3>b</h3><a href=1>c</a><a href=2>d</a>",
            ),
            // Through the blocks inside, but not through a button.
            (
                "<ul><li><div>a<li>b</ul>",
                "<ul><li><div>a</div></li><li>b</li></ul>",
            ),
            (
                "<dl><dd><p><select>a<dd>b</dl>",
                "<dl><dd><p><select>a</select></p></dd><dd>b</dd></dl>",
            ),
            (
                "<p><button>a<p>b</p></button></p>",
                "<p><button>a<p>b</p></button></p>",
            ),
        ] {
            assert_eq!(balance(html), balanced);
        }
    }

    #[test]
    fn ignores_the_end_tags_that_close_nothing() {
        assert_eq!(balance("</p>a</div></b>"), "a");
        assert_eq!(
            balance("<div><table><tr><td></div></b>a</td></tr></table></div>"),
            "<div><table><tr><td>a</td></tr></table></div>"
        );
        assert_eq!(balance("</b><div>a</div></i>b"), "<div>a</div>b");
        // One that is for something outside of the list or of the table.
        assert_eq!(balance("<li><ol></li>a</ol></li>"), "<li><ol>a</ol></li>");
        assert_eq!(
            balance("<table><tr><td><table></td>a</table>b</td></tr></table>"),
            "<table><tr><td><table>a</table>b</td></tr></table>"
        );
    }

    #[test]
    fn rows_and_cells_are_only_in_tables() {
        assert_eq!(balance("<tr><b><td>a</b>b"), "<b>a</b>b");
        assert_eq!(
            balance("<table><template><tr>a</template></table>"),
            "<table><template>a</template></table>"
        );
    }

    #[test]
    fn drops_what_no_article_shows() {
        for html in [
            "a<script>if (a<b) { x = '</p>' }</script>b",
            "a<STYLE>p > a {}</Style >b",
            "a<textarea><b></textarea>b",
            "a<!-- <p> -- > -->b",
            "a<!-->b",
            "a<!--->b",
            "a<!-- c --!>b",
            "a<!doctype html>b",
            "a<?php echo ?>b",
            "a</ b>b",
            "a<svg viewBox='0'><title/><svg><path/></svg><text>c</text></svg>b",
            "a<svg>b",
            "a<noscript>Turn on <b>JavaScript</b></noscript>b",
            "a<noscript></br><iframe src=c></iframe></noscript>b",
            "a<style>c</styles>d</style>b",
            "a<svg/>b</svg>",
        ] {
            assert_eq!(balance(html), "ab", "{html}");
        }
        assert_eq!(balance("a<script>b"), "a");
        assert_eq!(balance("a<b title=\"c"), "a");
        assert_eq!(balance("a<!-- b"), "a");
    }

    #[test]
    fn an_unclosed_drawing_does_not_take_the_page() {
        for (html, balanced) in [
            // What ends foreign content in the standard.
            ("<p>a<svg><path><p>b</p><svg></svg>c", "<p>a</p><p>b</p>c"),
            ("<svg><g><h2>a</h2><svg><g/></svg>", "<h2>a</h2>"),
            ("<svg><IMG src=a><svg/></svg>b", "<img src=a>b"),
            ("<svg><font color=red>a</font><svg/></svg>b", "ab"),
            ("<svg><font x=1 size=2>a</font><svg/></svg>b", "ab"),
            // What held HTML is over, or never did.
            ("<svg><desc>a</desc><p>b</p><svg></svg>", "<p>b</p>"),
            ("<svg><title/><p>b</p><svg></svg>", "<p>b</p>"),
            ("<p><svg><g></p>a<svg></svg>", "<p></p>a"),
            ("<div><svg><g></div>a<svg></svg>", "<div></div>a"),
            ("<svg></br>a<svg></svg>", "<br>a"),
            // What does not.
            ("<svg><font>a</font><a>b</a><title/></svg>c", "c"),
            (
                "<svg><foreignObject><p>a</p></foreignObject><text>b</text></svg>c",
                "c",
            ),
            ("<svg><desc><b>a</b></desc></svg>c", "c"),
            // After the last end of a drawing there is none to look for.
            ("<svg><svg><g></svg>a", "a"),
        ] {
            assert_eq!(balance(html), balanced, "{html}");
        }
    }

    #[test]
    fn a_mark_that_ends_inside_a_block_says_so() {
        for (html, balanced) in [
            (
                "<b><p>a</b>b</p></b><p>c</p>",
                "<b><p>a<wbr data-ends=\"b\">b</p><p>c</p></b>",
            ),
            (
                "<b><b><p>a</b></b></p></b>",
                "<b><b><p>a<wbr data-ends=\"b\"><wbr data-ends=\"b\"></p></b></b>",
            ),
            // Only there.
            (
                "<a>a<br data-ends=a><a>b",
                "<a>a<br data-ends=a></a><a>b</a>",
            ),
            // Nothing to end, or a cell between.
            ("<p>a</b></p><b>b</b>", "<p>a</p><b>b</b>"),
            (
                "<b><table><tr><td>a</b></td></tr></table>b</b>",
                "<b><table><tr><td>a</td></tr></table>b</b>",
            ),
        ] {
            assert_eq!(balance(html), balanced, "{html}");
        }
    }

    #[test]
    fn a_frame_keeps_only_its_attributes() {
        assert_eq!(
            balance("a<iframe src=x><p>c</iframe>b"),
            "a<iframe src=x></iframe>b"
        );
        assert_eq!(balance("a<iframe src=x>b"), "a<iframe src=x></iframe>");
    }

    #[test]
    fn noscript_keeps_its_images() {
        assert_eq!(
            balance("<p><noscript>Off? <img src=a.png></noscript>b</p>"),
            "<p><img data-noscript src=a.png>b</p>"
        );
        // What it leaves out closes nothing around it.
        assert_eq!(
            balance("<pre>a<noscript><xmp>b</xmp></noscript>c</pre>"),
            "<pre>ac</pre>"
        );
    }

    #[test]
    fn a_lone_less_than_is_text() {
        assert_eq!(balance("1 < 2 <3"), "1 &lt; 2 &lt;3");
        assert_eq!(balance("<<!-- -->b>"), "&lt;b>");
    }

    #[test]
    fn what_is_written_has_a_limit_and_what_is_dropped_does_not_count() {
        // The end tags that balance adds count, as does the text.
        assert_eq!(
            balance_within("<b>ab", 12, MAX_DEPTH).as_deref(),
            Some("<b>ab</b>")
        );
        assert_eq!(
            balance_within("<b>ab", 9, MAX_DEPTH).as_deref(),
            Some("<b>ab</b>")
        );
        assert_eq!(balance_within("<b>ab", 8, MAX_DEPTH), None);
        assert_eq!(balance_within("abcd", 3, MAX_DEPTH), None);
        assert_eq!(
            balance_within("abcd", 4, MAX_DEPTH).as_deref(),
            Some("abcd")
        );
        // A page that weighs more is no problem where little of it is written.
        let weight = "x".repeat(1000);
        for html in [
            format!("a<script>{weight}</script>"),
            format!("a<style>{weight}</style>"),
            format!("a<!--{weight}-->"),
            format!("a<svg><path d=\"{weight}\"></path></svg>"),
            format!("a<img src=\"data:{weight}\" {}>", "b ".repeat(2100)),
        ] {
            assert!(html.len() > 1000);
            assert_eq!(
                balance_within(&html, 5000, MAX_DEPTH).map(|page| page.starts_with('a')),
                Some(true),
                "{html}"
            );
        }
    }

    /// The result would be the same if the page were read to its end, so this
    /// is seen in how far the tokens went, and not in the time.
    #[test]
    fn a_page_is_not_read_past_the_limit() {
        let many = "<p>a</p>".repeat(100_000);
        let (page, read) = balance_reading(&many, 1000, MAX_DEPTH);
        assert_eq!(page, None);
        // Each `<p>a</p>` is written as itself: the limit is some 125 of them.
        assert!(read < 1000 + 8, "{read}");
        let (page, read) = balance_reading(&many, usize::MAX, MAX_DEPTH);
        assert_eq!(page.map(|page| page.len()), Some(many.len()));
        assert_eq!(read, many.len());
        // Nor is the end of the page looked for before the first drawing.
        let (page, read) = balance_reading(&format!("{many}<svg></svg>"), 1000, MAX_DEPTH);
        assert_eq!((page, read < 1000 + 8), (None, true));
    }

    #[test]
    fn the_end_tag_of_a_dropped_tag_leaves_the_depth_alone() {
        // `<i>` the hundredth element, and the second one beyond it.
        let html = format!("{}<i><i>a</mi></i>b</i>c", "<div>".repeat(MAX_DEPTH - 1));
        let balanced = balance(&html);
        let ends = format!("<i>ab</i>c{}", "</div>".repeat(MAX_DEPTH - 1));
        assert!(balanced.ends_with(&ends), "{balanced}");
    }

    #[test]
    fn a_dropped_tag_deep_down_does_not_count_as_one_too_deep() {
        let html = format!("{}<div><mi>a</mi></div>b</div>c", "<div>".repeat(MAX_DEPTH));
        let balanced = balance(&html);
        let ends = format!("ab</div>c{}", "</div>".repeat(MAX_DEPTH - 1));
        assert!(balanced.ends_with(&ends), "{balanced:.40}");
    }

    #[test]
    fn a_barrier_stops_each_search_where_the_standard_says() {
        for (html, balanced) in [
            // A cell directly in a row group, which a row would be for.
            (
                "<table><tbody><td>a</td></tbody></table>",
                "<table><tbody><td>a</td></tbody></table>",
            ),
            // A row group ends the one before it, not only the rows.
            (
                "<table><tbody><thead><tr><td>a</table>",
                "<table><tbody></tbody><thead><tr><td>a</td></tr></thead></table>",
            ),
            // What is in an object, a cell or a template does not end what is
            // around it, whether it starts or ends.
            (
                "<p>a<object><div>b</div></object>c",
                "<p>a<object><div>b</div></object>c</p>",
            ),
            (
                "<table><tr><td>a<template>b</tr>c</template>d",
                "<table><tr><td>a<template>bc</template>d</td></tr></table>",
            ),
            (
                "<ul><li>a<object>b</li>c</object>",
                "<ul><li>a<object>bc</object></li></ul>",
            ),
            // The mark of an end does not reach past a cell.
            (
                "<a>x<table><tr><td>y<wbr data-ends=\"a\"></td></tr></table><a>z",
                "<a>x<table><tr><td>y<wbr data-ends=\"a\"></td></tr></table></a><a>z</a>",
            ),
            // An element that ended for the text is not a sibling.
            (
                "<a>x<div>y</a>z<a>w",
                "<a>x<div>y<wbr data-ends=\"a\">z<a>w</a></div></a>",
            ),
            // A `<div>`, an `<address>` or a `<p>` in the way does not keep a
            // link from ending the one before it.
            ("<a>x<div>y<a>z", "<a>x<div>y</div></a><a>z</a>"),
            ("<a>x<address>y<a>z", "<a>x<address>y</address></a><a>z</a>"),
            ("<a>x<p>y<a>z", "<a>x<p>y</p></a><a>z</a>"),
        ] {
            assert_eq!(balance(html), balanced, "{html}");
        }
    }

    #[test]
    fn the_text_that_would_not_fit_is_not_escaped() {
        let amps = "&".repeat(5000);
        assert_eq!(escape_within(&amps, 4999), amps);
        assert_eq!(escape_within("a&<", 100), "a&amp;&lt;");
        assert_eq!(escape_within("a&<", 3), "a&amp;&lt;");
        assert_eq!(escape_within("a&<", 2), "a&<");
        for html in [
            format!("<xmp>{amps}</xmp>"),
            format!("<script type=\"math/tex\">{amps}</script>"),
        ] {
            assert_eq!(balance_within(&html, 1000, MAX_DEPTH), None, "{html:.30}");
        }
    }

    #[test]
    fn the_attributes_of_a_tag_are_limited() {
        let image = format!("data:image/png;base64,{}", "A".repeat(MAX_ATTRIBUTE));
        assert_eq!(
            balance(&format!("<img src=\"{image}\" alt='a b' data-src=/c.png/>")),
            "<img alt='a b' data-src=/c.png/>"
        );
        let many: Vec<String> = (0..5000).map(|index| format!("a{index}=1")).collect();
        let balanced = balance(&format!("<p {}>b", many.join(" ")));
        assert!(balanced.starts_with("<p a0=1 a1=1 "));
        assert!(balanced.ends_with(" a63=1>b</p>"));
    }

    #[test]
    fn a_long_text_is_cut_between_characters() {
        let text = "&amp;é \u{a0}x".repeat(2000);
        let balanced = balance(&format!("<p>{text}</p>"));
        assert_eq!(balanced.replace("<!---->", ""), format!("<p>{text}</p>"));
        let longest = balanced.split("<!---->").map(str::len).max();
        assert!(longest.unwrap() < MAX_TEXT + 16);
        let words = "word ".repeat(2000);
        assert_eq!(balance(&words), words);
    }

    #[test]
    fn nesting_stops_at_the_limit_and_the_text_stays() {
        let html = format!("{}a{}b", "<div>".repeat(400), "</div>".repeat(400));
        let balanced = balance(&html);
        assert_eq!(depth(&balanced), 256);
        let shallow = balance_within(&html, usize::MAX, 100).unwrap();
        assert_eq!(depth(&shallow), 100);
        assert!(balanced.ends_with("</div>b"));
        assert!(balanced.contains(">a<"));
    }

    #[test]
    fn the_end_tags_of_what_is_too_deep_close_nothing_else() {
        let before = "<div>".repeat(MAX_DEPTH - 1);
        let after = "</div>".repeat(MAX_DEPTH - 1);
        for (html, balanced) in [
            ("<i><i>a</i>b</i>c", "<i>ab</i>c"),
            ("<i><i>a</font></i>b</i>c", "<i>ab</i>c"),
            // The paragraph takes the one in it along.
            ("<p><i>a<p>b</p>c", "<p>a</p><p>b</p>c"),
        ] {
            assert_eq!(
                balance(&format!("{before}{html}")),
                format!("{before}{balanced}{after}"),
                "{html}"
            );
        }
    }

    #[test]
    fn a_formula_goes_as_its_texts() {
        let formula = |attributes: &str, tex: &str, plain: &str| {
            let tex = if tex.is_empty() {
                String::new()
            } else {
                format!("<{TEX}>{tex}</{TEX}>")
            };
            format!("<{MATH}{attributes}>{tex}{plain}</{MATH}>")
        };
        let x = "<mi>x</mi>";
        let annotation = "<annotation encoding=TeX>y</annotation>";
        for (html, balanced) in [
            (format!("<math>{x}</math>"), formula("", "", "x")),
            (
                format!("<MATH Display=' Block ' ALTTEXT = y>{x}</MATH>"),
                formula(" data-display", "y", "x"),
            ),
            (
                format!("<math alttext='a<b &amp; c'>{x}</math>"),
                formula("", "a&lt;b &amp; c", "x"),
            ),
            // The annotation is the source, and the other may be for speech.
            (
                format!("<math alttext=z>{x}{annotation}</math>"),
                formula("", "y", "x"),
            ),
            // Text that is in no element of it: the TeX does not have it.
            (
                format!("<math alttext=z>{x} and{annotation}</math>"),
                formula("", "", "x and"),
            ),
            (
                "<script type=' Math/TeX; mode=display'>a<b</script>".to_owned(),
                formula(" data-script data-display", "a&lt;b", ""),
            ),
            ("<script type=math/tex> </script>".to_owned(), String::new()),
            ("<math/>a".to_owned(), "<math/>a</math>".to_owned()),
            (
                format!("a<noscript><math>{x}</math></noscript>b"),
                "ab".to_owned(),
            ),
        ] {
            assert_eq!(balance(&html), balanced, "{html}");
        }
    }

    /// Pages of `tags` tags in no order, the same on every run.
    fn pages(count: usize, tags: usize) -> impl Iterator<Item = String> {
        let starts = [
            "a",
            "a href=/b",
            "b",
            "br",
            "button",
            "caption",
            "dd",
            "div",
            "font",
            "h2",
            "i",
            "img",
            "li",
            "math",
            "mi",
            "noscript",
            "object",
            "ol",
            "p",
            "pre",
            "rp",
            "rt",
            "ruby",
            "script type=math/tex",
            "select",
            "span",
            "svg",
            "table",
            "td",
            "template",
            "th",
            "tr",
            "ul",
            "wbr",
            "xmp",
        ];
        // A small linear congruential generator.
        let mut seed = 40_u32;
        let mut next = move |limit: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as usize % limit
        };
        (0..count).map(move |_| {
            let mut html = String::new();
            for _ in 0..tags {
                let start = starts[next(starts.len())];
                if next(5) < 2 {
                    let name = start.split(' ').next().unwrap();
                    html.extend(["</", name, ">x"]);
                } else {
                    html.extend(["<", start, ">x"]);
                }
            }
            html
        })
    }

    #[test]
    fn the_depth_holds_for_tags_in_any_order() {
        for html in pages(200, 1500) {
            assert!(depth(&balance(&html)) <= MAX_DEPTH);
        }
        let deep = "<div>".repeat(MAX_DEPTH);
        for (html, left) in [
            ("a<iframe src=b></iframe>c", "ac"),
            ("a<math><mi>b</mi></math>c", "abc"),
            ("a<math alttext=b></math>c", "abc"),
        ] {
            let balanced = balance(&format!("{deep}{html}"));
            assert_eq!(balanced.replace("<div>", "").replace("</div>", ""), left);
        }
    }

    /// The page goes through here twice when its article is extracted first.
    #[test]
    fn a_balanced_page_stays_as_it_is() {
        let attributes = format!("a={} ", "b".repeat(80)).repeat(100);
        let noscript = format!("<noscript><img {attributes}></noscript>");
        let long = format!(
            "<p>{}</br>{}",
            "a&amp;b".repeat(1000),
            "é<!-- -->c<".repeat(1000)
        );
        let by_hand = [
            // The second `</b>` ends the outer one.
            "<b><b><b><p>a</b></p></b>b</b>c",
            "<a href=1><p>a</a><a href=2>b</a></p></a>c",
            &noscript,
            &long,
        ];
        let by_hand = by_hand.into_iter().map(str::to_owned);
        for html in by_hand.chain(pages(5000, 30)).chain(pages(100, 1500)) {
            let balanced = balance(&html);
            assert_eq!(balance(&balanced), balanced, "{html}");
            assert!(balanced.len() <= 4 * html.len(), "{html}");
        }
    }
}
