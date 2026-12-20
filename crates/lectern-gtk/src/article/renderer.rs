// SPDX-FileCopyrightText: 2025-2026 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: Apache-2.0 AND GPL-3.0-or-later

//! The blocks of an article as GTK widgets, for the provisional reader
//! (TAR-075). It is what Cauldron's renderer was, fed with Markdown instead of
//! HTML and made safe for text that comes from any site.
//!
//! The [`Builder`] makes one widget at a time (`step`), so that the bridge can
//! build a long article a few widgets between frames and the window never
//! waits for it. Nothing here touches the network: an image is a place with
//! its alt text, until the bridge hands it a texture.
//!
//! What a label is told is Pango markup written here from escaped text, and
//! checked before it is used; if it ever did not parse, the label shows the
//! plain text instead of nothing. A link is a link only if the text says an
//! `http` or `https` address, and GTK is never left to open it: the label's
//! `activate-link` always stops, and says the address to the bridge.

use std::fmt::Write;
use std::rc::Rc;
use std::sync::Arc;

use gettextrs::gettext;
use gtk::prelude::*;
use html_escape::{encode_double_quoted_attribute, encode_text};
use lectern_core::library::types::TextDirection;
use relm4::gtk;

use super::blocks::{plain_address, web_address, Align, Block, Cell, Run, Style, Table};

/// About the most characters that one label holds (a space at the cut goes
/// with the label before, so it may be one more). Pango lays a label out whole, so a
/// paragraph of a million words is cut into labels that are laid out one by
/// one. The cut is at a space, so that no word is broken; the line that ends at
/// the seam is a short one, and it can be seen.
pub const MAX_LABEL: usize = 4_000;

/// What the builder tells when a link is pressed: its web address.
pub type OnLink = Rc<dyn Fn(&str)>;

// --- Text ---------------------------------------------------------------------

/// A piece of a paragraph that goes in one label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub markup: String,
    /// The same, with no style: what shows if the markup does not parse.
    pub plain: String,
    pub has_link: bool,
}

/// The Pango markup of one run.
fn run_markup(text: &str, style: &Style) -> String {
    let mut open = String::new();
    let mut close = String::new();
    if let Some(link) = &style.link {
        // The tooltip is the address as it is, with no mark of direction: U+202E
        // would turn round what it seems to say.
        let _ = write!(
            open,
            "<a href=\"{}\" title=\"{}\">",
            encode_double_quoted_attribute(link),
            encode_double_quoted_attribute(&encode_text(&plain_address(link)))
        );
        close.insert_str(0, "</a>");
    }
    for (on, tag) in [
        (style.bold, "b"),
        (style.italic, "i"),
        (style.strike, "s"),
        (style.code, "tt"),
        (style.sup, "sup"),
        (style.sub, "sub"),
    ] {
        if on {
            let _ = write!(open, "<{tag}>");
            close.insert_str(0, &format!("</{tag}>"));
        }
    }
    format!("{open}{}{close}", encode_text(text))
}

/// Where to cut `text` so that at most `room` characters stay before the cut:
/// after the last space of that stretch, so that no word is broken, or just
/// before a space that comes right after it. With no space at all in it the cut
/// is at 0 if something is already in the label (the label ends, and the text
/// goes whole to the next one) and at the character if the label is empty. An
/// empty label whose only spaces are in its first half is text that does not
/// divide its words by spaces (Chinese, Japanese), and is filled too.
fn cut(text: &str, room: usize, empty: bool) -> usize {
    let Some((end, next)) = text.char_indices().nth(room) else {
        return text.len();
    };
    if next.is_whitespace() {
        return end + next.len_utf8();
    }
    match text[..end].rfind(char::is_whitespace) {
        Some(space) if !empty || space * 2 >= end => {
            space + text[space..].chars().next().map_or(1, char::len_utf8)
        }
        _ if empty => end,
        _ => 0,
    }
}

