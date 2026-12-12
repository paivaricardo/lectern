// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page as the reader shows it, in an HTML small and strict enough for
//! [`super::write`] to turn into Markdown without surprises: blocks inside
//! blocks, inline content only inside paragraphs, headings and cells.
//!
//! It walks the page once, in document order. Most elements only start or
//! end a block; the ones with rules of their own (figures, media, tables,
//! footnotes, code) have a method each.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::balance::ENDS;
use super::buttons;
use super::footnotes::Footnotes;
use super::formulas::{self, MATH, MATHJAX, MATHJAX_DRAWN, MATHJAX_MATH};
use super::leaf::{note_references, push_escaped, Addresses, Leaf, Mark, Syntax};
use super::links::Links;
use super::media::{self, Picture};
use super::tables::{span, tables, Table};
use super::tree::{Content, Tree};

/// The element for Markdown, or HTML kept in it, that is a block by itself.
pub(super) const VERBATIM_BLOCK: &str = "x-md-block";

/// The element for a footnote; its number is in [`NUMBER`].
pub(super) const NOTE: &str = "x-note";
pub(super) const NUMBER: &str = "data-number";

/// The class of the link to edit a section, beside each heading of Wikipedia
/// and of every other `MediaWiki`.
const EDIT_LINK: &str = "mw-editsection";

/// The classes that the highlighters of code give to the number of a line:
/// Pygments, Rouge, Chroma and the ones that run in the page.
const LINE_NUMBER: &[&str] = &[
    "hljs-ln-numbers",
    "line-number",
    "lineno",
    "linenos",
    "linenumber",
    "ln",
    "lnt",
];

/// Prism's class for a listing that has numbers: it goes on the whole `<pre>`,
/// and so it is no number there, but on an element inside the code it is.
const NUMBERED_LISTING: &[&str] = &["line-numbers"];

/// How deep quotes, lists and cells nest. What is deeper joins the block
/// around it; no reader could show it, and Markdown indents every line once
/// for each level.
const MAX_NESTING: usize = 12;

#[derive(Debug, Default)]
pub(super) struct Arranged {
    pub(super) html: String,
    /// The addresses of the images, each once, in order.
    pub(super) images: Vec<String>,
    /// Whether there is anything to read or to see.
    pub(super) has_content: bool,
}

/// How many times the marks of a page are opened beyond once for each element
/// that is one; past that the text goes without. It is more than any article
/// needs, and keeps a small page from becoming a very large text: the bold
/// around many blocks, or lines, is written in each.
const CARRIED_MARKS: usize = 10_000;

/// How many times a page is arranged until every footnote has both its
/// parts. Once is enough for all but the strangest.
const ROUNDS: usize = 3;

pub(super) fn arrange(tree: &Tree, links: &Links<'_>) -> Arranged {
    let known = Known {
        tables: tables(tree),
        controls: buttons::controls(tree),
        copies: &media::copies(tree, links) | &formulas::copies(tree),
        text_before: text_before(tree),
        goes_on: goes_on(tree),
    };
    let mut refused = HashSet::new();
    for _ in 0..ROUNDS {
        let notes = Footnotes::find(tree, links, &known.tables, &refused);
        let mut arranger = Arranger::new(tree, links, &known, notes);
        arranger.walk(0, tree.len());
        match arranger.finish() {
            Ok(page) => return page,
            Err(unpaired) => refused.extend(unpaired),
        }
    }
    let mut arranger = Arranger::new(tree, links, &known, Footnotes::default());
    arranger.walk(0, tree.len());
    arranger.finish().unwrap_or_default()
}

/// What is known of the page before it is arranged.
struct Known {
    tables: HashMap<usize, Table>,
    /// The buttons to leave out.
    controls: HashSet<usize>,
    /// The images and the formulas not to repeat.
    copies: HashSet<usize>,
    /// How much text comes before each node, and before the end.
    text_before: Vec<usize>,
    /// The elements that a block keeps from ending: see [`goes_on`].
    goes_on: HashSet<usize>,
}

/// What to do at the end of an element.
enum Leave {
    Nothing,
    /// End the block, if one is open.
    Block,
    Paragraph,
    Mark,
    /// A block whose text is marked as a whole.
    MarkedBlock,
    Quote,
    /// How a character of a `<ruby>` is read.
    Reading,
    /// A button, kept for its label: the text after it, where it starts a
    /// word, is apart from it.
    Button(usize),
    Heading,
    Figure,
    Caption,
    /// Close the containers opened since there were this many.
    Container(usize),
    Cell,
    Row,
    Gfm,
    Html,
    Layout,
    Note(usize),
}

/// A block that holds blocks.
struct Container {
    kind: Kind,
    /// The closing tag.
    close: &'static str,
    /// Where its opening tag starts, and where its content does.
    start: usize,
    body: usize,
    /// Whether it stays even without content.
    is_kept: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    List,
    Item,
    /// An item the page forgot: a list right inside another.
    LooseItem,
    Quote,
    Cell,
    /// A part of an HTML table, which holds no text itself.
    TablePart,
}

/// An image, or the link to a video or an audio, and its caption, until
/// something else comes.
#[derive(Default)]
struct Figure {
    picture: Option<Written>,
    caption: Option<Written>,
}

#[derive(Debug, Default)]
struct Written {
    html: String,
    images: Vec<String>,
}

impl Written {
    fn push(&mut self, other: Self) {
        self.html.push_str(&other.html);
        self.images.extend(other.images);
    }
}

/// Where a heading is.
struct LastHeading {
    start: usize,
    end: usize,
    /// Footnotes came after it. If nothing else does, it goes with them.
    has_notes: bool,
}

/// A part of the page whose text is one leaf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whole {
    Caption,
    /// Of a GFM table.
    Cell,
}

