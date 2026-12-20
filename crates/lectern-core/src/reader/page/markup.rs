// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading markup that somebody else wrote, so that the page writes its own.
//!
//! The page never copies markup: a tag of the article is read here into its
//! name, its attributes and its values, and the caller writes an element of
//! its own list from them, or none. This file has the reader ([`tokens`]), the
//! escapes, and the two readers of what the other parts of the reader write:
//! the `MathML` of a formula ([`clean_math`]) and the spans of highlighted code
//! ([`clean_spans`]), each of which gives back its markup **rebuilt** from a
//! closed list, or `None`.
//!
//! The reader is strict on purpose. A tag is `<name` and attributes written as
//! the HTML parser reads them, up to the `>`, in at most [`MAX_TAG`] bytes, and
//! anything else is text: the `<` that starts it comes out as a text token. So
//! every byte of the source ends up in a token and there is nothing to guess
//! about what the parser of WebKit would make of it: what is not clearly a tag
//! is shown as it is written.

use std::borrow::Cow;

/// The most bytes a tag may take, from its `<` to its `>`. A longer one is
/// text, which also bounds the time that a source made of `<` takes.
const MAX_TAG: usize = 2048;

/// The most attributes that a tag may have.
const MAX_ATTRIBUTES: usize = 32;

/// The longest `MathML` that [`clean_math`] reads, in bytes.
const MAX_MATH: usize = 1 << 20;

/// How deep the spans of highlighted code may go.
const MAX_SPANS: usize = 64;

/// One piece of a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Token<'a> {
    /// Text, with its character references still in it; a `<` that starts
    /// nothing is text.
    Text(&'a str),
    /// An opening tag, or a tag that closes itself.
    Open(Open<'a>),
    /// A closing tag: `</name>`.
    Close { name: String, source: &'a str },
    /// A comment. It shows nothing, and comes out as nothing.
    Comment,
}

/// An opening tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Open<'a> {
    /// The name, in lower case.
    pub name: String,
    /// The attributes in the order they came: the name in lower case, and the
    /// value with its character references decoded; one with no value has
    /// the empty one.
    pub attributes: Vec<(String, Cow<'a, str>)>,
    /// It ended in `/>`.
    pub self_closing: bool,
    /// The tag as it was written, to show as text when it is not used.
    pub source: &'a str,
}

impl Open<'_> {
    /// The value of the first attribute called `name`.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, value)| &**value)
    }
}

/// The tokens of `source`, in order, that together are all of it but its
/// comments.
pub(super) fn tokens(source: &str) -> Tokens<'_> {
    Tokens {
        rest: source,
        comment_ends: true,
    }
}

pub(super) struct Tokens<'a> {
    rest: &'a str,
    /// Whether a `-->` may still be somewhere in the rest: a search that does
    /// not find one is not made again for each `<!--` that follows.
    comment_ends: bool,
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        if self.rest.is_empty() {
            return None;
        }
        if self.rest.starts_with('<') {
            let found = if self.rest.starts_with("<!--") {
                self.comment()
            } else {
                markup(self.rest)
            };
            let (token, used) = found.unwrap_or((Token::Text(&self.rest[..1]), 1));
            self.rest = &self.rest[used..];
            return Some(token);
        }
        let end = self.rest.find('<').unwrap_or(self.rest.len());
        let (text, rest) = self.rest.split_at(end);
        self.rest = rest;
        Some(Token::Text(text))
    }
}

impl<'a> Tokens<'a> {
    /// A comment, which is only one when something closes it.
    fn comment(&mut self) -> Option<(Token<'a>, usize)> {
        if !self.comment_ends {
            return None;
        }
        let Some(end) = self.rest[4..].find("-->") else {
            self.comment_ends = false;
            return None;
        };
        Some((Token::Comment, 4 + end + 3))
    }
}

/// The tag at the start of `source` and its length, if there is one.
fn markup(source: &str) -> Option<(Token<'_>, usize)> {
    let next = *source.as_bytes().get(1)?;
    if next == b'/' {
        close(source)
    } else if next.is_ascii_alphabetic() {
        open(source)
    } else {
        None
    }
}

/// `</name>`, with space allowed before the `>`.
fn close(source: &str) -> Option<(Token<'_>, usize)> {
    let bytes = source.as_bytes();
    let limit = bytes.len().min(MAX_TAG);
    if !bytes.get(2)?.is_ascii_alphabetic() {
        return None;
    }
    let mut at = 2;
    while at < limit && is_name(bytes[at]) {
        at += 1;
    }
    let name = source[2..at].to_ascii_lowercase();
    at = skip_space(bytes, at, limit);
    if *bytes.get(at)? != b'>' {
        return None;
    }
    let source = &source[..=at];
    Some((Token::Close { name, source }, at + 1))
}