/// The runs of a paragraph as labels' worth of markup.
pub fn segments(runs: &[Run]) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut current = Segment {
        markup: String::new(),
        plain: String::new(),
        has_link: false,
    };
    let mut chars = 0_usize;
    let flush = |current: &mut Segment, chars: &mut usize, out: &mut Vec<Segment>| {
        if !current.plain.is_empty() {
            out.push(std::mem::replace(
                current,
                Segment {
                    markup: String::new(),
                    plain: String::new(),
                    has_link: false,
                },
            ));
        }
        *chars = 0;
    };
    for run in runs {
        match run {
            Run::Break => {
                current.markup.push('\n');
                current.plain.push('\n');
                chars += 1;
            }
            Run::Text { text, style } => {
                let mut rest = text.as_str();
                while !rest.is_empty() {
                    let at = cut(rest, MAX_LABEL.saturating_sub(chars).max(1), chars == 0);
                    if at == 0 {
                        flush(&mut current, &mut chars, &mut out);
                        continue;
                    }
                    let (part, after) = rest.split_at(at);
                    current.markup.push_str(&run_markup(part, style));
                    current.plain.push_str(part);
                    current.has_link |= style.link.is_some();
                    chars += part.chars().count();
                    rest = after;
                    if chars >= MAX_LABEL {
                        flush(&mut current, &mut chars, &mut out);
                    }
                }
            }
        }
    }
    flush(&mut current, &mut chars, &mut out);
    out
}