/// One flow of blocks: the page itself, a footnote or a table. The last two
/// interrupt the one they are in.
#[derive(Default)]
struct Page {
    written: Written,
    /// Kept as HTML in the Markdown.
    is_html: bool,
    containers: Vec<Container>,
    figures: Vec<Figure>,
    /// The marks of the elements around, outermost first; none for one that
    /// is over, though its element is not.
    marks: Vec<Option<Mark>>,
    leaf: Option<Leaf>,
    /// What the open leaf is, when it is one whatever blocks are inside:
    /// those are only lines of it.
    whole: Option<Whole>,
    /// The level of the heading the next text belongs to.
    heading: Option<u8>,
    /// The last heading written.
    last_heading: Option<LastHeading>,
    /// Rows written so far, in a GFM table.
    rows: usize,
    /// A footnote whose text has not started.
    starts_note: bool,
}

impl Page {
    fn new(is_html: bool) -> Self {
        Self {
            is_html,
            ..Self::default()
        }
    }
}

struct Arranger<'a> {
    tree: &'a Tree,
    links: &'a Links<'a>,
    known: &'a Known,
    notes: Footnotes,
    addresses: Addresses,
    /// How many marks can still be opened.
    openings: usize,
    /// The tables around, with what each is written as.
    in_tables: Vec<Table>,
    page: Page,
    outer: Vec<Page>,
    written_notes: BTreeMap<usize, Written>,
}

impl<'a> Arranger<'a> {
    fn new(tree: &'a Tree, links: &'a Links<'a>, known: &'a Known, notes: Footnotes) -> Self {
        Self {
            tree,
            links,
            known,
            notes,
            addresses: Addresses::new(),
            openings: CARRIED_MARKS,
            in_tables: Vec::new(),
            page: Page::new(false),
            outer: Vec::new(),
            written_notes: BTreeMap::new(),
        }
    }

    /// Arranges the nodes from `at` up to `end`.
    fn walk(&mut self, mut at: usize, end: usize) {
        let tree = self.tree;
        let mut open: Vec<(usize, Leave)> = Vec::new();
        loop {
            while open.last().is_some_and(|(end, _)| *end <= at) {
                if let Some((_, leave)) = open.pop() {
                    self.leave(&leave);
                }
            }
            if at >= end {
                return;
            }
            match tree.content(at) {
                Content::Text(text) => {
                    self.text(text);
                    at += 1;
                }
                Content::Element { tag, .. } => {
                    if let Some(leave) = self.enter(at, tag) {
                        open.push((tree.end(at), leave));
                        at += 1;
                    } else {
                        at = tree.end(at);
                    }
                }
            }
        }
    }

    /// The page, or the notes that were written without a reference to them,
    /// or referred to and not written.
    fn finish(mut self) -> Result<Arranged, Vec<usize>> {
        self.flush();
        self.settle_figure();
        self.leave_out_the_title_of_notes();
        let unpaired = self.unpaired_notes();
        if !unpaired.is_empty() {
            return Err(unpaired);
        }
        let mut written = self.page.written;
        for (number, note) in self.written_notes {
            let number = number.to_string();
            let open = ["<", NOTE, " ", NUMBER, "=\"", &number, "\">"];
            written.html.extend(open);
            written.push(note);
            written.html.extend(["</", NOTE, ">"]);
        }
        let mut seen = HashSet::new();
        Ok(Arranged {
            has_content: has_text_or_image(&written),
            html: written.html,
            images: written
                .images
                .into_iter()
                .filter(|image| seen.insert(image.clone()))
                .collect(),
        })
    }

    /// The blocks of the notes of which only one half was written, or whose
    /// text is nothing.
    fn unpaired_notes(&self) -> Vec<usize> {
        let mut referred = BTreeSet::new();
        for written in std::iter::once(&self.page.written).chain(self.written_notes.values()) {
            referred.extend(note_references(&written.html));
        }
        let noted: BTreeSet<usize> = self
            .written_notes
            .iter()
            .filter(|(_, note)| !note.html.is_empty())
            .map(|(&number, _)| number)
            .collect();
        let empty = self
            .written_notes
            .keys()
            .filter(|&number| !noted.contains(number));
        referred
            .symmetric_difference(&noted)
            .chain(empty)
            .filter_map(|&number| self.notes.block(number))
            .collect()
    }

