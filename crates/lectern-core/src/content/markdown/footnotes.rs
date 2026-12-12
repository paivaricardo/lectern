// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The footnotes of a page, found by how they are linked and not by the
//! classes of one generator.
//!
//! A reference is a short link to a place further down the page; its note is
//! the block there. Two things tell it from any other link within the page:
//! the note links back to the reference, as every generator of the web makes
//! it do, or the reference is superscript.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::links::Links;
use super::tables::Table;
use super::tree::{Content, Tree};

/// The longest text of a reference: `[nota 12]`.
const MARKER_CHARS: usize = 12;

/// The longest one, without its brackets, that may be only letters: `iii`.
/// More than that is a word.
const MARKER_LETTERS: usize = 3;

/// What each element of the page has to do with its footnotes. The notes are
/// numbered from 1, in the order of their first reference.
#[derive(Default)]
pub(super) struct Footnotes {
    references: HashMap<usize, usize>,
    definitions: HashMap<usize, usize>,
    /// The blocks that are notes, in document order, each apart from the
    /// others.
    blocks: Vec<usize>,
    /// The links from a note back to the text, and the rule and the heading
    /// of a section that holds nothing but notes.
    leftovers: HashSet<usize>,
}

impl Footnotes {
    /// The number of the note the link at `at` refers to.
    pub(super) fn reference(&self, at: usize) -> Option<usize> {
        self.references.get(&at).copied()
    }

    /// The number of the note the block at `at` is.
    pub(super) fn definition(&self, at: usize) -> Option<usize> {
        self.definitions.get(&at).copied()
    }

    pub(super) fn is_leftover(&self, at: usize) -> bool {
        self.leftovers.contains(&at)
    }

    /// The block of the note with this number.
    pub(super) fn block(&self, number: usize) -> Option<usize> {
        let is_it = |at: &&usize| self.definitions.get(at) == Some(&number);
        self.blocks.iter().find(is_it).copied()
    }

    /// The notes inside the element `around`, or that it is.
    pub(super) fn inside(&self, tree: &Tree, around: usize) -> Vec<usize> {
        let first = self.blocks.partition_point(|&block| block < around);
        self.blocks[first..]
            .iter()
            .copied()
            .take_while(|&block| tree.is_within(block, around))
            .collect()
    }

    /// Finds the footnotes of the page, without the blocks `refused`.
    pub(super) fn find(
        tree: &Tree,
        links: &Links<'_>,
        tables: &HashMap<usize, Table>,
        refused: &HashSet<usize>,
    ) -> Self {
        let jumps = jumps(tree, links);
        let candidates = candidates(tree, &jumps);
        let notes = notes(tree, &candidates);

        let mut found = Self::default();
        let mut anchors = HashSet::new();
        // Also those only a table kept in HTML refers to.
        let mut all = BTreeSet::new();
        let in_html = html_tables(tree, tables);
        for &(link, note) in &candidates {
            if !notes.contains(&note) || refused.contains(&note) {
                continue;
            }
            anchors.extend(places(tree, link));
            all.insert(note);
            // A table kept in HTML cannot hold a GFM reference: there it
            // stays a link to the page.
            if around(tree, link, &in_html).is_some() {
                continue;
            }
            let next = found.definitions.len() + 1;
            let number = *found.definitions.entry(note).or_insert(next);
            found.references.insert(link, number);
        }
        found.blocks = found.definitions.keys().copied().collect();
        found.blocks.sort_unstable();
        let all: Vec<usize> = all.into_iter().collect();
        let words = words_before(tree);
        found.leftovers = jumps
            .iter()
            .filter(|jump| anchors.contains(&jump.to))
            .map(|jump| jump.link)
            .filter(|&link| {
                around(tree, link, &all).is_some_and(|note| is_way_back(tree, link, note, &words))
            })
            .collect();
        found.leave_out_the_sections(tree);
        found
    }

