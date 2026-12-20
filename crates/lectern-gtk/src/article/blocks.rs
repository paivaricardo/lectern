// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Markdown of an article as a small tree of blocks, for the provisional
//! reader (TAR-075). No GTK in here: the text comes from any site, so what it
//! may do is decided where it can be tested without a display.
//!
//! What the reader does not know becomes text; nothing the text says is lost,
//! except what is not text (the comments of the HTML, scripts and styles).
//! What would hurt is made harmless here, once:
//!
//! - **Links.** Only an `http` or `https` address stays a link; the text of any
//!   other (`javascript:`, `file:`, a relative one) is kept, with no link.
//! - **Depth.** Quotes and lists nest at most [`MAX_DEPTH`] deep; what is
//!   deeper is flattened into the level above, and the text stays.
//! - **Size.** A table of more than [`MAX_COLUMNS`] columns or [`MAX_CELLS`]
//!   cells is shown as text, one line a row.
//! - **Control characters** are dropped from every text, since Pango and the
//!   labels have no use for them.
//!
//! The reader never recurses on the depth of the text (it walks the events
//! with a stack of its own), and what it reads of HTML is walked to a bounded
//! depth.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use pulldown_cmark::{Alignment, Event, HeadingLevel, Parser, Tag, TagEnd};
use scraper::{ElementRef, Html, Node, Selector};
use url::Url;

/// The deepest that quotes and lists nest; the rest is flattened.
pub const MAX_DEPTH: usize = 8;

/// The widest table that is drawn as a table.
pub const MAX_COLUMNS: usize = 16;

/// The most cells that a table drawn as a table has.
pub const MAX_CELLS: usize = 1_500;

/// The longest address that stays a link, in bytes.
pub const MAX_ADDRESS: usize = 2_048;

/// How deep the HTML of a table is read; text deeper than this is plain.
const MAX_HTML_DEPTH: usize = 48;

/// The most that a merged cell spans.
const MAX_SPAN: usize = 100;

/// What an article is made of, from the top down.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Paragraph(Vec<Run>),
    Heading {
        level: u8,
        runs: Vec<Run>,
    },
    /// Text that keeps its lines and its spaces: code, a formula, a table that
    /// was too large to draw.
    Code(String),
    Quote(Vec<Block>),
    /// Its items, each a [`Block::Item`].
    List(Vec<Block>),
    Item {
        /// `•`, or the number and a dot.
        marker: String,
        blocks: Vec<Block>,
    },
    Footnote {
        label: String,
        blocks: Vec<Block>,
    },
    Table(Table),
    Image {
        /// As the text writes it: it is the key of the core's cache.
        address: String,
        /// What it says, which shows when the image does not.
        alt: String,
        /// Where it leads, when it is inside a link (the core writes a video
        /// as `[![poster](still)](video)`): a web address, as for any link.
        link: Option<Arc<str>>,
    },
    Rule,
}

/// A piece of a line of text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    Text { text: String, style: Style },
    Break,
}

/// How a run is written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is one mark of the text, and Pango takes them one by one"
)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub sup: bool,
    pub sub: bool,
    /// Always an `http` or `https` address (see [`web_address`]).
    pub link: Option<Arc<str>>,
}

/// A table that fits the grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub columns: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
}

/// A cell, placed.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
    pub columns: usize,
    pub rows: usize,
    pub header: bool,
    pub align: Align,
    /// Paragraphs and images only.
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

impl From<Alignment> for Align {
    fn from(alignment: Alignment) -> Self {
        match alignment {
            Alignment::Center => Self::Center,
            Alignment::Right => Self::End,
            Alignment::None | Alignment::Left => Self::Start,
        }
    }
}

/// The address of a link that the reader may open: `http` or `https`, with a
/// host, not too long. The address normalized, or `None`.
pub fn web_address(address: &str) -> Option<String> {
    let address = address.trim();
    if address.is_empty() || address.len() > MAX_ADDRESS {
        return None;
    }
    let url = Url::parse(address).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host()).then(|| url.to_string())
}

/// An address as the person reads it in a tooltip: with no mark of direction,
/// since U+202E turns round what it seems to say.
pub fn plain_address(address: &str) -> String {
    address
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
        })
        .collect()
}

/// `text` without its control characters, but for the line break and the tab.
pub fn clean(text: &str) -> Cow<'_, str> {
    let is_noise = |c: char| c.is_control() && c != '\n' && c != '\t';
    if text.chars().any(is_noise) {
        Cow::Owned(text.chars().filter(|&c| !is_noise(c)).collect())
    } else {
        Cow::Borrowed(text)
    }
}

/// Reads the Markdown that the core holds (`content::markdown::options`).
pub fn parse(markdown: &str) -> Vec<Block> {
    let mut reader = Reader::new();
    let options = lectern_core::content::markdown::options();
    for event in Parser::new_ext(markdown, options) {
        reader.event(event);
    }
    reader.finish()
}

/// The words of some runs, with no style.
pub fn runs_text(runs: &[Run]) -> String {
    runs.iter()
        .map(|run| match run {
            Run::Text { text, .. } => text.as_str(),
            Run::Break => " ",
        })
        .collect()
}

// --- Reading the events -------------------------------------------------------

enum Kind {
    Root,
    Quote,
    /// A container that was too deep: its blocks go to the one above.
    Flat,
    List {
        start: Option<u64>,
        count: u64,
    },
    Item(String),
    Footnote(String),
}

struct Frame {
    kind: Kind,
    blocks: Vec<Block>,
    /// Whether it counts for [`MAX_DEPTH`].
    deep: bool,
}

/// Something of a line: an image splits the text.
enum Piece {
    Run(Run),
    Image {
        address: String,
        alt: String,
        link: Option<Arc<str>>,
    },
}

struct ImageState {
    address: String,
    alt: String,
    link: Option<Arc<str>>,
    /// Images inside the alt text of this one.
    inside: u32,
}

#[derive(Default)]
struct TableState {
    aligns: Vec<Align>,
    /// The rows so far, each with whether it is the header.
    rows: Vec<(bool, Vec<Vec<Block>>)>,
    row: Vec<Vec<Block>>,
}