    /// Starts the element at `at`; nothing when it was dealt with whole.
    fn enter(&mut self, at: usize, tag: &str) -> Option<Leave> {
        // A note may well be hidden, until a script shows it.
        if let Some(number) = self.notes.definition(at) {
            self.flush();
            self.settle_figure();
            if let Some(heading) = &mut self.page.last_heading {
                heading.has_notes = true;
            }
            self.interrupt(Page {
                starts_note: true,
                ..Page::new(false)
            });
            return Some(Leave::Note(number));
        }
        if self.tree.is_hidden(at)
            && !self.known.goes_on.contains(&at)
            && !formulas::is_behind_its_image(self.tree, at)
        {
            self.only_the_notes(at);
            return None;
        }
        if self.notes.is_leftover(at)
            || self.known.controls.contains(&at)
            || self.known.copies.contains(&at)
            || self.tree.has_class(at, &[EDIT_LINK])
        {
            return None;
        }
        if let Some(number) = self.notes.reference(at) {
            self.reference(number);
            return None;
        }
        if let Some(mark) = mark(tag) {
            return Some(self.mark(mark));
        }
        match tag {
            "br" => self.line_break(),
            "hr" => self.rule(),
            "img" => self.image(at),
            MATH => self.formula(at),
            "pre" => self.code_block(at),
            "wbr" => self.end_mark(at),
            "a" => return self.link(at),
            "q" => {
                self.text("“");
                return Some(Leave::Quote);
            }
            "rt" if !self.tree.text(at).trim().is_empty() => {
                let before = self.tree.before(at);
                // For browsers that do not know it, the page may write them.
                if before.is_none_or(|before| self.tree.tag(before) != "rp") {
                    self.text("(");
                    return Some(Leave::Reading);
                }
                return Some(Leave::Nothing);
            }
            "audio" | "iframe" | "video" => return self.clip(at),
            "dt" | "summary" => {
                self.end_block(false);
                self.open(Mark::Strong);
                return Some(Leave::MarkedBlock);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => return Some(self.heading(tag)),
            "figure" => return Some(self.figure()),
            "figcaption" => return Some(self.caption()),
            "form" if !self.is_the_page(at) => {
                self.end_block(false);
                self.only_the_notes(at);
            }
            "blockquote" => {
                return Some(self.container(Kind::Quote, "<blockquote>", "</blockquote>"));
            }
            "dir" | "menu" | "ol" | "ul" => return Some(self.list(at, tag)),
            "li" => return Some(self.item()),
            "table" => return Some(self.table(at)),
            "caption" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => {
                return self.table_part(at, tag);
            }
            "p" => {
                self.end_block(true);
                return Some(Leave::Paragraph);
            }
            "button" => {
                // Boxes in a browser, so that words of the text around do not
                // touch the label.
                let before = at.checked_sub(1).map(|before| self.tree.content(before));
                if matches!(before, Some(Content::Text(text)) if text.ends_with(char::is_alphanumeric))
                {
                    self.text(" ");
                }
                return Some(Leave::Button(at));
            }
            "picture" | "rp" | "rt" | "ruby" | "source" | "span" | MATHJAX | MATHJAX_DRAWN
            | MATHJAX_MATH => return Some(Leave::Nothing),
            _ => {
                self.end_block(false);
                return Some(Leave::Block);
            }
        }
        None
    }

    /// Of the element at `at`, which is left out, writes the footnotes.
    fn only_the_notes(&mut self, at: usize) {
        for note in self.notes.inside(self.tree, at) {
            // The text around goes on as if nothing were there.
            let leaf = self.page.leaf.take();
            self.walk(note, self.tree.end(note));
            self.page.leaf = leaf;
        }
    }

    fn leave(&mut self, leave: &Leave) {
        match leave {
            Leave::Nothing => {}
            Leave::Block => self.end_block(false),
            Leave::Paragraph => self.end_block(true),
            Leave::Mark => {
                self.page.marks.pop();
            }
            Leave::MarkedBlock => {
                self.end_block(false);
                self.page.marks.pop();
            }
            Leave::Quote => self.text("”"),
            Leave::Reading => self.text(")"),
            Leave::Button(at) => {
                let next = self.tree.end(*at);
                let first_text = (next..self.tree.len()).take(4).find_map(|node| {
                    match self.tree.content(node) {
                        Content::Text(text) => Some(text),
                        Content::Element { .. } => None,
                    }
                });
                if first_text.is_some_and(|text| text.starts_with(char::is_alphanumeric)) {
                    self.text(" ");
                }
            }
            Leave::Heading => {
                self.flush();
                self.page.heading = None;
            }
            Leave::Figure => {
                self.flush();
                self.settle_figure();
                self.page.figures.pop();
            }
            Leave::Caption => self.end_caption(),
            Leave::Container(depth) => {
                self.flush();
                self.settle_figure();
                self.close_to(*depth);
            }
            Leave::Cell => self.end_cell(),
            Leave::Row => self.end_row(),
            Leave::Gfm => self.end_gfm_table(),
            Leave::Html => self.end_html_table(),
            Leave::Layout => {
                self.end_block(false);
                self.in_tables.pop();
            }
            Leave::Note(number) => {
                let note = self.resume();
                self.written_notes.insert(*number, note);
            }
        }
    }

    // --- Inline content ------------------------------------------------------

    fn text(&mut self, text: &str) {
        let mut text = text;
        if self.page.leaf.is_none() {
            // The way back of a Wikipedia note with many references is a
            // sign, then one link for each.
            if self.page.starts_note {
                text = text.trim_start().trim_start_matches(['^', '↑']);
            }
            if text.trim().is_empty() {
                return;
            }
            self.page.starts_note = false;
        }
        let marks = self.marks(|_| true);
        self.write(&marks, |leaf, marks| leaf.text(text, marks));
    }

    /// Adds to the open leaf, or to a new one, what goes under `marks`.
    fn write(&mut self, marks: &[Mark], add: impl FnOnce(&mut Leaf, &[Mark])) {
        let leaf = self.page.leaf.get_or_insert_with(Leaf::default);
        let left = self.openings.checked_sub(leaf.openings(marks));
        self.openings = left.unwrap_or(0);
        add(leaf, if left.is_some() { marks } else { &[] });
    }

    /// The marks on the text now, outermost first: each once, one link, and
    /// code innermost, since nothing inside code is marked.
    fn marks(&self, wanted: impl Fn(Mark) -> bool) -> Vec<Mark> {
        let all: Vec<Mark> = self.page.marks.iter().copied().flatten().collect();
        let link = all
            .iter()
            .rfind(|mark| matches!(mark, Mark::Link(_)))
            .copied();
        let mut marks = Vec::new();
        if self.page.whole == Some(Whole::Caption) && wanted(Mark::Emphasis) {
            marks.push(Mark::Emphasis);
        }
        for &mark in &all {
            let applies = match mark {
                Mark::Link(_) => Some(mark) == link,
                // A heading is bold already.
                Mark::Strong => self.page.heading.is_none(),
                Mark::Code => false,
                _ => true,
            };
            if applies && wanted(mark) && !marks.contains(&mark) {
                marks.push(mark);
            }
        }
        if all.contains(&Mark::Code) && wanted(Mark::Code) {
            marks.push(Mark::Code);
        }
        marks
    }

    fn mark(&mut self, mark: Mark) -> Leave {
        self.open(mark);
        Leave::Mark
    }

    fn open(&mut self, mark: Mark) {
        self.openings += 1;
        self.page.marks.push(Some(mark));
    }

    /// Ends a mark whose element goes on, because of the blocks in it.
    fn end_mark(&mut self, at: usize) {
        let Some(tag) = self.tree.attribute(at, ENDS) else {
            return;
        };
        let is_it = |open: &&mut Option<Mark>| match open {
            Some(Mark::Link(_)) => tag == "a",
            Some(open) => mark(tag) == Some(*open),
            None => false,
        };
        // The element may be outside of the note or of the table this is in.
        let open = std::iter::once(&mut self.page)
            .chain(self.outer.iter_mut().rev())
            .find_map(|page| page.marks.iter_mut().rfind(is_it));
        if let Some(open) = open {
            *open = None;
        }
    }

    fn link(&mut self, at: usize) -> Option<Leave> {
        let written = self.tree.attribute(at, "href").unwrap_or_default();
        // The sign beside a heading that links to the heading itself.
        if self.page.heading.is_some() && self.links.fragment(written).is_some() {
            let is_sign = !self
                .tree
                .texts(at)
                .flat_map(str::chars)
                .any(char::is_alphanumeric);
            if is_sign {
                return None;
            }
        }
        let Some(url) = self.links.link(written) else {
            return Some(Leave::Nothing);
        };
        Some(match self.addresses.link(url.into()) {
            Some(mark) => self.mark(mark),
            None => Leave::Nothing,
        })
    }

    fn reference(&mut self, number: usize) {
        let marks =
            self.marks(|mark| matches!(mark, Mark::Strong | Mark::Emphasis | Mark::Deleted));
        self.write(&marks, |leaf, marks| leaf.note(number, marks));
    }

    fn line_break(&mut self) {
        let Some(leaf) = &mut self.page.leaf else {
            return;
        };
        if self.page.heading.is_some() {
            leaf.space(" ");
        } else if !leaf.line_break() {
            self.flush();
        }
    }

    fn image(&mut self, at: usize) {
        if let Some(picture) = media::picture(self.tree, at, self.links) {
            self.picture(picture);
        } else if let Some(description) = media::description(self.tree, at) {
            self.text(&description);
        }
    }

    fn picture(&mut self, picture: Picture) {
        if !self.addresses.take(picture.src.len()) {
            self.text(&picture.alt);
            return;
        }
        let marks = self.marks(|mark| matches!(mark, Mark::Link(_)));
        self.write(&marks, |leaf, marks| leaf.picture(picture, marks));
    }

    /// A formula, as TeX when it can be read back from where it is, and as
    /// plain text otherwise.
    fn formula(&mut self, at: usize) {
        let formula = formulas::formula(self.tree, at);
        if formula.is_display {
            self.end_block(false);
        }
        let marks = self.marks(|_| true);
        let is_in_link = marks.iter().any(|mark| matches!(mark, Mark::Link(_)));
        // HTML in Markdown is only HTML, and code is only code.
        let is_source = self.page.is_html || marks.contains(&Mark::Code);
        let is_in_cell = self.page.whole == Some(Whole::Cell);
        let tex = formula.tex.filter(|tex| {
            // A bar ends the cell, and the other may start a definition.
            let ends_it = (is_in_cell && tex.contains('|')) || (is_in_link && tex.contains("]:"));
            !is_source && !ends_it
        });
        match tex {
            Some(tex) => self.write(&marks, |leaf, marks| {
                leaf.formula(&tex, formula.is_display, marks);
            }),
            None => self.text(&formula.plain),
        }
        if formula.is_display {
            self.end_block(false);
        }
    }

    /// A video or an audio: a link to it, on its poster if it has one. In a
    /// figure, the caption goes with it as with an image.
    fn clip(&mut self, at: usize) -> Option<Leave> {
        let Some(clip) = media::clip(self.tree, at, self.links) else {
            // Nothing to link to, but perhaps the page says where to go.
            let has_link = (at..self.tree.end(at)).any(|child| self.tree.tag(child) == "a");
            if has_link {
                self.end_block(false);
                return Some(Leave::Block);
            }
            if let Some(src) = media::poster(self.tree, at, self.links) {
                let alt = String::new();
                self.picture(Picture { src, alt });
            }
            return None;
        };
        self.end_block(false);
        let link = self.addresses.link(clip.src)?;
        self.open(link);
        if let Some(src) = clip.poster {
            let alt = clip.label;
            self.picture(Picture { src, alt });
        } else {
            self.text(&clip.label);
        }
        self.page.marks.pop();
        if self.page.whole.is_some() || self.page.heading.is_some() {
            self.end_block(false);
        } else {
            self.write_leaf(true);
        }
        None
    }

    // --- Blocks --------------------------------------------------------------

    /// The start or the end of a block inside whatever is open.
    fn end_block(&mut self, is_paragraph: bool) {
        if self.page.whole.is_some() {
            if let Some(leaf) = &mut self.page.leaf {
                leaf.line_break();
            }
        } else if self.page.heading.is_some() && !is_paragraph {
            if let Some(leaf) = &mut self.page.leaf {
                leaf.space(" ");
            }
        } else {
            self.flush();
        }
    }

    /// Writes the open leaf, if there is one to write.
    fn flush(&mut self) {
        self.write_leaf(false);
    }

    fn write_leaf(&mut self, is_clip: bool) {
        if self.page.whole.is_some() {
            return;
        }
        let Some(line) = self.page.leaf.take().and_then(Leaf::finish) else {
            return;
        };
        let is_picture = line.holds_only_pictures();
        let heading = self.page.heading.filter(|_| !is_picture);
        let syntax = match heading {
            _ if self.page.is_html => Syntax::Html,
            Some(_) => Syntax::OneLine,
            None => Syntax::Markdown,
        };
        let mut content = Written::default();
        line.write(&mut content.html, syntax, &mut self.addresses);
        content.images = line.images().map(str::to_owned).collect();

        if is_picture || is_clip {
            if let Some(figure) = self.page.figures.last_mut() {
                match &mut figure.picture {
                    Some(picture) => {
                        picture.html.push_str("<br>");
                        picture.push(content);
                    }
                    None => figure.picture = Some(content),
                }
                return;
            }
        }
        if let Some(level) = heading {
            self.page.heading = None;
            if self.page.is_html {
                self.block("<p><strong>", content, "</strong></p>");
                return;
            }
            self.leave_out_the_title_of_notes();
            let length = content.html.len();
            let has_images = !content.images.is_empty();
            let (open, close) = (format!("<h{level}>"), format!("</h{level}>"));
            self.block(&open, content, &close);
            let end = self.page.written.html.len();
            self.page.last_heading = (!has_images).then(|| LastHeading {
                start: end - open.len() - length - close.len(),
                end,
                has_notes: false,
            });
            return;
        }
        self.settle_figure();
        self.open_item();
        // The first text of an item or a cell needs no paragraph around it.
        let is_first = self.page.containers.last().is_some_and(|container| {
            matches!(container.kind, Kind::Cell | Kind::Item | Kind::LooseItem)
                && container.body == self.page.written.html.len()
        });
        if is_first {
            self.page.written.push(content);
        } else {
            self.block("<p>", content, "</p>");
        }
    }

    /// Takes away the heading that footnotes left with nothing under it.
    fn leave_out_the_title_of_notes(&mut self) {
        let end = self.page.written.html.len();
        if let Some(heading) = self.page.last_heading.take() {
            if heading.has_notes && heading.end == end {
                self.page.written.html.truncate(heading.start);
            }
        }
    }

    /// Writes a whole block where the page is now.
    fn block(&mut self, open: &str, content: Written, close: &str) {
        self.settle_figure();
        self.open_item();
        let written = &mut self.page.written;
        written.html.push_str(open);
        written.push(content);
        written.html.push_str(close);
    }

    /// Writes HTML, or Markdown, that goes into the Markdown as it is.
    fn verbatim_block(&mut self, text: &str, images: Vec<String>) {
        let mut html = String::new();
        push_escaped(&mut html, text);
        self.block(
            &format!("<{VERBATIM_BLOCK}>"),
            Written { html, images },
            &format!("</{VERBATIM_BLOCK}>"),
        );
    }

    fn rule(&mut self) {
        self.end_block(true);
        if self.page.whole.is_none() {
            self.block("<hr>", Written::default(), "");
        }
    }

    fn heading(&mut self, tag: &str) -> Leave {
        if self.page.whole.is_some() {
            self.end_block(false);
            return Leave::Block;
        }
        self.flush();
        self.page.heading = tag.strip_prefix('h').and_then(|level| level.parse().ok());
        Leave::Heading
    }

    fn code_block(&mut self, at: usize) {
        self.end_block(false);
        let code = self.code(at);
        let code = code.trim_end();
        let is_blank = |line: &str| line.trim().is_empty();
        let mut rest = code;
        while let Some((line, after)) = rest.split_once('\n') {
            if !is_blank(line) {
                break;
            }
            rest = after;
        }
        if is_blank(rest) {
            return;
        }
        self.end_block(true);
        if self.page.whole.is_some() {
            self.open(Mark::Code);
            self.text(rest);
            self.page.marks.pop();
            self.end_block(true);
            return;
        }
        let mut html = String::new();
        push_escaped(&mut html, rest);
        let open = match self.language(at) {
            Some(language) if !self.page.is_html => {
                format!("<pre><code class=\"language-{language}\">")
            }
            _ => "<pre><code>".to_owned(),
        };
        if self.page.is_html {
            // A blank line would end the HTML in the Markdown.
            html = html.replace('\n', "&#10;");
        }
        let code = Written {
            html,
            images: Vec::new(),
        };
        self.block(&open, code, "</code></pre>");
    }

    /// The text of a code block, with a line for each element that is one and
    /// without what a page puts over the code: the numbers of its lines, and
    /// the button that copies it.
    fn code(&self, at: usize) -> String {
        let mut code = String::new();
        let mut lines: Vec<usize> = Vec::new();
        let mut child = at;
        while child < self.tree.end(at) {
            while lines.last().is_some_and(|end| *end <= child) {
                lines.pop();
                if !code.ends_with('\n') {
                    code.push('\n');
                }
            }
            match self.tree.content(child) {
                Content::Text(text) => code.push_str(text),
                Content::Element { tag, .. } => match *tag {
                    "br" => code.push('\n'),
                    MATH => {
                        code.push_str(&formulas::formula(self.tree, child).plain);
                        child = self.tree.end(child);
                        continue;
                    }
                    _ if *tag == "button"
                        || self.tree.is_hidden(child)
                        || self.is_line_number(child, at) =>
                    {
                        child = self.tree.end(child);
                        continue;
                    }
                    "div" | "li" | "p" | "tr" => {
                        if !code.is_empty() && !code.ends_with('\n') {
                            code.push('\n');
                        }
                        lines.push(self.tree.end(child));
                    }
                    _ => {}
                },
            }
            child += 1;
        }
        code.replace("\r\n", "\n").replace('\r', "\n")
    }

    /// The language the page names for a code block, on it, on the `<code>`
    /// inside or on the elements right around.
    fn language(&self, at: usize) -> Option<String> {
        let inside = self
            .tree
            .children(at)
            .find(|&child| self.tree.tag(child) == "code");
        inside
            .into_iter()
            .chain([at])
            .chain(self.tree.ancestors(at).take(3))
            .find_map(|element| {
                let named = ["data-lang", "data-language"]
                    .iter()
                    .find_map(|name| self.tree.attribute(element, name));
                // Further out, `lang-` is more likely the page's own language.
                let prefixes: &[&str] = if element < at {
                    &["language-", "highlight-source-"]
                } else {
                    &["language-", "highlight-source-", "lang-"]
                };
                let classes = self.tree.attribute(element, "class").unwrap_or_default();
                let mut classes = classes.split_ascii_whitespace().filter_map(|class| {
                    prefixes
                        .iter()
                        .find_map(|prefix| class.strip_prefix(prefix))
                });
                named.or_else(|| classes.next())
            })
            .map(str::to_ascii_lowercase)
            .filter(|language| {
                (1..=32).contains(&language.len())
                    && language
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"#+-._".contains(&byte))
            })
    }