    /// Leaves out the rules and the headings around the notes, when nothing
    /// else is in their section.
    fn leave_out_the_sections(&mut self, tree: &Tree) {
        let mut emptied: HashSet<usize> = self.definitions.keys().copied().collect();
        let mut around: Vec<usize> = emptied.iter().filter_map(|&at| tree.parent(at)).collect();
        // From the last one back: a section with a note yet to come fails at
        // its first child.
        around.sort_unstable();
        around.dedup();
        while let Some(section) = around.pop() {
            if matches!(tree.tag(section), "article" | "body" | "html" | "main")
                || emptied.contains(&section)
            {
                continue;
            }
            let mut leftovers = Vec::new();
            let mut has_notes = false;
            let only_notes = tree.children(section).all(|child| {
                has_notes |= emptied.contains(&child);
                leftovers.push(child);
                match tree.content(child) {
                    Content::Text(text) => text.trim().is_empty(),
                    // A heading after the notes is of something else.
                    Content::Element { tag, .. } => {
                        *tag == "hr" || emptied.contains(&child) || (is_heading(tag) && !has_notes)
                    }
                }
            });
            if only_notes {
                leftovers.retain(|child| tree.tag(*child) == "hr" || is_heading(tree.tag(*child)));
                self.leftovers.extend(leftovers);
                emptied.insert(section);
                around.extend(tree.parent(section));
            }
        }
    }
}

/// A link to another place of the page.
struct Jump {
    link: usize,
    to: usize,
}

fn jumps(tree: &Tree, links: &Links<'_>) -> Vec<Jump> {
    let mut places: HashMap<&str, usize> = HashMap::new();
    for at in 0..tree.len() {
        let name = (tree.tag(at) == "a").then(|| tree.attribute(at, "name"));
        for id in [tree.attribute(at, "id"), name.flatten()]
            .into_iter()
            .flatten()
        {
            places.entry(id).or_insert(at);
        }
    }
    (0..tree.len())
        .filter(|&at| tree.tag(at) == "a")
        .filter_map(|link| {
            let fragment = links.fragment(tree.attribute(link, "href")?)?;
            let to = *places.get(fragment.as_str())?;
            Some(Jump { link, to })
        })
        .collect()
}

/// The links that look like references, each with the block it leads to.
fn candidates(tree: &Tree, jumps: &[Jump]) -> Vec<(usize, usize)> {
    // The links to each place, in document order.
    let mut back: HashMap<usize, Vec<usize>> = HashMap::new();
    for jump in jumps {
        back.entry(jump.to).or_default().push(jump.link);
    }
    jumps
        .iter()
        .filter(|jump| is_marker(&tree.text(jump.link)))
        .filter_map(|jump| {
            let note = block(tree, jump.to)?;
            if note < tree.end(jump.link) {
                return None;
            }
            let links_back = || {
                places(tree, jump.link)
                    .filter_map(|place| back.get(&place))
                    .any(|links| {
                        let next = links.partition_point(|&link| link < note);
                        links
                            .get(next)
                            .is_some_and(|&link| tree.is_within(link, note))
                    })
            };
            let superscript = || {
                places(tree, jump.link).any(|place| tree.tag(place) == "sup")
                    || tree
                        .children(jump.link)
                        .any(|child| tree.tag(child) == "sup")
            };
            (links_back() || superscript()).then_some((jump.link, note))
        })
        .collect()
}

/// Of the blocks the candidates lead to, those that are one note each.
fn notes(tree: &Tree, candidates: &[(usize, usize)]) -> HashSet<usize> {
    let mut blocks: Vec<usize> = candidates.iter().map(|&(_, note)| note).collect();
    blocks.sort_unstable();
    blocks.dedup();
    let headings = (0..tree.len()).filter(|&at| is_heading(tree.tag(at)));
    // Both lists are in document order: one pass finds what each block holds.
    let mut headings = headings.peekable();
    let mut notes = HashSet::new();
    for (index, &block) in blocks.iter().enumerate() {
        while headings.next_if(|&heading| heading < block).is_some() {}
        let holds_heading = headings
            .peek()
            .is_some_and(|&heading| tree.is_within(heading, block));
        let holds_note = blocks
            .get(index + 1)
            .is_some_and(|&next| tree.is_within(next, block));
        if !holds_heading && !holds_note && !tree.text(block).trim().is_empty() {
            notes.insert(block);
        }
    }
    notes
}

