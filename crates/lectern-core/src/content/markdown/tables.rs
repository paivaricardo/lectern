// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What to do with each table of a page: a table of data goes to GFM's
//! syntax when that can hold it and to HTML when it cannot, and a table that
//! only lays out the page is not a table at all.
//!
//! A GFM table is one header row and body rows no wider than it, with
//! nothing but inline text in the cells: no merged cell, no header beyond
//! the first row, no list, code block or table inside. A table without a
//! header row does not fit either, since GFM would show an empty one, nor
//! does one with more than [`MAX_COLUMNS`].

use std::collections::HashMap;

use super::tree::Tree;

/// The widest GFM table. Every row is written as wide as the header, so that
/// a small page with a very wide one would become a very large text.
const MAX_COLUMNS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Table {
    Gfm,
    Html,
    Layout,
}

/// Every table of the page, by the index of its element.
pub(super) fn tables(tree: &Tree) -> HashMap<usize, Table> {
    let mut found = HashMap::new();
    let mut open: Vec<Shape> = Vec::new();
    for at in 0..tree.len() {
        while open.last().is_some_and(|shape| shape.end <= at) {
            close(&mut open, &mut found);
        }
        if tree.tag(at) == "table" {
            if let Some(around) = open.last_mut() {
                around.holds_parts = true;
            }
            open.push(Shape::new(tree, at));
        } else if let Some(shape) = open.last_mut() {
            shape.read(tree, at);
        }
    }
    while !open.is_empty() {
        close(&mut open, &mut found);
    }
    found
}

fn close(open: &mut Vec<Shape>, found: &mut HashMap<usize, Table>) {
    if let Some(shape) = open.pop() {
        found.insert(shape.at, shape.table());
    }
}

/// What a table is made of, without what is in the tables inside it.
struct Shape {
    at: usize,
    end: usize,
    /// What the page says it is for, when it says.
    purpose: Option<Purpose>,
    /// Holds a table, a heading or a code block, as the frame of a page does.
    holds_parts: bool,
    /// Has a merged cell, or a block that GFM's cells cannot hold.
    exceeds_gfm: bool,
    rows: Vec<Row>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Data,
    Layout,
}

#[derive(Default)]
struct Row {
    cells: usize,
    headers: usize,
    in_head: bool,
}

impl Row {
    fn is_header(&self) -> bool {
        self.cells > 0 && (self.in_head || self.headers == self.cells)
    }
}

impl Shape {
    fn new(tree: &Tree, at: usize) -> Self {
        Self {
            at,
            end: tree.end(at),
            purpose: matches!(tree.attribute(at, "role"), Some("none" | "presentation"))
                .then_some(Purpose::Layout),
            holds_parts: false,
            exceeds_gfm: false,
            rows: Vec::new(),
        }
    }