    /// Whether a form is the frame some systems put around the whole page,
    /// and not a form to fill in: more than half of the text is in it.
    fn is_the_page(&self, form: usize) -> bool {
        let before = &self.known.text_before;
        let length = |at| before[self.tree.end(at)] - before[at];
        length(form) * 2 > length(0)
    }

    // --- Figures -------------------------------------------------------------

    fn figure(&mut self) -> Leave {
        if self.page.whole.is_some() {
            self.end_block(false);
            return Leave::Block;
        }
        self.flush();
        self.settle_figure();
        self.page.figures.push(Figure::default());
        Leave::Figure
    }

    fn caption(&mut self) -> Leave {
        if self.page.whole.is_some() {
            self.end_block(false);
            return Leave::Block;
        }
        self.flush();
        self.page.leaf = Some(Leaf::default());
        self.page.whole = Some(Whole::Caption);
        Leave::Caption
    }

    fn end_caption(&mut self) {
        let line = self.page.leaf.take().and_then(Leaf::finish);
        self.page.whole = None;
        let Some(line) = line else {
            return;
        };
        let syntax = if self.page.is_html {
            Syntax::Html
        } else {
            Syntax::Markdown
        };
        let mut caption = Written::default();
        line.write(&mut caption.html, syntax, &mut self.addresses);
        caption.images = line.images().map(str::to_owned).collect();
        match self.page.figures.last_mut() {
            Some(figure) if figure.caption.is_none() => figure.caption = Some(caption),
            // The caption of a GFM table, which is still being written: it
            // goes before it, in the page around.
            _ if self.in_tables.last() == Some(&Table::Gfm) => {
                if let Some(mut table) = self.outer.pop() {
                    std::mem::swap(&mut self.page, &mut table);
                    self.block("<p>", caption, "</p>");
                    std::mem::swap(&mut self.page, &mut table);
                    self.outer.push(table);
                }
            }
            _ => self.block("<p>", caption, "</p>"),
        }
    }

