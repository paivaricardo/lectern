// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The inline content of one block: a paragraph, a heading, a cell.
//!
//! Pages nest their inline tags in any order, with spaces on either side of
//! them, and Markdown cares about both. Here the content is a list of pieces
//! in which the marks (bold, a link) are balanced, hold no space at their
//! edges and never cross a line break, so that what is left to decide, when
//! it is written, is small: whether Markdown can read each mark where it
//! stands, and whether a line starts as something else.

use super::media::Picture;

/// The element that [`super::write`] copies into the Markdown as it is.
pub(super) const VERBATIM: &str = "x-md";

/// How a reference to a footnote starts.
const NOTE_OPEN: &str = "[^";

/// How many bytes of addresses a page has, each counted when it is read and
/// whenever it is written; past that its links are only text and its images
/// go. It is more than any article needs, and keeps a small page from
/// becoming a very large text: a link around many blocks is written in each,
/// and a short relative address becomes a whole one.
const MAX_ADDRESSES: usize = 8 * 1024 * 1024;

/// The addresses of the links, for [`Mark::Link`] to point to.
pub(super) struct Addresses {
    links: Vec<String>,
    /// What is left of [`MAX_ADDRESSES`].
    left: usize,
}

impl Addresses {
    pub(super) fn new() -> Self {
        Self {
            links: Vec::new(),
            left: MAX_ADDRESSES,
        }
    }

    /// The mark of a link to `address`, unless the page has too many.
    pub(super) fn link(&mut self, address: String) -> Option<Mark> {
        self.take(address.len()).then(|| {
            self.links.push(address);
            Mark::Link(self.links.len() - 1)
        })
    }

    /// Whether the page can still have an address of `length` bytes.
    pub(super) fn take(&mut self, length: usize) -> bool {
        let left = self.left.checked_sub(length);
        self.left = left.unwrap_or(0);
        left.is_some()
    }
}

/// A way the text is marked. Equal marks one after the other are one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    /// A link, by its place in [`Addresses`].
    Link(usize),
    Strong,
    Emphasis,
    Deleted,
    Subscript,
    Superscript,
    Code,
}

impl Mark {
    /// The HTML element that always says what the mark means.
    fn tag(self) -> &'static str {
        match self {
            Self::Link(_) => "a",
            Self::Strong => "strong",
            Self::Emphasis => "em",
            Self::Deleted => "del",
            Self::Subscript => "sub",
            Self::Superscript => "sup",
            Self::Code => "code",
        }
    }

    /// The Markdown delimiter, for the marks that have one whose meaning
    /// depends on the characters around it.
    fn delimiter(self) -> Option<&'static str> {
        match self {
            Self::Strong => Some("**"),
            Self::Emphasis => Some("*"),
            Self::Deleted => Some("~~"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    /// Never empty.
    Text(String),
    Open(Mark),
    Close(Mark),
    Picture(Picture),
    /// A formula in TeX, with its dollar signs.
    Formula(String),
    Break,
    /// A reference to a footnote, by its number.
    Note(usize),
}

/// What the content is written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Syntax {
    /// The strict HTML that becomes Markdown.
    Markdown,
    /// The same, for a heading or a cell of a GFM table: one line, which
    /// never starts another block.
    OneLine,
    /// HTML that stays HTML.
    Html,
}

#[derive(Debug, Default)]
pub(super) struct Leaf {
    pieces: Vec<Piece>,
    /// The marks open at the end of `pieces`, outermost first.
    open: Vec<Mark>,
    /// The space after the last piece, written only if something follows.
    space: String,
}

