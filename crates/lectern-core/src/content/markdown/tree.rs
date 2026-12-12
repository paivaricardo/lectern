// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The clean HTML as a list of nodes in document order, each knowing where
//! its subtree ends: what comes after it is read in plain loops, however
//! deep the page is.

use std::borrow::Cow;
use std::collections::HashSet;

use super::balance::{split_attributes, Token, Tokens, VOID};
use super::clean::{HIDDEN, TAGS};

pub(super) struct Tree {
    nodes: Vec<Node>,
}

pub(super) struct Node {
    pub(super) content: Content,
    /// The node around this one; the first node is its own.
    parent: usize,
    /// The node after this one's subtree.
    end: usize,
}

/// Kept small: a page of 4 MiB can have two million nodes.
pub(super) enum Content {
    Text(Box<str>),
    Element {
        tag: &'static str,
        attributes: Box<[(Box<str>, Box<str>)]>,
    },
}

impl Tree {
    /// Reads what ammonia wrote, which is strict: every element that is not
    /// void has its end tag, and only five characters are escaped.
    pub(super) fn parse(html: &str) -> Self {
        let tags: HashSet<&str> = TAGS.iter().copied().collect();
        // Each node but the first comes after a tag, or is the first text.
        let mut nodes = Vec::with_capacity(2 + html.matches('<').count());
        nodes.push(Node {
            content: Content::Element {
                tag: "body",
                attributes: Box::default(),
            },
            parent: 0,
            end: 0,
        });
        let mut open = vec![0];
        let mut tokens = Tokens::new(html);
        while let Some(token) = tokens.next_token() {
            let at = nodes.len();
            let content = match token {
                Token::Text(text) => Content::Text(decoded(text).into()),
                Token::Start { name, attributes } => Content::Element {
                    tag: tags.get(&*name).copied().unwrap_or("div"),
                    attributes: split_attributes(attributes)
                        .map(|attribute| attribute.split_once('=').unwrap_or((attribute, "")))
                        .map(|(name, value)| (name.into(), decoded(value.trim_matches('"')).into()))
                        .collect(),
                },
                // Ammonia writes as many as it opens; the page itself stays open
                // whatever comes.
                Token::End(_) if open.len() > 1 => {
                    if let Some(closed) = open.pop() {
                        nodes[closed].end = at;
                    }
                    continue;
                }
                Token::End(_) | Token::Comment => continue,
            };
            let parent = open.last().copied().unwrap_or(0);
            if matches!(content, Content::Element { tag, .. } if !VOID.contains(&tag)) {
                open.push(at);
            }
            nodes.push(Node {
                content,
                parent,
                end: at + 1,
            });
        }
        let end = nodes.len();
        for at in open {
            nodes[at].end = end;
        }
        Self { nodes }
    }

    pub(super) fn len(&self) -> usize {
        self.nodes.len()
    }

    pub(super) fn content(&self, at: usize) -> &Content {
        &self.nodes[at].content
    }

    /// The node after the subtree of the node `at`.
    pub(super) fn end(&self, at: usize) -> usize {
        self.nodes[at].end
    }

    /// Whether the node `at` is `around` or inside it.
    pub(super) fn is_within(&self, at: usize, around: usize) -> bool {
        (around..self.nodes[around].end).contains(&at)
    }

    /// The tag of the element `at`, or nothing for a text.
    pub(super) fn tag(&self, at: usize) -> &str {
        match &self.nodes[at].content {
            Content::Text(_) => "",
            Content::Element { tag, .. } => tag,
        }
    }

    pub(super) fn attribute(&self, at: usize, name: &str) -> Option<&str> {
        match &self.nodes[at].content {
            Content::Text(_) => None,
            Content::Element { attributes, .. } => attributes
                .iter()
                .find(|(attribute, _)| **attribute == *name)
                .map(|(_, value)| &**value),
        }
    }

    pub(super) fn parent(&self, at: usize) -> Option<usize> {
        let parent = self.nodes[at].parent;
        (parent != at).then_some(parent)
    }

    /// The elements around the node `at`, innermost first.
    pub(super) fn ancestors(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parent(at), |&around| self.parent(around))
    }

    pub(super) fn children(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.nodes[at].end;
        let first = (at + 1 < end).then_some(at + 1);
        std::iter::successors(first, move |&child| {
            Some(self.nodes[child].end).filter(|&next| next < end)
        })
    }

    /// The node before `at` among those with the same parent, but for blank
    /// texts.
    pub(super) fn before(&self, mut at: usize) -> Option<usize> {
        let parent = self.parent(at)?;
        loop {
            let last = at.checked_sub(1).filter(|&last| last != parent)?;
            at = std::iter::once(last)
                .chain(self.ancestors(last))
                .find(|&node| self.parent(node) == Some(parent))?;
            if !self.is_blank(at) {
                return Some(at);
            }
        }
    }

    /// The same, after `at`.
    pub(super) fn after(&self, at: usize) -> Option<usize> {
        let end = self.end(self.parent(at)?);
        let mut next = self.end(at);
        while next < end && self.is_blank(next) {
            next += 1;
        }
        (next < end).then_some(next)
    }

    pub(super) fn is_blank(&self, at: usize) -> bool {
        matches!(self.content(at), Content::Text(text) if text.trim().is_empty())
    }

    /// Whether the element `at` has one of `names` among its classes.
    pub(super) fn has_class(&self, at: usize, names: &[&str]) -> bool {
        self.attribute(at, "class").is_some_and(|classes| {
            classes
                .split_ascii_whitespace()
                .any(|class| names.contains(&class))
        })
    }

    /// The text inside the node `at`, as written.
    pub(super) fn text(&self, at: usize) -> String {
        self.texts(at).collect()
    }

    pub(super) fn texts(&self, at: usize) -> impl Iterator<Item = &str> {
        self.nodes[at..self.nodes[at].end]
            .iter()
            .filter_map(|node| match &node.content {
                Content::Text(text) => Some(&**text),
                Content::Element { .. } => None,
            })
    }

    /// Whether the page itself hides the element.
    pub(super) fn is_hidden(&self, at: usize) -> bool {
        self.attribute(at, "style") == Some(HIDDEN)
            || self
                .attribute(at, "hidden")
                .is_some_and(|value| !value.eq_ignore_ascii_case("until-found"))
    }
}