    fn read(&mut self, tree: &Tree, at: usize) {
        match tree.tag(at) {
            "caption" => self.holds_data(),
            "tr" => self.rows.push(Row {
                in_head: tree
                    .parent(at)
                    .is_some_and(|parent| tree.tag(parent) == "thead"),
                ..Row::default()
            }),
            tag @ ("td" | "th") => {
                self.exceeds_gfm |= span(tree, at, "colspan") > 1 || span(tree, at, "rowspan") != 1;
                if let Some(row) = self.rows.last_mut() {
                    row.cells += 1;
                    row.headers += usize::from(tag == "th");
                }
                if tag == "th" {
                    self.holds_data();
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" => self.holds_parts = true,
            "blockquote" | "dir" | "dl" | "figure" | "hr" | "menu" | "ol" | "ul" => {
                self.exceeds_gfm = true;
            }
            _ => {}
        }
    }

    fn holds_data(&mut self) {
        self.purpose.get_or_insert(Purpose::Data);
    }

    fn table(&self) -> Table {
        let columns = self.rows.iter().map(|row| row.cells).max().unwrap_or(0);
        let rows = self.rows.iter().filter(|row| row.cells > 0).count();
        // Nothing says it holds data, and its shape says it does not: the
        // frame of an old page or of a newsletter, or a code listing beside
        // its line numbers.
        let is_frame = self.purpose.is_none() && (columns <= 1 || rows <= 1 || self.holds_parts);
        if self.purpose == Some(Purpose::Layout) || rows == 0 || is_frame {
            return Table::Layout;
        }
        let mut body = self.rows.iter().filter(|row| row.cells > 0);
        let header = body.next().filter(|row| row.is_header());
        let fits = !(self.exceeds_gfm || self.holds_parts || columns > MAX_COLUMNS)
            && header.is_some_and(|header| {
                body.all(|row| !row.in_head && row.cells <= header.cells && !has_only_headers(row))
            });
        if fits {
            Table::Gfm
        } else {
            Table::Html
        }
    }
}

/// Whether a row of the body is a header of its own, in the middle of the
/// table. A lone header cell is a row's title, not a column's.
fn has_only_headers(row: &Row) -> bool {
    row.cells > 1 && row.headers == row.cells
}

/// How many columns or rows a cell takes. A `rowspan` of 0 takes all the
/// rows left.
pub(super) fn span(tree: &Tree, at: usize, name: &str) -> u16 {
    tree.attribute(at, name)
        .and_then(|span| span.trim().parse().ok())
        .filter(|&span| span > 0 || name == "rowspan")
        .unwrap_or(1)
        .min(1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(html: &str, expected: &[Table]) {
        let tree = Tree::parse(html);
        let tables = tables(&tree);
        let found: Vec<Table> = (0..tree.len())
            .filter_map(|at| tables.get(&at).copied())
            .collect();
        assert_eq!(found, expected, "{html}");
    }

    const HEADER: &str = "<tr><th>a</th><th>b</th></tr>";

    #[test]
    fn a_table_of_inline_text_under_one_header_fits() {
        for body in [
            "",
            "<tr><td>1</td><td><b>2</b><br>3</td></tr>",
            "<tr><th>1</th><td>2</td></tr>",
            "<tr><td>1</td></tr>",
            "<tr><td colspan=\"1\">1</td><td rowspan=\"x\">2</td></tr>",
        ] {
            check(&format!("<table>{HEADER}{body}</table>"), &[Table::Gfm]);
        }
        check(
            "<table><thead><tr><td>a</td><td>b</td></tr></thead>\
             <tbody><tr><td>1</td><td>2</td></tr></tbody></table>",
            &[Table::Gfm],
        );
    }

    #[test]
    fn what_gfm_cannot_hold_stays_in_html() {
        for body in [
            "<tr><td colspan=\"2\">1</td></tr>",
            "<tr><td rowspan=\"0\">1</td><td>2</td></tr>",
            "<tr><td>1</td><td>2</td><td>3</td></tr>",
            "<tr><td>1</td><td><ul><li>2</li></ul></td></tr>",
            "<tr><td>1</td><td><pre>2</pre></td></tr>",
            "<tr><th>c</th><th>d</th></tr>",
        ] {
            check(&format!("<table>{HEADER}{body}</table>"), &[Table::Html]);
        }
        check(
            "<table><tr><td>1</td><td>2</td></tr><tr><td>3</td><td>4</td></tr></table>",
            &[Table::Html],
        );
        check(
            &format!("<table><tr>{}</tr></table>", "<th>a</th>".repeat(65)),
            &[Table::Html],
        );
        // Its caption says that it holds data.
        check(
            "<table><caption>a</caption><tr><td>1</td></tr></table>",
            &[Table::Html],
        );
        check(
            "<table><thead><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></thead>\
             <tbody><tr><td>1</td><td>2</td></tr></tbody></table>",
            &[Table::Html],
        );
        check(
            &format!("<table>{HEADER}<tr><td>1</td><td><table>{HEADER}</table></td></tr></table>"),
            &[Table::Html, Table::Gfm],
        );
    }

    #[test]
    fn a_row_without_cells_is_not_the_header() {
        check(
            &format!("<table><tr></tr>{HEADER}<tr><td>1</td><td>2</td></tr></table>"),
            &[Table::Gfm],
        );
    }

    #[test]
    fn a_span_is_what_a_browser_takes() {
        for (written, columns, rows) in [
            ("2", 2, 2),
            (" 3 ", 3, 3),
            ("0", 1, 0),
            ("9999", 1000, 1000),
            ("-1", 1, 1),
            ("two", 1, 1),
        ] {
            let html = format!("<td colspan=\"{written}\" rowspan=\"{written}\">a</td>");
            let tree = Tree::parse(&html);
            assert_eq!(span(&tree, 1, "colspan"), columns, "{written}");
            assert_eq!(span(&tree, 1, "rowspan"), rows, "{written}");
        }
    }

    #[test]
    fn a_table_that_only_lays_out_the_page_is_none() {
        for html in [
            "<table role=\"presentation\"><tr><th>a</th><th>b</th></tr></table>",
            "<table role=\"none\"><tr><th>a</th><th>b</th></tr></table>",
            "<table><caption>a</caption></table>",
            "<table><caption>a</caption><tr></tr></table>",
            "<table><tr><td>a</td></tr><tr><td>b</td></tr></table>",
            "<table><tr><td>a</td><td>b</td></tr></table>",
            "<table></table>",
            "<table><tr><td>a</td><td><h2>b</h2></td></tr></table>",
            "<table><tr><td>1</td><td><pre>a</pre></td></tr></table>",
        ] {
            check(html, &[Table::Layout]);
        }
        check(
            &format!("<table><tr><td>a</td><td><table>{HEADER}</table></td></tr></table>"),
            &[Table::Layout, Table::Gfm],
        );
    }
}