impl Leaf {
    /// Adds `text` under `marks`, outermost first, with its whitespace
    /// collapsed as a browser does.
    pub(super) fn text(&mut self, text: &str, marks: &[Mark]) {
        let content = text.trim();
        let start = text.len() - text.trim_start().len();
        if content.is_empty() {
            self.space(text);
            return;
        }
        self.space(&text[..start]);
        self.mark(marks);
        if !matches!(self.pieces.last(), Some(Piece::Text(_))) {
            self.pieces.push(Piece::Text(String::new()));
        }
        if let Some(Piece::Text(last)) = self.pieces.last_mut() {
            for char in content.chars() {
                if !char.is_ascii_whitespace() {
                    last.push(char);
                } else if !last.ends_with(' ') {
                    last.push(' ');
                }
            }
        }
        self.space(&text[start + content.len()..]);
    }

    /// Adds whitespace: a run of it is one space, and the others, such as a
    /// no-break space, stay as they are.
    pub(super) fn space(&mut self, space: &str) {
        for char in space.chars() {
            if !char.is_ascii_whitespace() {
                self.space.push(char);
            } else if !self.space.ends_with(' ') {
                self.space.push(' ');
            }
        }
    }

    pub(super) fn picture(&mut self, picture: Picture, marks: &[Mark]) {
        self.mark(marks);
        self.pieces.push(Piece::Picture(picture));
    }

    pub(super) fn formula(&mut self, tex: &str, is_display: bool, marks: &[Mark]) {
        self.mark(marks);
        let sign = if is_display { "$$" } else { "$" };
        // Dollar signs that touch would be read together.
        if matches!(self.pieces.last(), Some(Piece::Formula(_))) {
            self.pieces.push(Piece::Formula("<!-- -->".to_owned()));
        }
        self.pieces
            .push(Piece::Formula(format!("{sign}{tex}{sign}")));
    }

    pub(super) fn note(&mut self, number: usize, marks: &[Mark]) {
        self.mark(marks);
        self.pieces.push(Piece::Note(number));
    }

    /// Ends the line. False when it was ended already: two breaks in a row
    /// are how old pages separate paragraphs.
    pub(super) fn line_break(&mut self) -> bool {
        self.space.clear();
        self.mark(&[]);
        match self.pieces.last() {
            None => true,
            Some(Piece::Break) => false,
            Some(_) => {
                self.pieces.push(Piece::Break);
                true
            }
        }
    }

    /// How many marks would open for something under `marks`.
    pub(super) fn openings(&self, marks: &[Mark]) -> usize {
        marks.len() - self.kept(marks)
    }

    /// How many of the open marks stay so under `marks`.
    fn kept(&self, marks: &[Mark]) -> usize {
        self.open
            .iter()
            .zip(marks)
            .take_while(|(open, wanted)| open == wanted)
            .count()
    }

    /// Closes and opens marks until `marks` are the open ones. The pending
    /// space goes between, outside of both.
    fn mark(&mut self, marks: &[Mark]) {
        let kept = self.kept(marks);
        while self.open.len() > kept {
            self.pieces.extend(self.open.pop().map(Piece::Close));
        }
        let space = std::mem::take(&mut self.space);
        if !space.is_empty() && !matches!(self.pieces.last(), None | Some(Piece::Break)) {
            if let Some(Piece::Text(last)) = self.pieces.last_mut() {
                last.push_str(&space);
            } else {
                self.pieces.push(Piece::Text(space));
            }
        }
        for &mark in &marks[kept..] {
            self.pieces.push(Piece::Open(mark));
            self.open.push(mark);
        }
    }

    /// The content, done; nothing when there is nothing to read in it.
    pub(super) fn finish(mut self) -> Option<Line> {
        self.space.clear();
        self.mark(&[]);
        if matches!(self.pieces.last(), Some(Piece::Break)) {
            self.pieces.pop();
        }
        let shows = |piece: &Piece| match piece {
            Piece::Text(text) => text.chars().any(|char| !is_invisible(char)),
            Piece::Formula(_) | Piece::Picture(_) | Piece::Note(_) => true,
            Piece::Open(_) | Piece::Close(_) | Piece::Break => false,
        };
        self.pieces.iter().any(shows).then_some(Line {
            pieces: self.pieces,
        })
    }
}