    /// Writes the image and the caption waiting for each other, together.
    fn settle_figure(&mut self) {
        let Some(figure) = self.page.figures.last_mut() else {
            return;
        };
        let figure = std::mem::take(figure);
        let content = match (figure.picture, figure.caption) {
            (None, None) => return,
            (Some(mut picture), Some(caption)) => {
                picture.html.push_str("<br>");
                picture.push(caption);
                picture
            }
            (Some(only), None) | (None, Some(only)) => only,
        };
        self.block("<p>", content, "</p>");
    }

    // --- Containers ----------------------------------------------------------

    fn container(&mut self, kind: Kind, open: &str, close: &'static str) -> Leave {
        if self.page.whole.is_some() || self.page.containers.len() >= MAX_NESTING {
            self.end_block(true);
            return Leave::Paragraph;
        }
        self.flush();
        self.settle_figure();
        if kind != Kind::Item {
            self.open_item();
        }
        let depth = self.page.containers.len();
        self.push_container(kind, open, close);
        Leave::Container(depth)
    }

    fn push_container(&mut self, kind: Kind, open: &str, close: &'static str) {
        let html = &mut self.page.written.html;
        let start = html.len();
        html.push_str(open);
        self.page.containers.push(Container {
            kind,
            close,
            start,
            body: self.page.written.html.len(),
            is_kept: false,
        });
    }