/// The text of a code block cut into labels' worth, at the end of a line where
/// it can be and in the middle of one where it cannot.
pub fn code_parts(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut chars = 0_usize;
    for line in text.split('\n') {
        let mut rest = line;
        loop {
            let length = rest.chars().count();
            if chars > 0 && chars + length + 1 > MAX_LABEL {
                parts.push(std::mem::take(&mut current));
                chars = 0;
            }
            if length + 1 > MAX_LABEL {
                let at = rest
                    .char_indices()
                    .nth(MAX_LABEL)
                    .map_or(rest.len(), |(at, _)| at);
                let (head, tail) = rest.split_at(at);
                if !current.is_empty() {
                    current.push('\n');
                }
                current.push_str(head);
                parts.push(std::mem::take(&mut current));
                chars = 0;
                rest = tail;
                continue;
            }
            if chars > 0 {
                current.push('\n');
                chars += 1;
            }
            current.push_str(rest);
            chars += length;
            break;
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// What Pango makes of `markup`: its text, or `None` if it does not parse.
/// Pango does not know the `<a>` that a label reads for itself, so the
/// anchors are taken out first.
pub fn markup_text(markup: &str) -> Option<String> {
    let mut plain = String::with_capacity(markup.len());
    let mut rest = markup;
    while let Some(at) = rest.find("<a ") {
        plain.push_str(&rest[..at]);
        let tail = &rest[at..];
        let end = tail.find('>')?;
        rest = &tail[end + 1..];
    }
    plain.push_str(rest);
    let plain = plain.replace("</a>", "");
    gtk::pango::parse_markup(&plain, '\0')
        .ok()
        .map(|(_, text, _)| text.to_string())
}

// --- Widgets ------------------------------------------------------------------

/// What became of an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// Not asked of the core yet.
    Waiting,
    /// Asked of the core, or being decoded.
    Asked,
    Shown,
    /// The cache does not have it (yet): the alt text stays.
    Missing,
    /// It cannot be shown (too large, a drawing, not an image): the alt text
    /// stays for good.
    Broken,
}

/// The place of an image in the text.
#[derive(Debug)]
pub struct ImageSlot {
    pub address: String,
    pub alt: String,
    pub holder: gtk::Box,
    pub fate: Fate,
    direction: Option<gtk::TextDirection>,
}

impl ImageSlot {
    /// Puts the picture where the alt text was.
    pub fn show(&mut self, texture: &gtk::gdk::Texture) {
        while let Some(child) = self.holder.first_child() {
            self.holder.remove(&child);
        }
        let picture = gtk::Picture::for_paintable(texture);
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::ScaleDown);
        picture.set_halign(gtk::Align::Center);
        picture.set_alternative_text(Some(&self.alt));
        picture.add_css_class("bridge-picture");
        if let Some(direction) = self.direction {
            picture.set_direction(direction);
        }
        self.holder.append(&picture);
        self.fate = Fate::Shown;
    }
}

/// What a frame has left to build.
enum Work {
    Blocks(std::vec::IntoIter<Block>),
    /// The labels of one very long paragraph, which are built one by one: Pango
    /// lays a label out whole, and a frame must not wait for the others.
    Parts(std::vec::IntoIter<Segment>, Align),
    /// The same, for the lines of a code block.
    Lines(std::vec::IntoIter<String>),
}

struct Frame {
    target: gtk::Box,
    work: Work,
}

/// Builds the widgets of some blocks, one at a time, into a box.
pub struct Builder {
    stack: Vec<Frame>,
    pub images: Vec<ImageSlot>,
    on_link: OnLink,
    /// The direction of the text of the article: GTK does not hand it down,
    /// so every widget is told.
    direction: Option<gtk::TextDirection>,
}

impl Builder {
    pub fn new(into: &gtk::Box, blocks: Vec<Block>, on_link: OnLink) -> Self {
        Self {
            stack: vec![Frame {
                target: into.clone(),
                work: Work::Blocks(blocks.into_iter()),
            }],
            images: Vec::new(),
            on_link,
            direction: None,
        }
    }

    /// The article is written from right to left (or from left to right): its
    /// widgets, the bar of a quote and the order of the columns of a table
    /// follow.
    pub fn with_direction(mut self, direction: Option<TextDirection>) -> Self {
        self.direction = direction.map(|direction| match direction {
            TextDirection::LeftToRight => gtk::TextDirection::Ltr,
            TextDirection::RightToLeft => gtk::TextDirection::Rtl,
        });
        self
    }

    /// Builds the next widget, and says how much work it was: the characters
    /// that Pango will have to lay out, which is what a frame pays for, and
    /// at least 1. `None` when there was nothing left to build.
    pub fn step(&mut self) -> Option<usize> {
        while let Some(frame) = self.stack.last_mut() {
            let target = frame.target.clone();
            match &mut frame.work {
                Work::Blocks(blocks) => {
                    let Some(block) = blocks.next() else {
                        self.stack.pop();
                        continue;
                    };
                    let weight = weight(&block);
                    self.build(&target, block);
                    self.face(&target);
                    return Some(weight);
                }
                Work::Parts(parts, align) => {
                    let align = *align;
                    let Some(part) = parts.next() else {
                        self.stack.pop();
                        continue;
                    };
                    let weight = part.plain.chars().count().max(1);
                    target.append(&self.label(&part, align));
                    self.face(&target);
                    return Some(weight);
                }
                Work::Lines(lines) => {
                    let Some(part) = lines.next() else {
                        self.stack.pop();
                        continue;
                    };
                    let weight = part.chars().count().max(1);
                    target.append(&code_label(&part));
                    return Some(weight);
                }
            }
        }
        None
    }

    /// Tells the widget that `target` just got its direction.
    fn face(&self, target: &gtk::Box) {
        if let (Some(direction), Some(widget)) = (self.direction, target.last_child()) {
            face_deep(&widget, direction);
        }
    }

    fn build(&mut self, target: &gtk::Box, block: Block) {
        match block {
            Block::Paragraph(runs) => self.text(target, &runs, "bridge-text", Align::Start),
            Block::Heading { level, runs } => {
                let class = format!("bridge-h{}", level.clamp(1, 6));
                self.text(target, &runs, &class, Align::Start);
            }
            Block::Code(text) => {
                let block = vertical(0);
                block.add_css_class("bridge-code");
                target.append(&block);
                self.stack.push(Frame {
                    target: block,
                    work: Work::Lines(code_parts(&text).into_iter()),
                });
            }
            Block::Quote(blocks) => {
                let inner = vertical(8);
                inner.add_css_class("bridge-quote");
                target.append(&inner);
                self.enter(&inner, blocks);
            }
            Block::List(items) => {
                let inner = vertical(4);
                inner.add_css_class("bridge-list");
                target.append(&inner);
                self.enter(&inner, items);
            }
            Block::Item { marker, blocks } => self.row(target, &marker, blocks, "bridge-item"),
            Block::Footnote { label, blocks } => {
                self.row(target, &format!("{label}."), blocks, "bridge-footnote");
            }
            Block::Table(table) => self.table(target, table),
            Block::Image { address, alt, link } => self.image(target, address, alt, link),
            Block::Rule => {
                let rule = gtk::Separator::new(gtk::Orientation::Horizontal);
                rule.add_css_class("bridge-rule");
                target.append(&rule);
            }
        }
    }

    fn enter(&mut self, target: &gtk::Box, blocks: Vec<Block>) {
        self.stack.push(Frame {
            target: target.clone(),
            work: Work::Blocks(blocks.into_iter()),
        });
    }

    /// A marker beside blocks: a list item, a footnote.
    fn row(&mut self, target: &gtk::Box, marker: &str, blocks: Vec<Block>, class: &str) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.add_css_class(class);
        let marker = gtk::Label::new(Some(marker));
        marker.set_xalign(0.0);
        marker.set_valign(gtk::Align::Start);
        marker.add_css_class("bridge-marker");
        row.append(&marker);
        let content = vertical(0);
        content.set_hexpand(true);
        row.append(&content);
        target.append(&row);
        self.enter(&content, blocks);
    }

    /// A paragraph or a heading: one label, or a few when it is very long.
    fn text(&mut self, target: &gtk::Box, runs: &[Run], class: &str, align: Align) {
        let parts = segments(runs);
        match parts.as_slice() {
            [] => {}
            [one] => {
                let label = self.label(one, align);
                label.add_css_class(class);
                target.append(&label);
            }
            _ => {
                let group = vertical(0);
                group.add_css_class(class);
                target.append(&group);
                self.stack.push(Frame {
                    target: group,
                    work: Work::Parts(parts.into_iter(), align),
                });
            }
        }
    }

    fn label(&self, part: &Segment, align: Align) -> gtk::Label {
        let label = gtk::Label::builder()
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(match align {
                Align::Start => 0.0,
                Align::Center => 0.5,
                Align::End => 1.0,
            })
            .selectable(true)
            .build();
        if markup_text(&part.markup).is_some() {
            label.set_markup(&part.markup);
        } else {
            label.set_text(&part.plain);
        }
        if part.has_link {
            let on_link = Rc::clone(&self.on_link);
            label.connect_activate_link(move |_, address| {
                if let Some(address) = web_address(address) {
                    on_link(&address);
                }
                // Never GTK's own: it would open any address at all.
                gtk::glib::Propagation::Stop
            });
        }
        label
    }

    fn image(&mut self, target: &gtk::Box, address: String, alt: String, link: Option<Arc<str>>) {
        let name = if alt.is_empty() {
            gettext("Image")
        } else {
            alt.clone()
        };
        let holder = if link.is_some() {
            // A control: it takes the focus, and says that it is a link.
            gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .accessible_role(gtk::AccessibleRole::Link)
                .focusable(true)
                .build()
        } else {
            vertical(0)
        };
        holder.add_css_class("bridge-image");
        let note = gtk::Label::new(Some(&name));
        note.set_wrap(true);
        note.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        note.set_xalign(0.0);
        note.add_css_class("dimmed");
        holder.append(&note);
        if let Some(link) = link {
            self.link_control(&holder, &name, &link);
        }
        target.append(&holder);
        let fate = if web_address(&address).is_some() {
            Fate::Waiting
        } else {
            Fate::Broken
        };
        self.images.push(ImageSlot {
            address,
            alt,
            holder,
            fate,
            direction: self.direction,
        });
    }

    /// The picture is the link: a click or Enter says its address, the pointer
    /// shows it, the focus ring shows where it is, and the name says what it is.
    fn link_control(&self, holder: &gtk::Box, name: &str, link: &str) {
        holder.add_css_class("bridge-image-link");
        holder.set_cursor_from_name(Some("pointer"));
        holder.set_tooltip_text(Some(&plain_address(link)));
        holder.update_property(&[gtk::accessible::Property::Label(&link_name(name))]);
        let click = gtk::GestureClick::new();
        click.set_button(gtk::gdk::BUTTON_PRIMARY);
        // A click that drifts away from the picture is cancelled by GTK itself.
        click.connect_released({
            let (on_link, link) = (Rc::clone(&self.on_link), link.to_owned());
            move |gesture, _, _, _| {
                on_link(&link);
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        holder.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed({
            let (on_link, link) = (Rc::clone(&self.on_link), link.to_owned());
            move |_, key, _, _| match key {
                gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter | gtk::gdk::Key::ISO_Enter => {
                    on_link(&link);
                    gtk::glib::Propagation::Stop
                }
                _ => gtk::glib::Propagation::Proceed,
            }
        });
        holder.add_controller(keys);
    }

    fn table(&mut self, target: &gtk::Box, table: Table) {
        let grid = gtk::Grid::builder()
            .column_spacing(16)
            .row_spacing(8)
            .build();
        grid.add_css_class("bridge-table");
        grid.set_hexpand(true);
        for cell in table.cells {
            let widget = self.cell(&cell);
            let at = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
            grid.attach(
                &widget,
                at(cell.column),
                at(cell.row),
                at(cell.columns),
                at(cell.rows),
            );
        }
        // No scrolling of its own: GTK asks a scrolled window for the height of
        // wrapped labels at their narrowest, and the table would be a screen
        // tall. At most `MAX_COLUMNS` columns, and each cell wraps where it must.
        target.append(&grid);
    }

    fn cell(&mut self, cell: &Cell) -> gtk::Box {
        let widget = vertical(4);
        widget.add_css_class("bridge-cell");
        if cell.header {
            widget.add_css_class("bridge-cell-head");
        }
        for block in &cell.blocks {
            match block {
                Block::Paragraph(runs) => self.text(&widget, runs, "bridge-cell-text", cell.align),
                Block::Image { address, alt, link } => {
                    self.image(&widget, address.clone(), alt.clone(), link.clone());
                }
                _ => {}
            }
        }
        widget
    }
}

/// The characters of text that a block puts in front of Pango itself (what is
/// inside a container is a step of its own), and 1 for the rest.
fn weight(block: &Block) -> usize {
    let runs = |runs: &[Run]| -> usize {
        runs.iter()
            .map(|run| match run {
                Run::Text { text, .. } => text.chars().count(),
                Run::Break => 1,
            })
            .sum()
    };
    match block {
        Block::Paragraph(text) | Block::Heading { runs: text, .. } => runs(text),
        Block::Code(text) => text.chars().count(),
        Block::Table(table) => table
            .cells
            .iter()
            .flat_map(|cell| &cell.blocks)
            .map(|block| match block {
                Block::Paragraph(text) => runs(text),
                _ => 1,
            })
            .sum(),
        _ => 1,
    }
    .max(1)
}

/// What a picture that is a link is called for a screen reader: its text, and
/// that it is a link.
fn link_name(name: &str) -> String {
    gettext("{}, link").replace("{}", name)
}

/// The direction of a widget and of all that is in it, but code, which is read
/// from left to right whatever the article is.
fn face_deep(widget: &gtk::Widget, direction: gtk::TextDirection) {
    if widget.has_css_class("bridge-code") {
        return;
    }
    widget.set_direction(direction);
    let mut child = widget.first_child();
    while let Some(inner) = child {
        face_deep(&inner, direction);
        child = inner.next_sibling();
    }
}

fn vertical(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

/// One label of a code block: its lines, which keep their spaces.
fn code_label(text: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .use_markup(false)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::Char)
        .xalign(0.0)
        .selectable(true)
        .build();
    label.add_css_class("monospace");
    label
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::article::blocks::parse;
    use crate::testing::display::start_application;
    use relm4::gtk::glib::translate::IntoGlib;

    fn runs_of(markdown: &str) -> Vec<Run> {
        match parse(markdown).into_iter().next() {
            Some(Block::Paragraph(runs)) => runs,
            other => panic!("not a paragraph: {other:?}"),
        }
    }

    #[test]
    fn the_markup_of_hostile_text_always_parses_and_shows_the_text_as_it_is() {
        let runs = runs_of(
            "<b>x</b> &amp; \"quoted\" <span foreground=\"red\">y</span> **b** [l](https://e.com/?a=1&b=\"2\"<3>) `<tt>` ' &lt;",
        );

        for segment in segments(&runs) {
            let text = markup_text(&segment.markup)
                .unwrap_or_else(|| panic!("does not parse: {}", segment.markup));
            assert_eq!(text, segment.plain);
        }
    }

    #[test]
    fn a_link_carries_its_address_escaped() {
        let runs = runs_of("[go](https://example.com/?a=1&b=\"2\")");

        let [segment] = segments(&runs).try_into().expect("one segment");

        assert!(segment.has_link);
        assert!(
            segment
                .markup
                .contains("href=\"https://example.com/?a=1&amp;b=%222%22\""),
            "{}",
            segment.markup
        );
        assert!(!segment.markup.contains("\"2\""), "{}", segment.markup);
    }

    #[test]
    fn text_with_no_link_has_no_link_markup() {
        let runs = runs_of("[go](javascript:alert(1)) and [there](file:///etc/passwd)");

        let [segment] = segments(&runs).try_into().expect("one segment");

        assert!(!segment.has_link);
        assert!(!segment.markup.contains("<a "), "{}", segment.markup);
        assert_eq!(segment.plain, "go and there");
    }

    #[test]
    fn a_very_long_paragraph_is_cut_in_labels_without_losing_a_character() {
        let text = "word ".repeat(100_000);
        let runs = vec![Run::Text {
            text: text.clone(),
            style: Style::default(),
        }];

        let parts = segments(&runs);

        assert!(parts.len() >= 100_000 * 5 / MAX_LABEL);
        assert!(parts
            .iter()
            .all(|part| part.plain.chars().count() <= MAX_LABEL + 1));
        let joined: String = parts.iter().map(|part| part.plain.as_str()).collect();
        assert_eq!(joined, text);
    }

    fn plain_run(text: &str) -> Run {
        Run::Text {
            text: text.to_owned(),
            style: Style::default(),
        }
    }

    #[test]
    fn a_long_paragraph_is_cut_at_a_space_and_no_word_is_broken() {
        let text = (0..3_000)
            .map(|n| format!("w{}x", n * 7_919 % 1_000))
            .collect::<Vec<_>>()
            .join(" ");

        let parts = segments(&[plain_run(&text)]);

        assert!(parts.len() > 2);
        assert_eq!(
            parts
                .iter()
                .map(|part| part.plain.as_str())
                .collect::<String>(),
            text
        );
        for pair in parts.windows(2) {
            assert!(
                pair[0].plain.ends_with(' ') || pair[1].plain.starts_with(' '),
                "a word is broken between {:?} and {:?}",
                &pair[0].plain[pair[0].plain.len().saturating_sub(12)..],
                &pair[1].plain[..12.min(pair[1].plain.len())]
            );
        }
        assert!(parts
            .iter()
            .all(|part| part.plain.chars().count() <= MAX_LABEL + 1));
    }

    #[test]
    fn a_space_right_after_the_cut_stays_with_the_label_before_and_not_at_the_start_of_the_next() {
        let text = format!("{} next words", "x".repeat(MAX_LABEL));

        let parts = segments(&[plain_run(&text)]);

        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1].plain, "next words");
    }

    #[test]
    fn a_word_that_does_not_fit_at_the_end_of_a_label_goes_whole_to_the_next_one() {
        let bold = Style {
            bold: true,
            ..Style::default()
        };
        let runs = [
            plain_run(&"a ".repeat(MAX_LABEL / 2 - 5)),
            Run::Text {
                text: "internationalization".to_owned(),
                style: bold,
            },
        ];

        let parts = segments(&runs);

        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1].plain, "internationalization");
    }

    #[test]
    fn a_text_with_no_spaces_but_one_at_its_start_fills_its_labels() {
        let text = format!("第一 {}", "文字".repeat(MAX_LABEL));
        let runs = vec![Run::Text {
            text: text.clone(),
            style: Style::default(),
        }];

        let parts = segments(&runs);

        assert_eq!(parts[0].plain.chars().count(), MAX_LABEL);
        assert_eq!(parts.len(), 3);
        let joined: String = parts.iter().map(|part| part.plain.as_str()).collect();
        assert_eq!(joined, text);
    }

    #[test]
    fn a_word_with_no_spaces_is_cut_in_the_middle_and_nothing_is_lost() {
        let text = "é".repeat(MAX_LABEL * 3 + 5);
        let runs = vec![Run::Text {
            text: text.clone(),
            style: Style::default(),
        }];

        let joined: String = segments(&runs)
            .iter()
            .map(|part| part.plain.as_str())
            .collect();

        assert_eq!(joined, text);
    }

    #[gtk::test]
    fn a_label_whose_markup_would_not_parse_shows_its_plain_text_and_not_nothing() {
        let into = vertical(0);
        let builder = Builder::new(&into, Vec::new(), Rc::new(|_| {}));
        let broken = Segment {
            markup: "<b>never closed & <".to_owned(),
            plain: "never closed & <".to_owned(),
            has_link: false,
        };

        let label = builder.label(&broken, Align::Start);

        assert_eq!(label.text(), "never closed & <");
    }

    #[test]
    fn the_tooltip_of_a_link_is_its_address_with_no_mark_of_direction() {
        let style = Style {
            link: Some(Arc::from("https://example.com/\u{202E}fdp.exe")),
            ..Style::default()
        };

        let markup = run_markup("a pdf", &style);

        assert!(
            markup.contains("title=\"https://example.com/fdp.exe\""),
            "{markup}"
        );
        assert!(markup_text(&markup).is_some());
    }

    #[gtk::test]
    fn the_tooltip_of_a_link_is_read_as_markup_and_so_is_escaped_twice() {
        start_application();
        let shown = |address: &str| {
            let style = Style {
                link: Some(Arc::from(address)),
                ..Style::default()
            };
            let markup = run_markup("a page", &style);
            let title = markup
                .split_once("title=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .map(|(title, _)| html_escape::decode_html_entities(title).into_owned())
                .expect("a title");
            // What GTK does with it: the attribute, and then the tooltip.
            let tooltip = gtk::Label::new(None);
            tooltip.set_markup(&title);
            tooltip.text().to_string()
        };

        assert_eq!(
            shown("https://example.com/?a=1&b=2"),
            "https://example.com/?a=1&b=2"
        );
        assert_eq!(
            shown("https://example.com/&#x202e;fdp.exe"),
            "https://example.com/&#x202e;fdp.exe",
            "an entity is text, and not a mark of direction"
        );
    }

    /// Builds all of `blocks` into a box.
    fn built(
        blocks: Vec<Block>,
        direction: Option<TextDirection>,
    ) -> (gtk::Box, Builder, Rc<std::cell::RefCell<Vec<String>>>) {
        let said = Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = Rc::clone(&said);
        let into = vertical(0);
        let mut builder = Builder::new(
            &into,
            blocks,
            Rc::new(move |address: &str| log.borrow_mut().push(address.to_owned())),
        )
        .with_direction(direction);
        while builder.step().is_some() {}
        (into, builder, said)
    }

    fn all_widgets(widget: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
        out.push(widget.clone());
        let mut child = widget.first_child();
        while let Some(inner) = child {
            all_widgets(&inner, out);
            child = inner.next_sibling();
        }
    }

    #[gtk::test]
    fn an_article_from_right_to_left_has_every_widget_so_but_its_code() {
        let blocks = parse(
            "# Title\n\nshort\n\n> a quote\n\n- one\n- two\n\n| a | b |\n| - | - |\n| c | d |\n\n```\ncode\n```\n\nfin",
        );

        let (into, _, _) = built(blocks, Some(TextDirection::RightToLeft));

        let mut widgets = Vec::new();
        all_widgets(into.upcast_ref(), &mut widgets);
        let code = widgets
            .iter()
            .find(|widget| widget.has_css_class("bridge-code"))
            .expect("the code");
        let mut inside_code = Vec::new();
        all_widgets(code, &mut inside_code);
        let wrong: Vec<String> = widgets
            .iter()
            .skip(1)
            .filter(|widget| !inside_code.contains(widget))
            .filter(|widget| widget.direction() != gtk::TextDirection::Rtl)
            .map(|widget| widget.type_().name().to_owned())
            .collect();
        assert!(wrong.is_empty(), "not from right to left: {wrong:?}");
        assert!(inside_code
            .iter()
            .all(|widget| widget.direction() != gtk::TextDirection::Rtl));
    }

    #[gtk::test]
    fn an_article_with_no_direction_leaves_the_widgets_alone() {
        let (into, _, _) = built(parse("a paragraph"), None);

        assert_eq!(
            into.first_child().expect("a label").direction(),
            gtk::Widget::default_direction()
        );
    }

    fn the_link_of_an_image(link: Option<&str>) -> Vec<Block> {
        vec![Block::Image {
            address: "https://example.com/still.jpg".to_owned(),
            alt: "A video".to_owned(),
            link: link.map(Arc::from),
        }]
    }

    #[gtk::test]
    fn an_image_in_a_link_is_a_control_that_says_so() {
        let (_, builder, said) = built(
            the_link_of_an_image(Some("https://example.com/video.mp4")),
            None,
        );
        let holder = &builder.images[0].holder;

        assert_eq!(holder.accessible_role(), gtk::AccessibleRole::Link);
        assert!(holder.is_focusable());
        assert_eq!(
            holder.cursor().expect("a cursor").name().as_deref(),
            Some("pointer")
        );
        assert_eq!(
            holder.tooltip_text().as_deref(),
            Some("https://example.com/video.mp4")
        );
        let keys = holder
            .observe_controllers()
            .into_iter()
            .find_map(|item| item.ok()?.downcast::<gtk::EventControllerKey>().ok())
            .expect("keys");
        let enter: bool = keys.emit_by_name(
            "key-pressed",
            &[
                &gtk::gdk::Key::Return.into_glib(),
                &0_u32,
                &gtk::gdk::ModifierType::empty(),
            ],
        );
        let other: bool = keys.emit_by_name(
            "key-pressed",
            &[
                &gtk::gdk::Key::a.into_glib(),
                &0_u32,
                &gtk::gdk::ModifierType::empty(),
            ],
        );
        assert!(enter && !other);
        let click = holder
            .observe_controllers()
            .into_iter()
            .find_map(|item| item.ok()?.downcast::<gtk::GestureClick>().ok())
            .expect("a click");
        click.emit_by_name::<()>("released", &[&1_i32, &1.0_f64, &1.0_f64]);
        assert_eq!(
            said.borrow().as_slice(),
            [
                "https://example.com/video.mp4",
                "https://example.com/video.mp4"
            ]
        );
    }

    #[gtk::test]
    fn an_image_with_no_link_is_not_a_control() {
        let (_, builder, said) = built(the_link_of_an_image(None), None);
        let holder = &builder.images[0].holder;

        assert_ne!(holder.accessible_role(), gtk::AccessibleRole::Link);
        assert!(!holder.is_focusable());
        assert_eq!(holder.observe_controllers().n_items(), 0);
        assert!(said.borrow().is_empty());
    }

    #[test]
    fn the_name_of_an_image_that_is_a_link_says_the_text_and_that_it_is_a_link() {
        assert_eq!(link_name("A video"), "A video, link");
    }

    #[gtk::test]
    fn a_picture_that_comes_later_is_from_right_to_left_too() {
        let (_, mut builder, _) =
            built(the_link_of_an_image(None), Some(TextDirection::RightToLeft));
        let texture = gtk::gdk::MemoryTexture::new(
            2,
            2,
            gtk::gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &gtk::glib::Bytes::from_owned(vec![0_u8; 16]),
            8,
        );

        builder.images[0].show(texture.upcast_ref());

        let picture = builder.images[0].holder.first_child().expect("a picture");
        assert_eq!(picture.direction(), gtk::TextDirection::Rtl);
    }

    #[gtk::test]
    fn gtk_is_never_left_to_open_an_address_of_a_link() {
        let said = Rc::new(std::cell::RefCell::new(Vec::new()));
        let into = vertical(0);
        let log = Rc::clone(&said);
        let builder = Builder::new(
            &into,
            Vec::new(),
            Rc::new(move |address: &str| log.borrow_mut().push(address.to_owned())),
        );
        let part = Segment {
            markup: "<a href=\"https://example.com/\">x</a>".to_owned(),
            plain: "x".to_owned(),
            has_link: true,
        };
        let label = builder.label(&part, Align::Start);

        for address in ["https://example.com/", "file:///etc/passwd"] {
            let stopped: bool = label.emit_by_name("activate-link", &[&address]);
            assert!(stopped, "{address} was left to GTK");
        }

        assert_eq!(said.borrow().as_slice(), ["https://example.com/"]);
    }

    #[test]
    fn code_is_cut_at_lines_and_a_single_huge_line_is_cut_too() {
        let lines = "line\n".repeat(10_000);
        let parts = code_parts(lines.trim_end());
        assert!(parts.len() > 1 && parts.iter().all(|part| part.chars().count() <= MAX_LABEL));
        assert_eq!(parts.join("\n"), lines.trim_end());

        let one_line = "x".repeat(MAX_LABEL * 3 + 7);
        let parts = code_parts(&one_line);
        assert!(parts.iter().all(|part| part.chars().count() <= MAX_LABEL));
        assert_eq!(parts.concat(), one_line);
    }
}