/// Whether the character takes no place on the page.
fn is_invisible(char: char) -> bool {
    char.is_whitespace() || matches!(char, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}')
}

/// The finished content of a leaf.
#[derive(Debug)]
pub(super) struct Line {
    pieces: Vec<Piece>,
}

impl Line {
    pub(super) fn holds_only_pictures(&self) -> bool {
        self.pieces.iter().all(|piece| match piece {
            Piece::Text(text) => text.chars().all(is_invisible),
            Piece::Formula(_) | Piece::Note(_) => false,
            _ => true,
        })
    }

    pub(super) fn images(&self) -> impl Iterator<Item = &str> {
        self.pieces.iter().filter_map(|piece| match piece {
            Piece::Picture(picture) => Some(picture.src.as_str()),
            _ => None,
        })
    }

    /// Writes the content into `html`.
    pub(super) fn write(&self, html: &mut String, syntax: Syntax, addresses: &mut Addresses) {
        let in_html = if syntax == Syntax::Html {
            vec![true; self.pieces.len()]
        } else {
            self.unreadable_marks(syntax)
        };
        let mut in_link = false;
        let mut previous = &Piece::Break;
        for (at, piece) in self.pieces.iter().enumerate() {
            match piece {
                Piece::Text(text) => {
                    let starts_line = syntax == Syntax::Markdown && *previous == Piece::Break;
                    // `[^1](a)` is a link, and `[^1]:` a note.
                    let completes_note =
                        matches!(previous, Piece::Note(_)) && text.starts_with(['(', ':']);
                    if syntax == Syntax::Html {
                        push_escaped(html, text);
                    } else if completes_note {
                        push_text(html, text, 0, "\\");
                    } else if let Some(at) = marker(text) {
                        // Elsewhere the marker means nothing, and goes by
                        // itself so that htmd does not escape it.
                        push_text(html, text, at, if starts_line { "\\" } else { "" });
                    } else {
                        push_escaped(html, text);
                    }
                }
                Piece::Open(Mark::Link(link)) => {
                    let length = addresses.links[*link].len();
                    in_link = addresses.take(length);
                    if in_link {
                        html.push_str("<a href=\"");
                        push_escaped(html, &addresses.links[*link]);
                        html.push_str("\">");
                    }
                }
                Piece::Close(Mark::Link(_)) if !in_link => {}
                Piece::Open(mark) | Piece::Close(mark) => {
                    let closing = matches!(piece, Piece::Close(_));
                    push_mark(html, *mark, closing, in_html[at], syntax);
                }
                Piece::Picture(picture) => {
                    html.push_str("<img src=\"");
                    push_escaped(html, &picture.src);
                    html.push_str("\" alt=\"");
                    push_escaped(html, &picture.alt);
                    html.push_str("\">");
                }
                Piece::Formula(formula) => push_verbatim(html, formula),
                Piece::Break if syntax == Syntax::OneLine => push_verbatim(html, "<br>"),
                Piece::Break => html.push_str("<br>"),
                Piece::Note(number) => push_verbatim(html, &format!("{NOTE_OPEN}{number}]")),
            }
            previous = piece;
        }
    }

    /// The marks Markdown would not read as such, because of the characters
    /// around their delimiters: `**Nota:**texto` is not bold. Those go as
    /// HTML tags, which Markdown allows anywhere.
    fn unreadable_marks(&self, syntax: Syntax) -> Vec<bool> {
        let mut unreadable = vec![false; self.pieces.len()];
        if syntax == Syntax::Markdown {
            self.find_false_definitions(&mut unreadable);
        }
        // A mark written as a tag changes what its neighbours touch, so the
        // second round checks them again.
        for _ in 0..2 {
            let mut open: Vec<(usize, bool)> = Vec::new();
            for (at, piece) in self.pieces.iter().enumerate() {
                let (Piece::Open(mark) | Piece::Close(mark)) = piece else {
                    continue;
                };
                if mark.delimiter().is_none() {
                    continue;
                }
                let before = self.beside(at, false, &unreadable);
                let after = self.beside(at, true, &unreadable);
                let is_free = *mark != Mark::Deleted || !self.touches_tilde(at);
                if matches!(piece, Piece::Open(_)) {
                    let is_clear = !self.is_mistaken_for_a_close(at, &open, &unreadable);
                    open.push((at, is_free && is_clear && reads(before, after)));
                } else if let Some((start, opens)) = open.pop() {
                    if !(opens && is_free && reads(after, before)) {
                        unreadable[start] = true;
                        unreadable[at] = true;
                    }
                }
            }
        }
        unreadable
    }