    /// Closes the innermost containers until `depth` are left. One that got
    /// nothing is as if it had never been.
    fn close_to(&mut self, depth: usize) {
        while self.page.containers.len() > depth {
            let Some(container) = self.page.containers.pop() else {
                return;
            };
            let html = &mut self.page.written.html;
            if html.len() == container.body && !container.is_kept {
                html.truncate(container.start);
            } else {
                html.push_str(container.close);
            }
        }
    }

    fn list(&mut self, at: usize, tag: &str) -> Leave {
        if tag != "ol" {
            return self.container(Kind::List, "<ul>", "</ul>");
        }
        // The number of the first item, as the page gives it: its own, or the
        // list's. Markdown cannot number the others apart.
        let number = |at, name| {
            let text = self.tree.attribute(at, name)?;
            text.trim().parse::<u32>().ok()
        };
        // Only the first child is the first item: after some text, the text is.
        // Blank text, between the tags of a page written over lines, is not.
        // Of the elements that are left, only an item has a `value`.
        let first = (self
            .tree
            .children(at)
            .find(|&child| !self.tree.is_blank(child)))
        .and_then(|item| number(item, "value"));
        let start = first
            .or_else(|| number(at, "start"))
            // Markdown's numbers have nine digits at most.
            .filter(|&start| start != 1 && start < 1_000_000);
        let open = start.map_or("<ol>".to_owned(), |start| format!("<ol start=\"{start}\">"));
        self.flush();
        self.settle_figure();
        // In HTML, and in one line of text, lists need nothing between them.
        if !self.page.is_html && self.page.whole.is_none() {
            if self.page.written.html.ends_with("</ol>") {
                // Without something between them, Markdown reads two lists as
                // one, and numbers the second after the first.
                self.verbatim_block("<!-- -->", Vec::new());
            } else if start.is_some() && self.in_started_item() {
                // A list that does not start at 1 needs a blank line before
                // it, which items do not put between their text and a list.
                self.verbatim_block("", Vec::new());
            }
        }
        self.container(Kind::List, &open, "</ol>")
    }

