// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The arranged HTML as Markdown: `CommonMark` with GFM's tables,
//! strikethrough and footnotes, written by htmd.

use htmd::element_handler::{Context, Element, HandlerResult, Handlers};
use htmd::options::{BrStyle, BulletListMarker, Options};
use htmd::HtmlToMarkdown;

use super::arrange::{NOTE, NUMBER, VERBATIM_BLOCK};
use super::leaf::VERBATIM;
use crate::content::ContentError;

pub(super) fn write(arranged: String) -> Result<String, ContentError> {
    let writer = HtmlToMarkdown::builder()
        .options(Options {
            // A space before the end of a line does not survive in a list.
            br_style: BrStyle::Backslash,
            bullet_list_marker: BulletListMarker::Dash,
            ul_bullet_spacing: 1,
            ol_number_spacing: 1,
            // One long cell would make every row as long.
            pad_table_cells: false,
            ..Options::default()
        })
        .add_handler(vec![VERBATIM], verbatim)
        .add_handler(vec![VERBATIM_BLOCK], verbatim_block)
        .add_handler(vec![NOTE], note)
        .add_handler(vec!["ol"], ordered_list)
        .build();
    let parsed = writer.html_to_tree(&arranged);
    // The text is written in the memory this frees.
    drop(arranged);
    parsed
        .and_then(|page| writer.convert(page))
        .map_err(|_| ContentError::Conversion)
}

fn text(element: &Element) -> String {
    element
        .node
        .children()
        .iter()
        .filter_map(|child| child.text().map(|text| text.to_string()))
        .collect()
}

#[expect(clippy::unnecessary_wraps, reason = "the signature of htmd's handlers")]
fn verbatim(_: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    Some(text(element).into())
}

#[expect(clippy::unnecessary_wraps, reason = "the signature of htmd's handlers")]
fn verbatim_block(_: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    Some(format!("\n\n{}\n\n", text(element)).into())
}

/// An ordered list from 0, which htmd would number from 1.
fn ordered_list(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    if element.node.attr("start").as_deref() != Some("0") {
        return handlers.fallback(element);
    }
    let mut list = String::new();
    for (number, item) in element.node.children().iter().enumerate() {
        let item = handlers.handle(&item, element.context)?.content;
        // An item ends with a blank line when its content does.
        let is_loose = list.ends_with("\n\n");
        list.truncate(list.trim_end_matches('\n').len());
        list.push_str(if is_loose { "\n\n" } else { "\n" });
        let marker = format!("{number}. ");
        let indentation = " ".repeat(marker.len());
        list.push_str(&marker);
        for (index, line) in item.trim_start_matches('\n').lines().enumerate() {
            if index > 0 {
                list.push('\n');
                list.push_str(if line.is_empty() { "" } else { &indentation });
            }
            list.push_str(line);
        }
    }
    let list = list.trim_matches('\n');
    let parent = element.node.parent();
    let is_in_item = parent.is_some_and(|parent| parent.tag_name() == Some("li"));
    let edge = if is_in_item { "\n" } else { "\n\n" };
    Some(format!("{edge}{list}{edge}").into())
}

/// A GFM footnote: the lines after the first are indented, so as to be part
/// of it.
fn note(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let number = element.node.attr(NUMBER)?;
    let content = handlers.walk_children_content(element.node, Context::BLOCK);
    let mut note = format!("\n\n[^{}]:", &*number);
    for (index, line) in content.trim().lines().enumerate() {
        match (index, line.is_empty()) {
            (0, _) => note.push(' '),
            (_, true) => note.push('\n'),
            (_, false) => note.push_str("\n    "),
        }
        note.push_str(line);
    }
    note.push_str("\n\n");
    Some(note.into())
}