    /// Finds the code that would end the paragraph before it starts. A link at
    /// its start, with `]:` in the code of its text, is to Markdown the
    /// definition of an address, which shows nothing; and in code nothing is
    /// escaped.
    fn find_false_definitions(&self, unreadable: &mut [bool]) {
        if !matches!(self.pieces.first(), Some(Piece::Open(Mark::Link(_)))) {
            return;
        }
        let in_link = self
            .pieces
            .iter()
            .take_while(|piece| !matches!(piece, Piece::Close(Mark::Link(_))))
            .count();
        for at in 1..in_link {
            let is_code = self.pieces[at - 1] == Piece::Open(Mark::Code);
            if is_code && matches!(&self.pieces[at], Piece::Text(text) if text.contains("]:")) {
                unreadable[at - 1] = true;
                unreadable[at + 1] = true;
            }
        }
    }

    /// Whether asterisks meant to open a mark could close one that is open:
    /// they follow the end of another, or touch on both sides what would let
    /// them.
    fn is_mistaken_for_a_close(
        &self,
        at: usize,
        open: &[(usize, bool)],
        unreadable: &[bool],
    ) -> bool {
        let start = (0..=at)
            .rev()
            .take_while(|&piece| {
                matches!(self.pieces[piece], Piece::Open(_)) && self.is_asterisks(piece, unreadable)
            })
            .last()
            .unwrap_or(at);
        if start > 0 && self.is_asterisks(start - 1, unreadable) {
            return true;
        }
        let is_inside_another = open
            .iter()
            .any(|&(piece, _)| piece < start && self.is_asterisks(piece, unreadable));
        is_inside_another
            && match self.beside(at, false, unreadable) {
                Side::Space => false,
                Side::Word | Side::Symbol => true,
                Side::Punctuation => self.beside(at, true, unreadable) != Side::Word,
            }
    }

    /// Whether the piece is bold or italics, written with asterisks.
    fn is_asterisks(&self, at: usize, unreadable: &[bool]) -> bool {
        matches!(
            self.pieces[at],
            Piece::Open(Mark::Strong | Mark::Emphasis)
                | Piece::Close(Mark::Strong | Mark::Emphasis)
        ) && !unreadable[at]
    }

    /// Whether the `~~` at `at` would run into a tilde of the text: three or
    /// more in a row strike nothing.
    fn touches_tilde(&self, at: usize) -> bool {
        let text = |at: usize| match self.pieces.get(at) {
            Some(Piece::Text(text)) => text.as_str(),
            _ => "",
        };
        (at > 0 && text(at - 1).ends_with('~')) || text(at + 1).starts_with('~')
    }

    /// The kind of character before or after the delimiter at `at`. A run of
    /// asterisks is one delimiter to Markdown, however many marks it is.
    fn beside(&self, at: usize, after: bool, unreadable: &[bool]) -> Side {
        let is_run = |other: &usize| {
            self.is_asterisks(at, unreadable) && self.is_asterisks(*other, unreadable)
        };
        let next = if after {
            (at + 1..self.pieces.len()).find(|other| !is_run(other))
        } else {
            (0..at).rev().find(|other| !is_run(other))
        };
        let Some(next) = next else {
            return Side::Space;
        };
        match &self.pieces[next] {
            Piece::Text(text) => {
                let char = if after {
                    text.chars().next()
                } else {
                    text.chars().next_back()
                };
                char.map_or(Side::Space, Side::of)
            }
            // A line break too: no mark goes on after one, and for a mark that
            // starts there a space or a `>` is the same.
            _ => Side::Punctuation,
        }
    }
}