    fn item(&mut self) -> Leave {
        self.end_block(true);
        self.settle_figure();
        if let Some(Kind::LooseItem) = self.page.containers.last().map(|last| last.kind) {
            self.close_to(self.page.containers.len() - 1);
        }
        match self.page.containers.last() {
            Some(last) if last.kind == Kind::List && self.page.whole.is_none() => {
                let depth = self.page.containers.len();
                self.push_container(Kind::Item, "<li>", "</li>");
                Leave::Container(depth)
            }
            _ => Leave::Paragraph,
        }
    }

    /// Whether the innermost container is an item with something in it.
    fn in_started_item(&self) -> bool {
        self.page.containers.last().is_some_and(|last| {
            matches!(last.kind, Kind::Item | Kind::LooseItem)
                && last.body != self.page.written.html.len()
        })
    }

    /// Inside a list but outside its items, goes back into the last item, or
    /// into a new one.
    fn open_item(&mut self) {
        let Some(last) = self.page.containers.last() else {
            return;
        };
        if last.kind != Kind::List {
            return;
        }
        let html = &mut self.page.written.html;
        if html.ends_with("</li>") {
            html.truncate(html.len() - "</li>".len());
            let start = html.len();
            self.page.containers.push(Container {
                kind: Kind::LooseItem,
                close: "</li>",
                start,
                // Not where its content starts: the item has some already.
                body: usize::MAX,
                is_kept: true,
            });
        } else {
            self.push_container(Kind::LooseItem, "<li>", "</li>");
        }
    }

    // --- Tables --------------------------------------------------------------

    fn table(&mut self, at: usize) -> Leave {
        let table = match self.known.tables.get(&at) {
            _ if self.page.whole.is_some() || self.page.containers.len() >= MAX_NESTING => {
                Table::Layout
            }
            // A table inside an HTML one is HTML too.
            Some(Table::Gfm) if self.page.is_html => Table::Html,
            Some(&table) => table,
            None => Table::Layout,
        };
        self.in_tables.push(table);
        match table {
            Table::Layout => {
                self.end_block(false);
                Leave::Layout
            }
            Table::Gfm => {
                self.interrupt(Page::new(false));
                Leave::Gfm
            }
            Table::Html => {
                self.interrupt(Page::new(true));
                self.push_container(Kind::TablePart, "<table>", "</table>");
                Leave::Html
            }
        }
    }

    fn table_part(&mut self, at: usize, tag: &str) -> Option<Leave> {
        match (self.in_tables.last(), tag) {
            (Some(Table::Gfm), "caption") => Some(self.caption()),
            (Some(Table::Gfm), "tr") => {
                // Not one without cells, which would be the header.
                self.tree
                    .children(at)
                    .find(|&cell| matches!(self.tree.tag(cell), "td" | "th"))?;
                let open = match self.page.rows {
                    0 => "<table><thead><tr>",
                    1 => "<tbody><tr>",
                    _ => "<tr>",
                };
                self.page.written.html.push_str(open);
                Some(Leave::Row)
            }
            (Some(Table::Gfm), "td" | "th") => {
                self.page.leaf = Some(Leaf::default());
                self.page.whole = Some(Whole::Cell);
                // Only the first row of a GFM table is bold by itself.
                if tag == "th" && self.page.rows > 0 {
                    self.open(Mark::Strong);
                }
                Some(Leave::Cell)
            }
            (Some(Table::Html), "caption") => {
                Some(self.html_part(Kind::Cell, "<caption>", "</caption>"))
            }
            (Some(Table::Html), "thead") => {
                Some(self.html_part(Kind::TablePart, "<thead>", "</thead>"))
            }
            (Some(Table::Html), "tbody") => {
                Some(self.html_part(Kind::TablePart, "<tbody>", "</tbody>"))
            }
            (Some(Table::Html), "tfoot") => {
                Some(self.html_part(Kind::TablePart, "<tfoot>", "</tfoot>"))
            }
            (Some(Table::Html), "tr") => Some(self.html_part(Kind::TablePart, "\n<tr>", "</tr>")),
            (Some(Table::Html), "td" | "th") => {
                let mut open = format!("<{tag}");
                for name in ["colspan", "rowspan"] {
                    let span = span(self.tree, at, name);
                    if span != 1 {
                        open.extend([" ", name, "=\"", &span.to_string(), "\""]);
                    }
                }
                open.push('>');
                let close = if tag == "th" { "</th>" } else { "</td>" };
                let leave = self.html_part(Kind::Cell, &open, close);
                // An empty cell still takes its place.
                if let Some(cell) = self.page.containers.last_mut() {
                    cell.is_kept = true;
                }
                Some(leave)
            }
            (Some(Table::Gfm | Table::Html), _) => Some(Leave::Nothing),
            (Some(Table::Layout) | None, _) => {
                if tag == "td" && self.is_gutter(at) {
                    return None;
                }
                self.end_block(false);
                Some(Leave::Block)
            }
        }
    }

    fn html_part(&mut self, kind: Kind, open: &str, close: &'static str) -> Leave {
        self.flush();
        self.settle_figure();
        let depth = self.page.containers.len();
        self.push_container(kind, open, close);
        Leave::Container(depth)
    }

    fn end_cell(&mut self) {
        let mut cell = Written::default();
        if let Some(line) = self.page.leaf.take().and_then(Leaf::finish) {
            line.write(&mut cell.html, Syntax::OneLine, &mut self.addresses);
            cell.images = line.images().map(str::to_owned).collect();
        }
        self.page.whole = None;
        self.page.marks.clear();
        let (open, close) = if self.page.rows == 0 {
            ("<th>", "</th>")
        } else {
            ("<td>", "</td>")
        };
        self.page.written.html.push_str(open);
        self.page.written.push(cell);
        self.page.written.html.push_str(close);
    }