#[derive(Default)]
struct Marks {
    bold: u32,
    italic: u32,
    strike: u32,
    code: u32,
    sup: u32,
    sub: u32,
    links: Vec<Option<Arc<str>>>,
    /// What the marks say now, kept so that a text does not count them.
    current: Style,
}

impl Marks {
    fn refresh(&mut self) {
        self.current = Style {
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code: self.code > 0,
            sup: self.sup > 0,
            sub: self.sub > 0,
            link: self.links.iter().rev().find_map(Clone::clone),
        };
    }
}

struct Reader {
    frames: Vec<Frame>,
    depth: usize,
    pieces: Vec<Piece>,
    marks: Marks,
    image: Option<ImageState>,
    code: Option<String>,
    html: Option<String>,
    table: Option<TableState>,
}

impl Reader {
    fn new() -> Self {
        Self {
            frames: vec![Frame {
                kind: Kind::Root,
                blocks: Vec::new(),
                deep: false,
            }],
            depth: 0,
            pieces: Vec::new(),
            marks: Marks::default(),
            image: None,
            code: None,
            html: None,
            table: None,
        }
    }

    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(end) => self.end(end),
            Event::Text(text) => self.text(&text),
            Event::Code(text) | Event::InlineMath(text) => {
                self.styled(&text, |style| style.code = true);
            }
            Event::DisplayMath(text) => {
                self.flush_inline();
                self.push(Block::Code(clean(&text).trim_end().to_owned()));
            }
            Event::Html(text) => match &mut self.html {
                Some(html) => html.push_str(&text),
                None => self.html_block(&text),
            },
            Event::InlineHtml(text) => self.inline_html(&text),
            Event::FootnoteReference(label) => {
                let label = clip(&clean(&label), 40).into_owned();
                self.styled(&format!("[{label}]"), |style| style.sup = true);
            }
            Event::SoftBreak => self.text(" "),
            Event::HardBreak => {
                if self.image.is_none() {
                    self.pieces.push(Piece::Run(Run::Break));
                }
            }
            Event::Rule => {
                self.flush_inline();
                self.push(Block::Rule);
            }
            Event::TaskListMarker(_) => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph | Tag::Heading { .. } => self.flush_inline(),
            Tag::HtmlBlock => {
                self.flush_inline();
                self.html = Some(String::new());
            }
            Tag::BlockQuote(_) => self.open(Kind::Quote),
            Tag::CodeBlock(_) => {
                self.flush_inline();
                self.code = Some(String::new());
            }
            Tag::List(start) => self.open(Kind::List { start, count: 0 }),
            Tag::Item => {
                let marker = match self.frames.last_mut() {
                    Some(Frame {
                        kind: Kind::List { start, count },
                        ..
                    }) => {
                        let marker = start
                            .map_or_else(|| "•".to_owned(), |first| format!("{}.", first + *count));
                        *count += 1;
                        Some(marker)
                    }
                    _ => None,
                };
                match marker {
                    Some(marker) => self.open(Kind::Item(marker)),
                    None => self.open_flat(),
                }
            }
            Tag::FootnoteDefinition(label) => {
                self.open(Kind::Footnote(clip(&clean(&label), 40).into_owned()));
            }
            Tag::Table(aligns) => {
                self.flush_inline();
                self.table = Some(TableState {
                    aligns: aligns.into_iter().map(Align::from).collect(),
                    ..TableState::default()
                });
            }
            Tag::TableRow | Tag::TableCell => self.pieces.clear(),
            Tag::Emphasis => self.mark(|marks| marks.italic += 1),
            Tag::Strong => self.mark(|marks| marks.bold += 1),
            Tag::Strikethrough => self.mark(|marks| marks.strike += 1),
            Tag::Superscript => self.mark(|marks| marks.sup += 1),
            Tag::Subscript => self.mark(|marks| marks.sub += 1),
            Tag::Link { dest_url, .. } => {
                let link = web_address(&dest_url).map(Arc::from);
                self.mark(|marks| marks.links.push(link));
            }
            Tag::Image { dest_url, .. } => match &mut self.image {
                Some(image) => image.inside += 1,
                None => {
                    self.image = Some(ImageState {
                        address: dest_url.into_string(),
                        alt: String::new(),
                        link: self.marks.current.link.clone(),
                        inside: 0,
                    });
                }
            },
            _ => {}
        }
    }

    fn end(&mut self, end: TagEnd) {
        match end {
            TagEnd::Paragraph => self.flush_inline(),
            TagEnd::Heading(level) => {
                let blocks = self.take_inline(Some(heading_level(level)));
                self.extend(blocks);
            }
            TagEnd::HtmlBlock => {
                if let Some(html) = self.html.take() {
                    self.html_block(&html);
                }
            }
            TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item | TagEnd::FootnoteDefinition => {
                self.flush_inline();
                self.close();
            }
            TagEnd::CodeBlock => {
                if let Some(code) = self.code.take() {
                    self.push(Block::Code(code.trim_end_matches('\n').to_owned()));
                }
            }
            TagEnd::Table => self.end_table(),
            TagEnd::TableHead | TagEnd::TableRow => {
                let header = matches!(end, TagEnd::TableHead);
                if let Some(table) = &mut self.table {
                    let row = std::mem::take(&mut table.row);
                    table.rows.push((header, row));
                }
            }
            TagEnd::TableCell => {
                let blocks = self.take_inline(None);
                if let Some(table) = &mut self.table {
                    table.row.push(blocks);
                }
            }
            TagEnd::Emphasis => self.mark(|marks| marks.italic = marks.italic.saturating_sub(1)),
            TagEnd::Strong => self.mark(|marks| marks.bold = marks.bold.saturating_sub(1)),
            TagEnd::Strikethrough => {
                self.mark(|marks| marks.strike = marks.strike.saturating_sub(1));
            }
            TagEnd::Superscript => self.mark(|marks| marks.sup = marks.sup.saturating_sub(1)),
            TagEnd::Subscript => self.mark(|marks| marks.sub = marks.sub.saturating_sub(1)),
            TagEnd::Link => self.mark(|marks| {
                marks.links.pop();
            }),
            TagEnd::Image => match &mut self.image {
                Some(image) if image.inside > 0 => image.inside -= 1,
                Some(_) => {
                    if let Some(image) = self.image.take() {
                        self.pieces.push(Piece::Image {
                            address: image.address,
                            alt: image.alt.trim().to_owned(),
                            link: image.link,
                        });
                    }
                }
                None => {}
            },
            _ => {}
        }
    }

    // --- Text ---

    fn text(&mut self, text: &str) {
        let text = clean(text);
        if let Some(code) = &mut self.code {
            code.push_str(&text);
        } else if let Some(image) = &mut self.image {
            image.alt.push_str(&text);
        } else {
            let style = self.marks.current.clone();
            self.push_run(&text, style);
        }
    }

    fn styled(&mut self, text: &str, change: impl FnOnce(&mut Style)) {
        let text = clean(text);
        if let Some(image) = &mut self.image {
            image.alt.push_str(&text);
            return;
        }
        let mut style = self.marks.current.clone();
        change(&mut style);
        self.push_run(&text, style);
    }

    /// Adds text, joined to the run before it when they look the same, so that
    /// a text of a million small events is not a million runs.
    fn push_run(&mut self, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        if let Some(Piece::Run(Run::Text {
            text: last,
            style: last_style,
        })) = self.pieces.last_mut()
        {
            if *last_style == style {
                last.push_str(text);
                return;
            }
        }
        self.pieces.push(Piece::Run(Run::Text {
            text: text.to_owned(),
            style,
        }));
    }

    fn mark(&mut self, change: impl FnOnce(&mut Marks)) {
        change(&mut self.marks);
        self.marks.refresh();
    }

    /// The few tags that the core leaves in its Markdown, and any other
    /// written by hand: the tag is dropped and the text it holds stays.
    fn inline_html(&mut self, tag: &str) {
        if self.image.is_some() || self.code.is_some() {
            return;
        }
        let Some((name, closing)) = tag_name(tag) else {
            return;
        };
        let step = |count: &mut u32| {
            *count = if closing {
                count.saturating_sub(1)
            } else {
                count.saturating_add(1)
            };
        };
        match name.as_str() {
            "sub" => self.mark(|marks| step(&mut marks.sub)),
            "sup" => self.mark(|marks| step(&mut marks.sup)),
            "strong" | "b" => self.mark(|marks| step(&mut marks.bold)),
            "em" | "i" => self.mark(|marks| step(&mut marks.italic)),
            "del" | "s" | "strike" => self.mark(|marks| step(&mut marks.strike)),
            "code" | "tt" | "kbd" => self.mark(|marks| step(&mut marks.code)),
            "br" => self.pieces.push(Piece::Run(Run::Break)),
            _ => {}
        }
    }

    // --- Blocks ---

    fn push(&mut self, block: Block) {
        if let Some(frame) = self.frames.last_mut() {
            frame.blocks.push(block);
        }
    }

    fn extend(&mut self, blocks: Vec<Block>) {
        for block in blocks {
            self.push(block);
        }
    }

    fn open(&mut self, kind: Kind) {
        self.flush_inline();
        if self.depth >= MAX_DEPTH {
            self.open_flat();
            return;
        }
        self.depth += 1;
        self.frames.push(Frame {
            kind,
            blocks: Vec::new(),
            deep: true,
        });
    }

    fn open_flat(&mut self) {
        self.flush_inline();
        self.frames.push(Frame {
            kind: Kind::Flat,
            blocks: Vec::new(),
            deep: false,
        });
    }

    fn close(&mut self) {
        if self.frames.len() <= 1 {
            return;
        }
        let Some(frame) = self.frames.pop() else {
            return;
        };
        if frame.deep {
            self.depth = self.depth.saturating_sub(1);
        }
        let blocks = frame.blocks;
        match frame.kind {
            Kind::Root => {}
            Kind::Flat => self.extend(blocks),
            Kind::Quote => {
                if !blocks.is_empty() {
                    self.push(Block::Quote(blocks));
                }
            }
            Kind::List { .. } => {
                if !blocks.is_empty() {
                    self.push(Block::List(blocks));
                }
            }
            Kind::Item(marker) => self.push(Block::Item { marker, blocks }),
            Kind::Footnote(label) => self.push(Block::Footnote { label, blocks }),
        }
    }

    /// The text so far, as blocks, in the place the reader is in. Inside a
    /// table, a code block or a block of HTML the text is not a paragraph.
    fn flush_inline(&mut self) {
        if self.table.is_some() || self.code.is_some() || self.html.is_some() {
            return;
        }
        let blocks = self.take_inline(None);
        self.extend(blocks);
    }

    fn take_inline(&mut self, heading: Option<u8>) -> Vec<Block> {
        blocks_from(std::mem::take(&mut self.pieces), heading)
    }

    fn end_table(&mut self) {
        let Some(table) = self.table.take() else {
            return;
        };
        let columns = table
            .rows
            .iter()
            .map(|(_, cells)| cells.len())
            .max()
            .unwrap_or(0);
        let count: usize = table.rows.iter().map(|(_, cells)| cells.len()).sum();
        if columns == 0 {
            return;
        }
        if columns > MAX_COLUMNS || count > MAX_CELLS {
            let lines: Vec<String> = table
                .rows
                .iter()
                .map(|(_, cells)| {
                    cells
                        .iter()
                        .map(|blocks| blocks_text(blocks))
                        .collect::<Vec<_>>()
                        .join(" | ")
                })
                .collect();
            self.push(Block::Code(lines.join("\n")));
            return;
        }
        let rows = table.rows.len();
        let mut cells = Vec::with_capacity(count);
        for (row, (header, line)) in table.rows.into_iter().enumerate() {
            for (column, blocks) in line.into_iter().enumerate() {
                cells.push(Cell {
                    row,
                    column,
                    columns: 1,
                    rows: 1,
                    header,
                    align: table.aligns.get(column).copied().unwrap_or(Align::Start),
                    blocks,
                });
            }
        }
        self.push(Block::Table(Table {
            columns,
            rows,
            cells,
        }));
    }

    fn html_block(&mut self, raw: &str) {
        self.flush_inline();
        let blocks = blocks_from_html(raw);
        self.extend(blocks);
    }

    fn finish(mut self) -> Vec<Block> {
        if let Some(code) = self.code.take() {
            self.push(Block::Code(code.trim_end_matches('\n').to_owned()));
        }
        if let Some(html) = self.html.take() {
            self.html_block(&html);
        }
        if self.table.is_some() {
            self.end_table();
        }
        self.flush_inline();
        while self.frames.len() > 1 {
            self.close();
        }
        self.frames
            .pop()
            .map_or_else(Vec::new, |frame| frame.blocks)
    }
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// `text` cut to `chars` characters.
fn clip(text: &str, chars: usize) -> Cow<'_, str> {
    match text.char_indices().nth(chars) {
        Some((end, _)) => Cow::Owned(text[..end].to_owned()),
        None => Cow::Borrowed(text),
    }
}