/// What a delimiter touches, as far as Markdown cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Space,
    Word,
    Punctuation,
    /// A character that some parsers take for punctuation and others do not.
    Symbol,
}

impl Side {
    fn of(char: char) -> Self {
        if char.is_whitespace() {
            Self::Space
        } else if char.is_alphanumeric() {
            Self::Word
        } else if char.is_ascii_punctuation() {
            Self::Punctuation
        } else {
            Self::Symbol
        }
    }
}

/// `CommonMark`'s rule for a delimiter that opens or closes a mark, given
/// what it touches outside and inside the mark, where there is never a space.
fn reads(outside: Side, inside: Side) -> bool {
    inside == Side::Word || matches!(outside, Side::Space | Side::Punctuation)
}

/// Where a line that starts with `text` needs a backslash, so as not to be a
/// heading, a quote, a list item, a rule or the second line of a table.
fn marker(text: &str) -> Option<usize> {
    let ends_at = |at: usize| matches!(text.as_bytes().get(at), None | Some(b' '));
    let count = |wanted: fn(&u8) -> bool| text.bytes().take_while(wanted).count();
    let first = text.bytes().next()?;
    match first {
        b'>' => Some(0),
        b'#' => ends_at(count(|byte| *byte == b'#')).then_some(0),
        b'+' | b'-' if ends_at(1) => Some(0),
        b'-' | b'=' | b':' | b'|' => text
            .bytes()
            .all(|byte| matches!(byte, b'-' | b'=' | b':' | b'|' | b' '))
            .then_some(0),
        b'0'..=b'9' => {
            let digits = count(u8::is_ascii_digit);
            (matches!(text.as_bytes().get(digits), Some(b'.' | b')')) && ends_at(digits + 1))
                .then_some(digits)
        }
        _ => None,
    }
}

/// Writes `text`, whose character at `at` is ASCII and goes as it is, after
/// `escape`.
fn push_text(html: &mut String, text: &str, at: usize, escape: &str) {
    push_escaped(html, &text[..at]);
    push_verbatim(html, &format!("{escape}{}", &text[at..=at]));
    push_escaped(html, &text[at + 1..]);
}

fn push_mark(html: &mut String, mark: Mark, closing: bool, in_html: bool, syntax: Syntax) {
    let tag = format!("<{}{}>", if closing { "/" } else { "" }, mark.tag());
    match (syntax, mark) {
        (Syntax::Html, _) | (_, Mark::Link(_)) => html.push_str(&tag),
        (_, Mark::Strong | Mark::Emphasis | Mark::Code) if !in_html => html.push_str(&tag),
        (_, Mark::Deleted) if !in_html => push_verbatim(html, "~~"),
        _ => push_verbatim(html, &tag),
    }
}

/// The numbers of the footnotes that `html`, written here, refers to.
pub(super) fn note_references(html: &str) -> impl Iterator<Item = usize> + '_ {
    html.split(VERBATIM).filter_map(|text| {
        let number = text.strip_prefix('>')?.strip_prefix(NOTE_OPEN)?;
        number.split(']').next()?.parse().ok()
    })
}

/// Writes `markdown` so that it reaches the Markdown as it is.
pub(super) fn push_verbatim(html: &mut String, markdown: &str) {
    html.extend(["<", VERBATIM, ">"]);
    push_escaped(html, markdown);
    html.extend(["</", VERBATIM, ">"]);
}

/// Writes `text` as the text, or the attribute value, that it is.
pub(super) fn push_escaped(html: &mut String, text: &str) {
    for char in text.chars() {
        match char {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            _ => html.push(char),
        }
    }
}