    fn end_row(&mut self) {
        self.page.rows += 1;
        let close = if self.page.rows == 1 {
            "</tr></thead>"
        } else {
            "</tr>"
        };
        self.page.written.html.push_str(close);
    }

    fn end_gfm_table(&mut self) {
        self.in_tables.pop();
        if self.page.rows > 1 {
            self.page.written.html.push_str("</tbody>");
        }
        let table = self.resume();
        if has_text_or_image(&table) {
            self.block("", table, "</table>");
        }
    }

    fn end_html_table(&mut self) {
        self.in_tables.pop();
        self.flush();
        self.settle_figure();
        self.close_to(0);
        let table = self.resume();
        if !has_text_or_image(&table) {
            return;
        }
        if self.page.is_html {
            self.block("", table, "");
        } else {
            self.verbatim_block(&table.html, table.images);
        }
    }

    /// Whether a cell holds only the numbers of the lines of the code beside
    /// it: one for each, or one alone that goes on from the row above or to
    /// the row below. Any other number beside code says something.
    fn is_gutter(&self, at: usize) -> bool {
        let code = self.tree.after(at).and_then(|next| {
            (next..self.tree.end(next)).find(|&child| self.tree.tag(child) == "pre")
        });
        let (Some(code), Some(numbers)) = (code, self.line_numbers(at)) else {
            return false;
        };
        if numbers.is_empty() {
            return true;
        }
        let code = self.code(code);
        let is_each_line = [code.as_str(), code.trim_end()]
            .iter()
            .any(|code| code.lines().count() == numbers.len());
        is_each_line
            && match numbers.as_slice() {
                &[number] => {
                    let is_in = |row: Option<usize>, expected: Option<u32>| {
                        let cell = row.and_then(|row| {
                            let mut cells = self.tree.children(row);
                            cells.find(|&cell| self.tree.tag(cell) == "td")
                        });
                        expected.is_some()
                            && cell.and_then(|cell| self.line_numbers(cell))
                                == expected.map(|number| vec![number])
                    };
                    self.tree.parent(at).is_some_and(|row| {
                        is_in(self.tree.before(row), number.checked_sub(1))
                            || is_in(self.tree.after(row), number.checked_add(1))
                    })
                }
                _ => true,
            }
    }

    /// The numbers in the element at `at`, when it holds nothing else and
    /// each is the one after the last.
    fn line_numbers(&self, at: usize) -> Option<Vec<u32>> {
        let mut numbers: Vec<u32> = Vec::new();
        for number in self.code(at).split_whitespace() {
            let number = number.parse().ok()?;
            if numbers
                .last()
                .is_some_and(|last| last.checked_add(1) != Some(number))
            {
                return None;
            }
            numbers.push(number);
        }
        Some(numbers)
    }

    /// Whether the element at `at`, in the code that starts at `block`, is
    /// the number of a line. A `<code>` never is, and a `<pre>` only is the
    /// column of a table's cell that numbers the lines beside (Rouge's):
    /// anywhere else it is the listing, and a listing of only numbers is code.
    fn is_line_number(&self, at: usize, block: usize) -> bool {
        let tag = self.tree.tag(at);
        let is_marked = match tag {
            "code" => false,
            "pre" => self.tree.has_class(at, LINE_NUMBER),
            _ => self.tree.has_class(at, LINE_NUMBER) || self.tree.has_class(at, NUMBERED_LISTING),
        };
        is_marked
            && self
                .tree
                .texts(at)
                .flat_map(str::chars)
                .all(|char| char.is_ascii_digit() || char.is_whitespace())
            && (tag != "pre"
                || self
                    .tree
                    .ancestors(at)
                    .take_while(|&around| around >= block)
                    .any(|around| self.tree.tag(around) == "td"))
    }

    // --- Pages ---------------------------------------------------------------

    /// Starts a flow of its own, inside the one that is open.
    fn interrupt(&mut self, page: Page) {
        self.flush();
        self.outer.push(std::mem::replace(&mut self.page, page));
    }

    /// Ends it, and goes back to the one around.
    fn resume(&mut self) -> Written {
        self.flush();
        self.settle_figure();
        self.close_to(0);
        let outer = self.outer.pop().unwrap_or_default();
        std::mem::replace(&mut self.page, outer).written
    }
}

/// The mark that an inline element is.
fn mark(tag: &str) -> Option<Mark> {
    Some(match tag {
        "b" | "strong" => Mark::Strong,
        "dfn" | "em" | "i" | "var" => Mark::Emphasis,
        "del" | "s" | "strike" => Mark::Deleted,
        "code" | "kbd" | "samp" | "tt" => Mark::Code,
        "sub" => Mark::Subscript,
        "sup" => Mark::Superscript,
        _ => return None,
    })
}

/// The elements that go on past their end tag, because of a block in them,
/// `<a hidden>menu<div>x</a>text</div>`: the page shows the text after the
/// end tag, so what hides the element must not hide it. A little too much may
/// show, and not a page that is lost.
fn goes_on(tree: &Tree) -> HashSet<usize> {
    (0..tree.len())
        .filter_map(|at| {
            let ended = tree.attribute(at, ENDS)?;
            tree.ancestors(at).find(|&around| tree.tag(around) == ended)
        })
        .collect()
}

/// How much text comes before each node of the tree, and before its end.
fn text_before(tree: &Tree) -> Vec<usize> {
    let mut length = 0;
    let mut before = vec![length];
    for at in 0..tree.len() {
        if let Content::Text(text) = tree.content(at) {
            length += text.trim().len();
        }
        before.push(length);
    }
    before
}

/// Whether there is anything between the tags of `written`.
fn has_text_or_image(written: &Written) -> bool {
    let mut in_tag = false;
    !written.images.is_empty()
        || written.html.chars().any(|char| {
            in_tag = match char {
                '<' => true,
                '>' => {
                    in_tag = false;
                    return false;
                }
                _ => in_tag,
            };
            !in_tag && !char.is_whitespace()
        })
}