/// The name of an HTML tag (`<Sub>`, `</sub>`, `<br/>`), lowercase, and whether
/// it closes. `None` for a comment, a declaration and what is not a tag.
fn tag_name(tag: &str) -> Option<(String, bool)> {
    let inner = tag.trim().strip_prefix('<')?;
    let (closing, inner) = match inner.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, inner),
    };
    let name: String = inner
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (!name.is_empty()).then_some((name, closing))
}

/// The pieces of a line as blocks: its text in paragraphs (or a heading), and
/// each image as a block of its own, in order.
fn blocks_from(pieces: Vec<Piece>, heading: Option<u8>) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let finish = |runs: &mut Vec<Run>, blocks: &mut Vec<Block>| {
        let runs = trimmed(std::mem::take(runs));
        if !runs.is_empty() {
            blocks.push(match heading {
                Some(level) => Block::Heading { level, runs },
                None => Block::Paragraph(runs),
            });
        }
    };
    for piece in pieces {
        match piece {
            Piece::Run(run) => runs.push(run),
            Piece::Image { address, alt, link } => {
                finish(&mut runs, &mut blocks);
                blocks.push(Block::Image { address, alt, link });
            }
        }
    }
    finish(&mut runs, &mut blocks);
    blocks
}

/// The runs without the breaks and the spaces at the two ends of the line, and
/// with nothing empty. A line of spaces is no runs.
fn trimmed(mut runs: Vec<Run>) -> Vec<Run> {
    while matches!(runs.last(), Some(Run::Break)) {
        runs.pop();
    }
    let leading = runs.iter().take_while(|run| **run == Run::Break).count();
    runs.drain(..leading);
    if let Some(Run::Text { text, .. }) = runs.first_mut() {
        *text = text.trim_start().to_owned();
    }
    if let Some(Run::Text { text, .. }) = runs.last_mut() {
        *text = text.trim_end().to_owned();
    }
    runs.retain(|run| !matches!(run, Run::Text { text, .. } if text.is_empty()));
    runs
}