/// `html` without the escapes of ammonia.
fn decoded(html: &str) -> Cow<'_, str> {
    let Some(first) = html.find('&') else {
        return html.into();
    };
    let mut text = String::with_capacity(html.len());
    text.push_str(&html[..first]);
    let mut rest = &html[first..];
    while let Some(after) = rest.strip_prefix('&') {
        let (char, after) = [
            ("amp;", '&'),
            ("lt;", '<'),
            ("gt;", '>'),
            ("quot;", '"'),
            ("nbsp;", '\u{a0}'),
        ]
        .into_iter()
        .find_map(|(name, char)| Some((char, after.strip_prefix(name)?)))
        .unwrap_or(('&', after));
        text.push(char);
        let end = after.find('&').unwrap_or(after.len());
        text.push_str(&after[..end]);
        rest = &after[end..];
    }
    text.into()
}

#[cfg(test)]
mod tests {
    use super::{Content, Tree};

    fn tree(html: &str) -> Tree {
        Tree::parse(html)
    }

    fn find(tree: &Tree, tag: &str) -> usize {
        (0..tree.len()).find(|&at| tree.tag(at) == tag).unwrap()
    }

    #[test]
    fn nodes_come_in_document_order_with_their_ends() {
        let tree = tree("<div id=\"a\"><p>b<b>c</b></p>d</div><p>e</p>");
        let div = find(&tree, "div");
        let children: Vec<&str> = tree
            .children(div)
            .map(|at| match tree.content(at) {
                Content::Text(text) => &**text,
                Content::Element { tag, .. } => tag,
            })
            .collect();
        assert_eq!(children, ["p", "d"]);
        assert_eq!(tree.text(div), "bcd");
        assert_eq!(tree.attribute(div, "id"), Some("a"));
        assert_eq!(tree.tag(tree.end(div)), "p");

        let bold = find(&tree, "b");
        assert!(tree.is_within(bold, div));
        assert!(!tree.is_within(tree.end(div), div));
        let around: Vec<&str> = tree.ancestors(bold).map(|at| tree.tag(at)).collect();
        assert_eq!(around, ["p", "div", "body"]);
    }

    #[test]
    fn siblings_are_found_past_blank_text() {
        let tree = tree("<p><b>a<i>b</i></b> <s>c</s> d</p><p><u>e</u></p>");
        let struck = find(&tree, "s");
        assert_eq!(tree.before(struck), Some(find(&tree, "b")));
        assert_eq!(tree.before(find(&tree, "b")), None);
        assert_eq!(tree.after(find(&tree, "b")), Some(struck));
        let last = tree.after(struck).unwrap();
        assert_eq!(tree.text(last), " d");
        assert_eq!(tree.after(last), None);
        assert_eq!(tree.before(0), None);
        assert_eq!(tree.after(find(&tree, "i")), None);
    }

    #[test]
    fn only_the_escapes_of_ammonia_are_read() {
        let tree = tree(
            "&amp;lt; &lt;b&gt;&nbsp;\"&quot;&copy&<img alt=\"&quot;a&amp;b&quot;\" src=\"\">a<br>b",
        );
        assert_eq!(tree.text(0), "&lt; <b>\u{a0}\"\"&copy&ab");
        let image = find(&tree, "img");
        assert_eq!(tree.attribute(image, "alt"), Some("\"a&b\""));
        assert_eq!(tree.attribute(image, "src"), Some(""));
        assert_eq!(tree.attribute(image, "title"), None);
        // Void elements hold nothing.
        assert_eq!(tree.parent(find(&tree, "br")), Some(0));
    }

    #[test]
    fn the_page_holds_everything() {
        let tree = tree("</p>a</p>b");
        assert_eq!(tree.text(0), "ab");
        assert_eq!(tree.parent(tree.len() - 1), Some(0));
    }

    #[test]
    fn a_deep_page_is_read_without_recursion() {
        let deep = 100_000;
        let html = format!("{}a{}", "<span>".repeat(deep), "</span>".repeat(deep));
        let tree = tree(&html);
        assert!(tree.len() > deep);
        assert_eq!(tree.text(0), "a");
    }
}