/// The link and the inline elements right around it, any of which may carry
/// the name a note links back to.
fn places(tree: &Tree, link: usize) -> impl Iterator<Item = usize> + '_ {
    let around = tree
        .ancestors(link)
        .take_while(|&around| is_inline(tree.tag(around)))
        .take(3);
    std::iter::once(link).chain(around)
}

/// The block a name is on: its own element, or the one around an anchor that
/// opens it.
fn block(tree: &Tree, place: usize) -> Option<usize> {
    let block = std::iter::once(place)
        .chain(tree.ancestors(place))
        .take(4)
        .find(|&at| !is_inline(tree.tag(at)))?;
    matches!(
        tree.tag(block),
        "aside" | "dd" | "div" | "footer" | "li" | "p" | "section"
    )
    .then_some(block)
}

fn is_inline(tag: &str) -> bool {
    matches!(
        tag,
        "a" | "b" | "em" | "i" | "span" | "strong" | "sub" | "sup"
    )
}

fn is_heading(tag: &str) -> bool {
    matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

/// Whether a link's text is a footnote's mark: a number, a sign or a few
/// letters, perhaps in brackets, or a word with a number after it.
fn is_marker(text: &str) -> bool {
    let text = text.trim();
    let bare = text
        .trim_matches(|char: char| char.is_whitespace() || matches!(char, '(' | ')' | '[' | ']'));
    let is_sign = |char| matches!(char, '*' | '†' | '‡' | '§' | '¶');
    let length = bare.chars().count();
    text.chars().count() <= MARKER_CHARS
        && bare
            .chars()
            .any(|char| char.is_alphanumeric() || is_sign(char))
        && (length <= MARKER_LETTERS
            || !bare.chars().any(char::is_alphabetic)
            || bare.ends_with(char::is_numeric))
}

/// Whether a link from inside `note` to its reference is only the way back,
/// and not a part of what the note says: it is a sign, or it comes before or
/// after all the words.
fn is_way_back(tree: &Tree, link: usize, note: usize, words: &[usize]) -> bool {
    let end = tree.end(link);
    words[link] == words[note]
        || words[end] == words[tree.end(note)]
        || words[link] == words[end]
        || is_marker(&tree.text(link))
}

/// How many texts with letters or digits come before each node, and before
/// the end.
fn words_before(tree: &Tree) -> Vec<usize> {
    let mut words = 0;
    let mut before = vec![words];
    for at in 0..tree.len() {
        if let Content::Text(text) = tree.content(at) {
            words += usize::from(text.chars().any(char::is_alphanumeric));
        }
        before.push(words);
    }
    before
}

/// The one of `elements`, which are in document order and apart from each
/// other, that the node `at` is inside of.
fn around(tree: &Tree, at: usize, elements: &[usize]) -> Option<usize> {
    let after = elements.partition_point(|&element| element <= at);
    let before = *elements[..after].last()?;
    tree.is_within(at, before).then_some(before)
}

/// The outermost tables that stay in HTML, in document order.
fn html_tables(tree: &Tree, tables: &HashMap<usize, Table>) -> Vec<usize> {
    let mut outermost: Vec<usize> = Vec::new();
    let mut html: Vec<usize> = tables
        .iter()
        .filter(|(_, &table)| table == Table::Html)
        .map(|(&at, _)| at)
        .collect();
    html.sort_unstable();
    for at in html {
        if !outermost
            .last()
            .is_some_and(|&table| tree.is_within(at, table))
        {
            outermost.push(at);
        }
    }
    outermost
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::markdown::tables::tables;
    use url::Url;

    /// The text of each reference with its number, the text of each note by
    /// its number, and the text of what is left out.
    fn read(html: &str) -> (Vec<(String, usize)>, Vec<String>, Vec<String>) {
        let base = Url::parse("https://example.com/post").unwrap();
        let tree = Tree::parse(html);
        let tables = tables(&tree);
        let notes = Footnotes::find(
            &tree,
            &Links { base: Some(&base) },
            &tables,
            &HashSet::new(),
        );
        let text = |at: usize| tree.text(at).trim().to_owned();
        let references = (0..tree.len())
            .filter_map(|at| Some((text(at), notes.reference(at)?)))
            .collect();
        let mut definitions: Vec<(usize, usize)> = (0..tree.len())
            .filter_map(|at| Some((notes.definition(at)?, at)))
            .collect();
        definitions.sort_unstable();
        (
            references,
            definitions.into_iter().map(|(_, at)| text(at)).collect(),
            (0..tree.len())
                .filter(|&at| notes.is_leftover(at))
                .map(text)
                .collect(),
        )
    }

    #[test]
    fn the_generators_of_the_web_are_understood() {
        for html in [
            // GitHub.
            "<p>a<sup><a href=\"#user-content-fn-1\" id=\"user-content-fnref-1\">1</a></sup></p>\
             <section><h2>Notes</h2><ol><li id=\"user-content-fn-1\"><p>b \
             <a href=\"#user-content-fnref-1\">↩</a></p></li></ol></section>",
            // Pandoc.
            "<p>a<a href=\"#fn1\" id=\"fnref1\"><sup>1</sup></a></p>\
             <section><hr><ol><li id=\"fn1\"><p>b <a href=\"#fnref1\">↩</a></p></li></ol></section>",
            // kramdown, with the addresses made absolute.
            "<p>a<sup id=\"fnref:1\"><a href=\"https://example.com/post#fn:1\">1</a></sup></p>\
             <div><ol><li id=\"fn:1\"><p>b \
             <a href=\"https://example.com/post#fnref:1\">↩</a></p></li></ol></div>",
            // WordPress.
            "<p>a<sup><a href=\"#f-4\" id=\"f-4-link\">1</a></sup></p>\
             <ol><li id=\"f-4\">b <a href=\"#f-4-link\">↩</a></li></ol>",
            // Wikipedia.
            "<p>a<sup id=\"cite_ref-1\"><a href=\"#cite_note-1\">1</a></sup></p>\
             <ol><li id=\"cite_note-1\"><span><b><a href=\"#cite_ref-1\">↩</a></b></span> b</li></ol>",
            // Substack.
            "<p>a<a id=\"footnote-anchor-1\" href=\"#footnote-1\">1</a></p>\
             <div><a id=\"footnote-1\" href=\"#footnote-anchor-1\">↩</a><div><p>b</p></div></div>",
            // By hand, without a way back.
            "<p>a<sup><a href=\"#n1\">1</a></sup></p><p><a name=\"n1\"></a>b</p>",
        ] {
            let (references, notes, leftovers) = read(html);
            assert_eq!(references, [("1".into(), 1)], "{html}");
            assert_eq!(notes.len(), 1, "{html}");
            assert!(notes[0].contains('b'), "{html}");
            for left in leftovers {
                assert!(["↩", "Notes", ""].contains(&left.as_str()), "{html}");
            }
        }
    }

    #[test]
    fn notes_are_numbered_by_their_first_reference() {
        let note = |id: &str| format!("<li id=\"{id}\">{id} <a href=\"#r-{id}\">^</a></li>");
        let reference = |id: &str| format!("<sup id=\"r-{id}\"><a href=\"#{id}\">[{id}]</a></sup>");
        let html = format!(
            "<p>{}{}{}</p><ol>{}{}<li>c</li></ol>",
            reference("b"),
            reference("a"),
            reference("b"),
            note("a"),
            note("b")
        );
        let (references, notes, leftovers) = read(&html);
        assert_eq!(
            references,
            [("[b]".into(), 1), ("[a]".into(), 2), ("[b]".into(), 1)]
        );
        assert_eq!(notes, ["b ^", "a ^"]);
        assert_eq!(leftovers, ["^", "^"]);
    }

    #[test]
    fn other_links_within_the_page_are_no_footnotes() {
        for html in [
            // A table of contents, with the way back to it.
            "<ul id=\"toc\"><li><a href=\"#s1\">1</a></li></ul>\
             <div id=\"s1\"><h2>One</h2><p>a <a href=\"#toc\">up</a></p></div>",
            // A long text.
            "<p><sup><a href=\"#n\">see the last section</a></sup></p><p id=\"n\">a</p>",
            // Nothing there, or an empty place.
            "<p><sup><a href=\"#n\">1</a></sup></p><p>a</p>",
            "<p><sup><a href=\"#n\">1</a></sup></p><p id=\"n\"></p>",
            // A place before the link, or around it.
            "<p id=\"n\">a</p><p><sup><a href=\"#n\">1</a></sup></p>",
            "<div id=\"n\">a<sup><a href=\"#n\">1</a></sup></div>",
            // Neither a way back nor a superscript.
            "<p><a href=\"#n\">1</a></p><p id=\"n\">a</p>",
        ] {
            let (references, notes, leftovers) = read(html);
            assert!(references.is_empty(), "{html}");
            assert!(notes.is_empty(), "{html}");
            assert!(leftovers.is_empty(), "{html}");
        }
    }

    #[test]
    fn only_a_note_has_ways_back() {
        // Below the notes and above them, the same link is a link.
        let (_, notes, leftovers) = read(
            "<p><a href=\"#r1\">b</a> a<sup id=\"r1\"><a href=\"#n1\">1</a></sup></p>\
             <ol><li id=\"n1\">c <a href=\"#r1\">^</a></li></ol>\
             <p>As in <a href=\"#r1\">the first case</a>.</p>",
        );
        assert_eq!(notes, ["c ^"]);
        assert_eq!(leftovers, ["^"]);
        // In a note, words in the middle of others are not the way back.
        for (note, expected) in [
            ("<a href=\"#r1\">1.</a> c d", "1."),
            ("<a href=\"#r1\">Jump up</a> c d", "Jump up"),
            (
                "c d (<a href=\"#r1\">back to the text</a>)",
                "back to the text",
            ),
            ("c <a href=\"#r1\">a</a> d", "a"),
            ("c <a href=\"#r1\">↑</a> d", "↑"),
            ("As in <a href=\"#r1\">the first case</a>, but not so.", ""),
        ] {
            let (_, _, leftovers) = read(&format!(
                "<p>a<sup id=\"r1\"><a href=\"#n1\">1</a></sup></p><p id=\"n1\">{note}</p>"
            ));
            assert_eq!(leftovers.join(" "), expected, "{note}");
        }
    }

    #[test]
    fn a_marker_is_a_number_a_sign_or_a_few_letters() {
        for marker in [
            "1",
            "12",
            "[3]",
            "(4)",
            "*",
            "**",
            "****",
            "†",
            "a",
            "iv",
            "[iii]",
            "[nota 12]",
            "note 5",
            "¹",
            "1,2",
        ] {
            assert!(is_marker(marker), "{marker}");
        }
        for text in [
            "",
            " ",
            "[]",
            "kernel",
            "[note]",
            "see 1 below",
            "the last section 3",
            "→",
            "10 km long",
        ] {
            assert!(!is_marker(text), "{text}");
        }
    }

    #[test]
    fn a_reference_in_an_html_table_stays_a_link() {
        let table =
            "<table><tr><td colspan=\"2\">b<sup id=\"r2\"><a href=\"#n2\">2</a></sup></td></tr>\
                     <tr><td>1</td><td>2</td></tr></table>";
        let html = format!(
            "<p>a<sup id=\"r1\"><a href=\"#n1\">1</a></sup></p>{table}\
             <ol><li id=\"n1\">c</li><li id=\"n2\">d</li></ol>"
        );
        let (references, notes, _) = read(&html);
        assert_eq!(references, [("1".into(), 1)]);
        assert_eq!(notes, ["c"]);
        // Also after a table inside it.
        let (references, notes, _) = read(&format!(
            "<table><tr><th>{table}</th><th colspan=\"2\"><sup><a href=\"#n2\">2</a></sup></th></tr>\
             </table><p id=\"n2\">d</p>"
        ));
        assert!(references.is_empty() && notes.is_empty());
    }
}