/// The words of some blocks, with no style: what a table too large to draw
/// shows in each cell.
fn blocks_text(blocks: &[Block]) -> String {
    let mut text = String::new();
    for block in blocks {
        let part = match block {
            Block::Paragraph(runs) | Block::Heading { runs, .. } => runs_text(runs),
            Block::Image { alt, .. } => alt.clone(),
            _ => String::new(),
        };
        if !text.is_empty() && !part.is_empty() {
            text.push(' ');
        }
        text.push_str(&part);
    }
    text
}

// --- HTML ---------------------------------------------------------------------

/// The blocks of a block of HTML. The core writes two kinds: a table (from
/// `<table>` to `</table>`) and the comment `<!-- -->` between two lists.
/// Anything else, written by hand, is read for its text.
fn blocks_from_html(raw: &str) -> Vec<Block> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || (trimmed.starts_with("<!--") && trimmed.ends_with("-->")) {
        return Vec::new();
    }
    let fragment = Html::parse_fragment(trimmed);
    let root = fragment.root_element();
    if let Ok(selector) = Selector::parse("table") {
        if let Some(table) = root.select(&selector).next() {
            return html_table(table);
        }
    }
    let mut pieces = Vec::new();
    walk(root, &Style::default(), 0, &mut pieces);
    blocks_from(pieces, None)
}

/// The blocks of one element, read for its text and images.
fn element_blocks(element: ElementRef<'_>) -> Vec<Block> {
    let mut pieces = Vec::new();
    walk(element, &Style::default(), 0, &mut pieces);
    blocks_from(pieces, None)
}

/// A table of the HTML that the core writes, placed in its grid.
fn html_table(table: ElementRef<'_>) -> Vec<Block> {
    let mut out = Vec::new();
    let (Ok(rows_selector), Ok(caption_selector)) =
        (Selector::parse("tr"), Selector::parse("caption"))
    else {
        return out;
    };
    for caption in table
        .select(&caption_selector)
        .filter(|caption| is_own(table, *caption))
    {
        out.extend(element_blocks(caption));
    }

    let mut placed: Vec<Cell> = Vec::new();
    let mut taken: HashSet<(usize, usize)> = HashSet::new();
    let mut columns = 0_usize;
    let mut last_row = 0_usize;
    for (row, line) in table
        .select(&rows_selector)
        .filter(|line| is_own(table, *line))
        .enumerate()
    {
        let mut column = 0;
        for cell in line.children().filter_map(ElementRef::wrap) {
            let name = cell.value().name();
            if name != "td" && name != "th" {
                continue;
            }
            while taken.contains(&(row, column)) {
                column += 1;
            }
            let span = |attribute: &str| {
                cell.value()
                    .attr(attribute)
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .map_or(1, |value| value.clamp(1, MAX_SPAN))
            };
            let (across, down) = (span("colspan"), span("rowspan"));
            if placed.len() >= MAX_CELLS || column + across > MAX_COLUMNS {
                out.push(Block::Code(html_table_text(table)));
                return out;
            }
            for r in row..row + down {
                for c in column..column + across {
                    taken.insert((r, c));
                }
            }
            placed.push(Cell {
                row,
                column,
                columns: across,
                rows: down,
                header: name == "th",
                align: Align::Start,
                blocks: element_blocks(cell),
            });
            columns = columns.max(column + across);
            last_row = last_row.max(row + down);
            column += across;
        }
    }
    if !placed.is_empty() {
        out.push(Block::Table(Table {
            columns,
            rows: last_row,
            cells: placed,
        }));
    }
    out
}