/// `<name attribute="value" …>`, the way the HTML parser reads it, but with
/// no mistake allowed: a space between attributes (a closing quote will do),
/// no `<` outside a quoted value, a name and a value made of what the parser
/// would take whole.
fn open(source: &str) -> Option<(Token<'_>, usize)> {
    let bytes = source.as_bytes();
    let limit = bytes.len().min(MAX_TAG);
    let mut at = 1;
    while at < limit && is_name(bytes[at]) {
        at += 1;
    }
    let name = source[1..at].to_ascii_lowercase();
    let mut attributes: Vec<(String, Cow<'_, str>)> = Vec::new();
    let mut after_quote = false;
    loop {
        let next = skip_space(bytes, at, limit);
        match *bytes.get(next).filter(|_| next < limit)? {
            b'>' => {
                return Some((
                    open_token(name, attributes, false, &source[..=next]),
                    next + 1,
                ));
            }
            b'/' => {
                if bytes.get(next + 1) != Some(&b'>') {
                    return None;
                }
                return Some((
                    open_token(name, attributes, true, &source[..=next + 1]),
                    next + 2,
                ));
            }
            _ => {}
        }
        if next == at && !after_quote {
            return None;
        }
        if attributes.len() >= MAX_ATTRIBUTES {
            return None;
        }
        let name_end = (next..limit)
            .find(|&at| !is_attribute_name(bytes[at]))
            .unwrap_or(limit);
        if name_end == next {
            return None;
        }
        let attribute = source[next..name_end].to_ascii_lowercase();
        at = name_end;
        let equals = skip_space(bytes, at, limit);
        if bytes.get(equals) != Some(&b'=') || equals >= limit {
            attributes.push((attribute, Cow::Borrowed("")));
            after_quote = false;
            continue;
        }
        let value_start = skip_space(bytes, equals + 1, limit);
        let quote = *bytes.get(value_start).filter(|_| value_start < limit)?;
        let (value, end) = if quote == b'"' || quote == b'\'' {
            let close = (value_start + 1..limit).find(|&at| bytes[at] == quote)?;
            after_quote = true;
            (&source[value_start + 1..close], close + 1)
        } else {
            let end = (value_start..limit)
                .find(|&at| is_space(bytes[at]) || bytes[at] == b'>')
                .unwrap_or(limit);
            if end == value_start
                || bytes[value_start..end]
                    .iter()
                    .any(|byte| matches!(byte, b'"' | b'\'' | b'=' | b'<' | b'`'))
            {
                return None;
            }
            after_quote = false;
            (&source[value_start..end], end)
        };
        attributes.push((attribute, decode(value)));
        at = end;
    }
}

fn open_token<'a>(
    name: String,
    attributes: Vec<(String, Cow<'a, str>)>,
    self_closing: bool,
    source: &'a str,
) -> Token<'a> {
    Token::Open(Open {
        name,
        attributes,
        self_closing,
        source,
    })
}

fn is_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-'
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

fn is_attribute_name(byte: u8) -> bool {
    !is_space(byte) && !matches!(byte, b'"' | b'\'' | b'<' | b'>' | b'/' | b'=')
}

fn skip_space(bytes: &[u8], mut at: usize, limit: usize) -> usize {
    while at < limit && is_space(bytes[at]) {
        at += 1;
    }
    at
}

// --- Text ---------------------------------------------------------------------

/// Writes `text` as the text of an element: `&`, `<` and `>` are written as
/// references, a carriage return is dropped, and any other control character,
/// but the tab and the line feed, becomes U+FFFD.
pub(super) fn escape_text(out: &mut String, text: &str) {
    escape(out, text, false);
}

/// Writes `value` as the value of an attribute between double quotes.
pub(super) fn escape_attribute(out: &mut String, value: &str) {
    escape(out, value, true);
}

fn escape(out: &mut String, text: &str, quotes: bool) {
    let mut from = 0;
    for (at, character) in text.char_indices() {
        let written = match character {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' if quotes => "&quot;",
            '\r' => "",
            '\n' | '\t' => continue,
            character if character.is_control() => "\u{fffd}",
            _ => continue,
        };
        out.push_str(&text[from..at]);
        out.push_str(written);
        from = at + character.len_utf8();
    }
    out.push_str(&text[from..]);
}