/// Whether a row or a caption is of `table`, and not of a table inside it.
fn is_own(table: ElementRef<'_>, part: ElementRef<'_>) -> bool {
    part.ancestors()
        .filter_map(ElementRef::wrap)
        .find(|around| around.value().name() == "table")
        .is_some_and(|nearest| nearest == table)
}

/// The text of a table, a line for each row.
fn html_table_text(table: ElementRef<'_>) -> String {
    let Ok(rows_selector) = Selector::parse("tr") else {
        return String::new();
    };
    table
        .select(&rows_selector)
        .filter(|line| is_own(table, *line))
        .map(|line| {
            line.children()
                .filter_map(ElementRef::wrap)
                .filter(|cell| matches!(cell.value().name(), "td" | "th"))
                .map(|cell| blocks_text(&element_blocks(cell)))
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text and the few inline elements of `element`, as pieces of a line.
/// Deeper than [`MAX_HTML_DEPTH`] it is plain text.
fn walk(element: ElementRef<'_>, style: &Style, depth: usize, out: &mut Vec<Piece>) {
    if depth >= MAX_HTML_DEPTH {
        let text = element.text().collect::<String>();
        push_text(out, &text, style);
        return;
    }
    for child in element.children() {
        let Node::Element(_) = child.value() else {
            if let Node::Text(text) = child.value() {
                push_text(out, &text.text, style);
            }
            continue;
        };
        let Some(inner) = ElementRef::wrap(child) else {
            continue;
        };
        let name = inner.value().name();
        let mut next = style.clone();
        match name {
            "script" | "style" | "template" => continue,
            "b" | "strong" => next.bold = true,
            "i" | "em" => next.italic = true,
            "s" | "del" | "strike" => next.strike = true,
            "code" | "tt" | "kbd" => next.code = true,
            "sub" => next.sub = true,
            "sup" => next.sup = true,
            "a" => {
                if let Some(link) = inner.value().attr("href").and_then(web_address) {
                    next.link = Some(Arc::from(link));
                }
            }
            "br" => {
                out.push(Piece::Run(Run::Break));
                continue;
            }
            "img" => {
                let address = inner.value().attr("src").unwrap_or_default();
                let alt = inner.value().attr("alt").unwrap_or_default();
                out.push(Piece::Image {
                    address: address.to_owned(),
                    alt: clean(alt).trim().to_owned(),
                    link: style.link.clone(),
                });
                continue;
            }
            _ => {}
        }
        let is_block = matches!(
            name,
            "p" | "div"
                | "li"
                | "tr"
                | "pre"
                | "blockquote"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
        );
        let end_line = |out: &mut Vec<Piece>| {
            if matches!(out.last(), Some(Piece::Run(Run::Text { .. }))) {
                out.push(Piece::Run(Run::Break));
            }
        };
        if is_block {
            end_line(out);
        }
        match name {
            "li" => push_text(out, "• ", &next),
            "td" | "th" if matches!(out.last(), Some(Piece::Run(Run::Text { .. }))) => {
                push_text(out, " | ", style);
            }
            _ => {}
        }
        if name == "pre" {
            let text = inner.text().collect::<String>();
            let code = Style { code: true, ..next };
            for (at, line) in clean(&text).trim_end().split('\n').enumerate() {
                if at > 0 {
                    out.push(Piece::Run(Run::Break));
                }
                if !line.is_empty() {
                    out.push(Piece::Run(Run::Text {
                        text: line.to_owned(),
                        style: code.clone(),
                    }));
                }
            }
        } else {
            walk(inner, &next, depth + 1, out);
        }
        if is_block {
            end_line(out);
        }
    }
}

/// Text of HTML: the white space of the source is one space.
fn push_text(out: &mut Vec<Piece>, text: &str, style: &Style) {
    let text = clean(text);
    let mut collapsed = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = true;
        } else {
            if space {
                collapsed.push(' ');
                space = false;
            }
            collapsed.push(c);
        }
    }
    if space {
        collapsed.push(' ');
    }
    if collapsed.is_empty() {
        return;
    }
    if let Some(Piece::Run(Run::Text {
        text: last,
        style: last_style,
    })) = out.last_mut()
    {
        if last_style == style {
            last.push_str(&collapsed);
            return;
        }
    }
    out.push(Piece::Run(Run::Text {
        text: collapsed,
        style: style.clone(),
    }));
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::testing::display::processor_time;

    /// The runs, with a line break where the text breaks its line.
    fn lines_of(runs: &[Run]) -> String {
        runs.iter()
            .map(|run| match run {
                Run::Text { text, .. } => text.as_str(),
                Run::Break => "\n",
            })
            .collect()
    }

    fn text_of(block: &Block) -> String {
        match block {
            Block::Paragraph(runs) | Block::Heading { runs, .. } => runs_text(runs),
            Block::Code(text) => text.clone(),
            Block::Quote(blocks)
            | Block::List(blocks)
            | Block::Item { blocks, .. }
            | Block::Footnote { blocks, .. } => {
                blocks.iter().map(text_of).collect::<Vec<_>>().join("\n")
            }
            Block::Table(table) => table
                .cells
                .iter()
                .map(|cell| cell.blocks.iter().map(text_of).collect::<String>())
                .collect::<Vec<_>>()
                .join(" | "),
            Block::Image { alt, .. } => alt.clone(),
            Block::Rule => String::new(),
        }
    }

    fn all_text(blocks: &[Block]) -> String {
        blocks.iter().map(text_of).collect::<Vec<_>>().join("\n")
    }

    /// How deep the containers go.
    fn depth(blocks: &[Block]) -> usize {
        blocks
            .iter()
            .map(|block| match block {
                Block::Quote(inner)
                | Block::List(inner)
                | Block::Item { blocks: inner, .. }
                | Block::Footnote { blocks: inner, .. } => 1 + depth(inner),
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }

    fn links(runs: &[Run]) -> Vec<String> {
        runs.iter()
            .filter_map(|run| match run {
                Run::Text { style, .. } => style.link.as_ref().map(ToString::to_string),
                Run::Break => None,
            })
            .collect()
    }

    #[test]
    fn a_paragraph_keeps_its_marks_and_its_https_link() {
        let blocks =
            parse("Some **bold**, *soft* and `code` with [a link](https://example.com/a?b=1&c=2).");

        let [Block::Paragraph(runs)] = blocks.as_slice() else {
            panic!("one paragraph: {blocks:?}");
        };
        assert_eq!(runs_text(runs), "Some bold, soft and code with a link.");
        assert!(runs
            .iter()
            .any(|run| matches!(run, Run::Text { text, style } if text == "bold" && style.bold)));
        assert!(runs
            .iter()
            .any(|run| matches!(run, Run::Text { text, style } if text == "soft" && style.italic)));
        assert!(runs
            .iter()
            .any(|run| matches!(run, Run::Text { text, style } if text == "code" && style.code)));
        assert_eq!(links(runs), ["https://example.com/a?b=1&c=2"]);
    }

    #[test]
    fn a_link_that_is_not_a_web_address_keeps_its_text_and_loses_the_link() {
        for address in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "file:///etc/passwd",
            "data:text/html;base64,AAAA",
            "ftp://example.com/a",
            "/relative/path",
            "#footnote",
            "http://",
            "mailto:a@example.com",
        ] {
            let blocks = parse(&format!("see [the text]({address}) here"));

            let [Block::Paragraph(runs)] = blocks.as_slice() else {
                panic!("one paragraph for {address}: {blocks:?}");
            };
            assert_eq!(runs_text(runs), "see the text here", "{address}");
            assert!(links(runs).is_empty(), "{address} stayed a link");
        }
    }

    #[test]
    fn a_link_with_a_very_long_address_is_not_a_link() {
        let blocks = parse(&format!(
            "[a](https://example.com/{})",
            "x".repeat(MAX_ADDRESS)
        ));

        let [Block::Paragraph(runs)] = blocks.as_slice() else {
            panic!("one paragraph");
        };
        assert!(links(runs).is_empty());
    }

    #[test]
    fn markup_and_controls_in_the_text_are_only_text() {
        let blocks =
            parse("# <b>Title</b> &amp; <span foreground=\"red\">x</span>\n\nA\u{1}B\u{0}C\u{7f}D");

        assert_eq!(text_of(&blocks[0]), "Title &amp; x".replace("&amp;", "&"));
        assert_eq!(text_of(&blocks[1]), "ABCD");
    }

    #[test]
    fn a_gfm_table_has_its_cells_in_a_grid_with_the_header_and_the_alignments() {
        let blocks = parse("| Name | Count |\n| :--- | ---: |\n| a | 1 |\n| b | 2 |");

        let [Block::Table(table)] = blocks.as_slice() else {
            panic!("one table: {blocks:?}");
        };
        assert_eq!((table.columns, table.rows, table.cells.len()), (2, 3, 6));
        let first = &table.cells[0];
        assert!(first.header);
        assert_eq!((first.row, first.column), (0, 0));
        assert_eq!(first.align, Align::Start);
        let count = &table.cells[1];
        assert!(count.header && count.align == Align::End);
        let last = table.cells.last().expect("a cell");
        assert!(!last.header);
        assert_eq!((last.row, last.column), (2, 1));
        assert_eq!(all_text(&last.blocks), "2");
    }

    #[test]
    fn a_table_of_five_hundred_columns_becomes_text() {
        let header = (0..500)
            .map(|n| format!("h{n}"))
            .collect::<Vec<_>>()
            .join(" | ");
        let rule = vec!["---"; 500].join(" | ");
        let row = (0..500)
            .map(|n| format!("c{n}"))
            .collect::<Vec<_>>()
            .join(" | ");

        let blocks = parse(&format!("| {header} |\n| {rule} |\n| {row} |"));

        let [Block::Code(text)] = blocks.as_slice() else {
            panic!("the table becomes text: {} blocks", blocks.len());
        };
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("h499") && text.contains("c0 | c1"));
    }

    #[test]
    fn a_table_of_too_many_cells_becomes_text() {
        let mut markdown = String::from("| a | b |\n| - | - |\n");
        for n in 0..MAX_CELLS {
            let _ = writeln!(markdown, "| {n} | x |");
        }

        let blocks = parse(&markdown);

        assert!(matches!(blocks.as_slice(), [Block::Code(_)]));
    }

    #[test]
    fn an_html_table_of_too_many_cells_becomes_text() {
        let row = format!("<tr>{}</tr>", "<td>x</td>".repeat(MAX_COLUMNS));
        let rows = row.repeat(MAX_CELLS / MAX_COLUMNS + 2);

        let blocks = parse(&format!("<table>{rows}</table>"));

        assert!(matches!(blocks.as_slice(), [Block::Code(_)]), "{blocks:?}");
    }

    #[test]
    fn a_code_block_keeps_its_lines_and_its_spaces() {
        let blocks = parse("```rust\nfn main() {\n    println!(\"<b>\");\n}\n```\n\nafter");

        assert_eq!(
            blocks[0],
            Block::Code("fn main() {\n    println!(\"<b>\");\n}".to_owned())
        );
        assert_eq!(text_of(&blocks[1]), "after");
    }

    #[test]
    fn a_footnote_is_a_reference_in_the_text_and_a_block_at_the_end() {
        let blocks = parse("Text[^1] goes on.\n\n[^1]: The note, with *style*.");

        assert_eq!(text_of(&blocks[0]), "Text[1] goes on.");
        let Block::Paragraph(runs) = &blocks[0] else {
            panic!("a paragraph");
        };
        assert!(runs
            .iter()
            .any(|run| matches!(run, Run::Text { text, style } if text == "[1]" && style.sup)));
        let Block::Footnote { label, blocks } = &blocks[1] else {
            panic!("a footnote: {blocks:?}");
        };
        assert_eq!(label, "1");
        assert_eq!(all_text(blocks), "The note, with style.");
    }

    #[test]
    fn an_image_splits_the_text_and_keeps_its_address_and_its_alt() {
        let blocks = parse("Before ![a *fine* view](https://example.com/a.png \"t\") after.");

        assert_eq!(blocks.len(), 3, "{blocks:?}");
        assert_eq!(text_of(&blocks[0]), "Before");
        assert_eq!(
            blocks[1],
            Block::Image {
                address: "https://example.com/a.png".to_owned(),
                alt: "a fine view".to_owned(),
                link: None
            }
        );
        assert_eq!(text_of(&blocks[2]), "after.");
    }

    #[test]
    fn an_image_inside_a_link_keeps_the_link_and_the_core_writes_a_video_so() {
        let blocks =
            parse("[![A video](https://example.com/still.jpg)](https://example.com/video.mp4)");

        let [Block::Image { address, alt, link }] = blocks.as_slice() else {
            panic!("one image: {blocks:?}");
        };
        assert_eq!(address, "https://example.com/still.jpg");
        assert_eq!(alt, "A video");
        assert_eq!(link.as_deref(), Some("https://example.com/video.mp4"));
    }

    #[test]
    fn an_image_inside_a_link_that_is_not_a_web_one_has_no_link() {
        let blocks = parse("[![pic](https://example.com/a.png)](javascript:alert(1))");

        let [Block::Image { link, .. }] = blocks.as_slice() else {
            panic!("one image: {blocks:?}");
        };
        assert!(link.is_none());
    }

    #[test]
    fn an_html_image_inside_a_link_keeps_the_link() {
        let blocks = parse(
            "<p><a href=\"https://example.com/v\"><img src=\"https://example.com/p.png\" alt=\"poster\"></a></p>",
        );

        let image = blocks
            .iter()
            .find_map(|block| match block {
                Block::Image { link, .. } => Some(link.clone()),
                _ => None,
            })
            .expect("an image");
        assert_eq!(image.as_deref(), Some("https://example.com/v"));
    }

    #[test]
    fn an_image_beside_the_link_and_not_inside_it_has_none() {
        let blocks = parse("![pic](https://example.com/a.png) [text](https://example.com/b)");

        let [Block::Image { link, .. }, _] = blocks.as_slice() else {
            panic!("an image and a paragraph: {blocks:?}");
        };
        assert!(link.is_none());
    }

    #[test]
    fn a_table_inside_a_table_comes_out_once() {
        let blocks = parse(
            "<table><tr><td>outer</td><td><table><tr><td>inner</td></tr></table></td></tr></table>",
        );

        let all = blocks.iter().map(text_of).collect::<Vec<_>>().join("\n");
        assert_eq!(all.matches("inner").count(), 1, "{all}");
        assert_eq!(all.matches("outer").count(), 1, "{all}");
        let [Block::Table(table)] = blocks.as_slice() else {
            panic!("one table: {blocks:?}");
        };
        assert_eq!((table.rows, table.columns), (1, 2));
    }

    #[test]
    fn a_table_inside_a_table_too_big_for_a_grid_comes_out_once_in_the_text_too() {
        let wide = "<td>x</td>".repeat(MAX_COLUMNS + 1);
        let blocks = parse(&format!(
            "<table><tr>{wide}<td><table><tr><td>inner</td></tr></table></td></tr></table>"
        ));

        let [Block::Code(text)] = blocks.as_slice() else {
            panic!("text: {blocks:?}");
        };
        assert_eq!(text.matches("inner").count(), 1, "{text}");
        assert_eq!(text.lines().count(), 1, "one row: {text}");
    }

    #[test]
    fn a_list_and_a_paragraph_in_html_do_not_stick_to_the_text_before_them() {
        let blocks = parse("<div>Before<ul><li>one</li><li>two</li></ul><p>After</p></div>");

        let Block::Paragraph(runs) = &blocks[0] else {
            panic!("a paragraph: {blocks:?}");
        };
        assert_eq!(lines_of(runs), "Before\n• one\n• two\nAfter", "{blocks:?}");
    }

    #[test]
    fn code_in_a_cell_keeps_its_lines_and_its_spaces() {
        let blocks = parse(
            "<table><tr><td><pre>fn main() {\n    run();\n}</pre></td><td>note</td></tr></table>",
        );

        let [Block::Table(table)] = blocks.as_slice() else {
            panic!("one table: {blocks:?}");
        };
        let Block::Paragraph(runs) = &table.cells[0].blocks[0] else {
            panic!("a paragraph: {:?}", table.cells[0].blocks);
        };
        assert_eq!(lines_of(runs), "fn main() {\n    run();\n}");
        assert!(runs
            .iter()
            .all(|run| matches!(run, Run::Break)
                || matches!(run, Run::Text { style, .. } if style.code)));
    }

    #[test]
    fn a_plain_address_has_no_mark_of_direction() {
        assert_eq!(
            plain_address("https://example.com/\u{202E}fdp.exe\u{2066}x\u{200F}"),
            "https://example.com/fdp.exex"
        );
    }

    #[test]
    fn an_image_inside_the_alt_text_of_another_does_not_end_it() {
        let blocks = parse(
            "![outer ![inner](https://example.com/i.png) text](https://example.com/o.png)\n\nafter",
        );

        assert_eq!(blocks.len(), 2, "{blocks:?}");
        assert_eq!(
            blocks[0],
            Block::Image {
                address: "https://example.com/o.png".to_owned(),
                alt: "outer inner text".to_owned(),
                link: None
            }
        );
        assert_eq!(text_of(&blocks[1]), "after");
    }

    #[test]
    fn lists_are_marked_in_order_and_start_where_the_text_says() {
        let blocks = parse("1. one\n2. two\n\n- a\n- b");

        let [Block::List(numbered), Block::List(bullets)] = blocks.as_slice() else {
            panic!("two lists: {blocks:?}");
        };
        let markers = |items: &[Block]| {
            items
                .iter()
                .map(|item| match item {
                    Block::Item { marker, .. } => marker.clone(),
                    other => panic!("not an item: {other:?}"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(markers(numbered), ["1.", "2."]);
        assert_eq!(markers(bullets), ["•", "•"]);
        assert_eq!(parse("7. a\n8. b").len(), 1);
    }

    #[test]
    fn what_the_core_leaves_as_html_in_the_markdown_is_read() {
        let blocks = parse("H<sub>2</sub>O and x<sup>2</sup>, <del>old</del> and <strong>bold</strong><br>next <!-- c -->end");

        let [Block::Paragraph(runs)] = blocks.as_slice() else {
            panic!("one paragraph: {blocks:?}");
        };
        assert_eq!(runs_text(runs), "H2O and x2, old and bold next end");
        assert!(runs
            .iter()
            .any(|run| matches!(run, Run::Text { text, style } if text == "2" && style.sub)));
        assert!(runs
            .iter()
            .any(|run| matches!(run, Run::Text { text, style } if text == "old" && style.strike)));
        assert!(runs.contains(&Run::Break));
    }

    #[test]
    fn the_comment_between_two_lists_is_not_text_and_other_html_is() {
        let blocks = parse(
            "- a\n\n<!-- -->\n\n- b\n\n<div>Hello <i>there</i><script>alert(1)</script></div>",
        );

        assert_eq!(blocks.len(), 3, "{blocks:?}");
        assert_eq!(text_of(&blocks[2]), "Hello there");
    }

    #[test]
    fn an_html_table_keeps_its_merged_cells_its_images_and_its_caption() {
        let blocks = parse(
            "<table>\n<caption>The caption</caption>\n<tr><th colspan=\"2\">Wide</th><th>C</th></tr>\n<tr><td rowspan=\"2\">tall</td><td>b</td><td><img src=\"https://example.com/i.png\" alt=\"pic\"> and <a href=\"javascript:x\">link</a></td></tr>\n<tr><td>d</td><td>e</td></tr>\n</table>",
        );

        assert_eq!(text_of(&blocks[0]), "The caption");
        let Block::Table(table) = &blocks[1] else {
            panic!("a table: {blocks:?}");
        };
        assert_eq!((table.columns, table.rows), (3, 3));
        let at = |row: usize, column: usize| {
            table
                .cells
                .iter()
                .find(|cell| cell.row == row && cell.column == column)
                .unwrap_or_else(|| panic!("no cell at {row}, {column}"))
        };
        assert_eq!((at(0, 0).columns, at(0, 0).header), (2, true));
        assert_eq!(at(1, 0).rows, 2);
        // The tall cell takes (2, 0): the next cell of that row goes to column 1.
        assert_eq!(all_text(&at(2, 1).blocks), "d");
        assert_eq!(all_text(&at(2, 2).blocks), "e");
        assert!(
            matches!(&at(1, 2).blocks[0], Block::Image { address, alt, .. } if address == "https://example.com/i.png" && alt == "pic")
        );
        let Block::Paragraph(runs) = &at(1, 2).blocks[1] else {
            panic!("the text after the image");
        };
        assert_eq!(runs_text(runs), "and link");
        assert!(links(runs).is_empty(), "javascript: is not a link");
    }

    #[test]
    fn an_html_table_of_five_hundred_columns_becomes_text() {
        let cells = (0..500).fold(String::new(), |mut cells, n| {
            let _ = write!(cells, "<td>c{n}</td>");
            cells
        });

        let blocks = parse(&format!("<table><tr>{cells}</tr><tr>{cells}</tr></table>"));

        let [Block::Code(text)] = blocks.as_slice() else {
            panic!("text: {} blocks", blocks.len());
        };
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("c499"));
    }

    #[test]
    fn quotes_and_lists_a_thousand_deep_are_flattened_and_keep_their_text() {
        let quotes = format!("{}deep text", "> ".repeat(1_000));
        let blocks = parse(&quotes);
        assert!(depth(&blocks) <= MAX_DEPTH, "depth {}", depth(&blocks));
        assert_eq!(all_text(&blocks), "deep text");

        let mut lists = String::new();
        for level in 0..1_000 {
            let _ = writeln!(lists, "{}- item {level}", "  ".repeat(level.min(40)));
        }
        let blocks = parse(&lists);
        assert!(depth(&blocks) <= MAX_DEPTH, "depth {}", depth(&blocks));
        assert!(all_text(&blocks).contains("item 999"));
    }

    #[test]
    fn five_megabytes_of_text_are_read_without_hanging_whatever_their_shape() {
        let shapes = [
            (
                "paragraphs",
                "A line of words that goes on for a while.\n\n".repeat(120_000),
            ),
            ("one paragraph", "word ".repeat(1_000_000)),
            ("one word", "x".repeat(5_000_000)),
            ("quotes", ">".repeat(5_000_000)),
            ("emphasis", "*a ".repeat(1_700_000)),
            ("links", "[a](https://example.com) ".repeat(200_000)),
            ("code", format!("```\n{}\n```", "line\n".repeat(1_000_000))),
            ("html", "<b>".repeat(1_500_000)),
            ("list", "- item\n".repeat(700_000)),
        ];
        // What it must not do is to hang: it is the work that is limited, as
        // the processor counts it, and not the time that goes by while a slow
        // machine gives its turns to other tests.
        for (name, markdown) in shapes {
            let (started, cpu) = (Instant::now(), processor_time());
            let blocks = parse(&markdown);
            let took = match (cpu, processor_time()) {
                (Some(before), Some(after)) => after.saturating_sub(before),
                _ => started.elapsed(),
            };
            assert!(took < Duration::from_secs(20), "{name} took {took:?}");
            drop(blocks);
        }
    }

    #[test]
    fn html_nested_a_hundred_thousand_deep_is_read_without_overflowing_the_stack() {
        let deep = format!(
            "<table><tr><td>{}text{}</td></tr></table>",
            "<span>".repeat(100_000),
            "</span>".repeat(100_000)
        );

        let blocks = parse(&deep);

        assert!(all_text(&blocks).contains("text"));
    }

    #[test]
    fn nothing_is_lost_when_a_text_has_no_structure_at_all() {
        assert!(parse("").is_empty());
        assert!(parse("   \n\n  ").is_empty());
        assert_eq!(all_text(&parse("plain")), "plain");
    }

    #[test]
    fn web_address_takes_only_http_and_https_with_a_host() {
        assert_eq!(
            web_address(" https://example.com/a b "),
            Some("https://example.com/a%20b".to_owned())
        );
        assert!(web_address("http://example.com").is_some());
        for refused in [
            "",
            "javascript:1",
            "file:///a",
            "https:",
            "//example.com",
            "example.com",
        ] {
            assert_eq!(web_address(refused), None, "{refused}");
        }
    }
}