/// The text with its character references read: the five that HTML needs,
/// `&nbsp;`, and the numbers (`&#10;`, `&#x27;`). One that is not any of them
/// is left as it is.
pub(super) fn decode(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some((character, used)) = reference(rest) {
            out.push(character);
            rest = &rest[used..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// The reference at the start of `text` (which starts with `&`), as the
/// character it stands for and its length.
fn reference(text: &str) -> Option<(char, usize)> {
    let end = text.bytes().take(12).position(|byte| byte == b';')?;
    let body = &text[1..end];
    let character = match body {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => {
            let number = body.strip_prefix('#')?;
            let value = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse::<u32>().ok()?,
            };
            let character = char::from_u32(value)?;
            // A character that is not text becomes none: the reader does not
            // read `&#0;` or `&#x1b;` into a control character.
            if character.is_control() && !matches!(character, '\n' | '\t') {
                return None;
            }
            character
        }
    };
    Some((character, end + 1))
}

// --- What the other parts write ---------------------------------------------

/// The elements of a formula, and the ones that hold its text: see
/// `plans/TAR-083.md`, part 3, "The generator (L1)".
const MATH_ELEMENTS: &[&str] = &[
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

/// The elements with text inside, and nothing else: the HTML parser reads an
/// element inside them as HTML.
const MATH_TEXT: &[&str] = &["mi", "mn", "mo", "mtext"];

/// The attributes of a formula.
const MATH_ATTRIBUTES: &[&str] = &[
    "class",
    "depth",
    "display",
    "displaystyle",
    "height",
    "largeop",
    "linethickness",
    "mathvariant",
    "maxsize",
    "minsize",
    "movablelimits",
    "scriptlevel",
    "stretchy",
    "symmetric",
    "width",
    "xmlns",
];

/// The `MathML` that `math` wrote, rebuilt: only elements of the list, each
/// with only attributes of the list and values made of letters, digits and a
/// few signs, nothing inside the elements that hold text but text, one root,
/// closed. `None` when anything else is there, a comment included, and the
/// formula is shown as its source.
pub(super) fn clean_math(source: &str) -> Option<String> {
    if source.len() > MAX_MATH {
        return None;
    }
    let mut out = String::with_capacity(source.len());
    let mut open: Vec<&'static str> = Vec::new();
    let mut closed = false;
    for token in tokens(source) {
        if closed {
            return None;
        }
        match token {
            Token::Text(text) => {
                if !open.last().is_some_and(|name| MATH_TEXT.contains(name)) {
                    return None;
                }
                escape_text(&mut out, &decode(text));
            }
            Token::Open(tag) => {
                let name = *MATH_ELEMENTS.iter().find(|name| **name == tag.name)?;
                // One `math`, first, and no other root.
                if open.is_empty() != (name == "math") || out.is_empty() != (name == "math") {
                    return None;
                }
                if open.last().is_some_and(|name| MATH_TEXT.contains(name)) {
                    return None;
                }
                if tag.self_closing && name != "mspace" {
                    return None;
                }
                out.push('<');
                out.push_str(name);
                let mut seen: Vec<&str> = Vec::new();
                for (attribute, value) in &tag.attributes {
                    let attribute = MATH_ATTRIBUTES
                        .iter()
                        .find(|candidate| **candidate == attribute)?;
                    if seen.contains(attribute) || !math_value(name, attribute, value) {
                        return None;
                    }
                    seen.push(attribute);
                    out.push(' ');
                    out.push_str(attribute);
                    out.push_str("=\"");
                    escape_attribute(&mut out, value);
                    out.push('"');
                }
                out.push('>');
                if tag.self_closing {
                    out.push_str("</mspace>");
                } else {
                    open.push(name);
                }
            }
            Token::Close { name, .. } => {
                let element = *MATH_ELEMENTS.iter().find(|candidate| **candidate == name)?;
                if open.pop() != Some(element) {
                    return None;
                }
                out.push_str("</");
                out.push_str(&name);
                out.push('>');
                closed = open.is_empty();
            }
            Token::Comment => return None,
        }
    }
    (closed && open.is_empty()).then_some(out)
}

/// Whether the value of an attribute of a formula is made of what the crate
/// writes there: words, numbers with a unit, and the address of the namespace.
fn math_value(element: &str, attribute: &str, value: &str) -> bool {
    if attribute == "xmlns" {
        return element == "math" && value == "http://www.w3.org/1998/Math/MathML";
    }
    !value.is_empty()
        && value.len() <= 120
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'-' | b'.' | b'%'))
}

/// The spans that `highlight` wrote, rebuilt: only `<span class="hl-…">`, in
/// pairs, around text that is `code` exactly, once its references are read. So
/// the colours can only be classes and the block can never be a character
/// shorter or longer than what was written. `None` when anything else is
/// there, and the block is shown plain.
pub(super) fn clean_spans(source: &str, code: &str) -> Option<String> {
    let mut out = String::with_capacity(source.len());
    let mut depth = 0_usize;
    let mut text = String::with_capacity(code.len());
    for token in tokens(source) {
        match token {
            Token::Text(chunk) => {
                let chunk = decode(chunk);
                escape_text(&mut out, &chunk);
                text.push_str(&chunk);
                if text.len() > code.len() {
                    return None;
                }
            }
            Token::Open(tag) => {
                let [(name, class)] = tag.attributes.as_slice() else {
                    return None;
                };
                if tag.name != "span"
                    || tag.self_closing
                    || name != "class"
                    || !is_span_class(class)
                    || depth >= MAX_SPANS
                {
                    return None;
                }
                depth += 1;
                out.push_str("<span class=\"");
                out.push_str(class);
                out.push_str("\">");
            }
            Token::Close { name, .. } => {
                if name != "span" {
                    return None;
                }
                depth = depth.checked_sub(1)?;
                out.push_str("</span>");
            }
            Token::Comment => return None,
        }
    }
    (depth == 0 && text == code).then_some(out)
}

/// `hl-` and letters, digits and hyphens, one or more words.
fn is_span_class(class: &str) -> bool {
    !class.is_empty()
        && class.len() <= 200
        && class.split(' ').all(|word| {
            word.strip_prefix("hl-").is_some_and(|rest| {
                !rest.is_empty()
                    && rest.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                    })
            })
        })
}

#[cfg(test)]
mod tests;
