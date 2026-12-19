// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The formulas of the clean page: which of the copies a page has of each
//! one to read, and whether its TeX can go into the Markdown.

use std::collections::HashSet;

use super::tree::Tree;

/// The element that `balance` leaves for a formula: its text is the plain
/// one, after a [`TEX`] with the TeX, if there is any.
pub(super) const MATH: &str = "x-math";
pub(super) const TEX: &str = "x-tex";
/// On a formula that is a block by itself.
pub(in crate::content) const DISPLAY: &str = "data-display";
/// On one that came from the `<script>` `MathJax` draws from.
pub(in crate::content) const SCRIPT: &str = "data-script";

/// The elements of `MathJax` 3: the formula, the drawn copy, and the one for
/// screen readers, which is the `<math>`.
pub(super) const MATHJAX: &str = "mjx-container";
pub(super) const MATHJAX_DRAWN: &str = "mjx-math";
pub(super) const MATHJAX_MATH: &str = "mjx-assistive-mml";

/// The longest TeX to keep, in bytes. Formulas of whole pages have some
/// thousands.
const MAX_TEX: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Formula {
    /// Ready to go between dollar signs.
    pub(super) tex: Option<String>,
    pub(super) plain: String,
    pub(super) is_display: bool,
}

/// The formula of the [`MATH`] at `at`.
pub(super) fn formula(tree: &Tree, at: usize) -> Formula {
    let source = tree.children(at).find(|&child| tree.tag(child) == TEX);
    let written = source.map_or_default(|source| tree.text(source));
    let plain: String = tree
        .children(at)
        .filter(|&child| Some(child) != source)
        .map(|child| tree.text(child))
        .collect();
    let frames = ["MathJax_Display", "katex-display", "mwe-math-element-block"];
    Formula {
        tex: portable(&written),
        plain: if plain.trim().is_empty() {
            written
        } else {
            plain
        },
        // These frames are right around it. Looking further out would only take
        // time, for each formula of the page.
        is_display: tree.attribute(at, DISPLAY).is_some()
            || tree
                .ancestors(at)
                .take(4)
                .any(|around| tree.has_class(around, &frames)),
    }
}

/// `tex` on one line, if a Markdown parser reads it back between dollar
/// signs. It ends the formula at the first `$`, wants the braces to match,
/// and a blank line ends everything.
fn portable(tex: &str) -> Option<String> {
    let tex = tex.trim();
    if tex.len() > MAX_TEX {
        return None;
    }
    let mut line = String::with_capacity(tex.len());
    for written in tex.replace("\r\n", "\n").split(['\n', '\r']) {
        if written.trim().is_empty() {
            return None;
        }
        // A comment goes up to the end of its line, which is no more.
        let code = without_comment(written).trim();
        if !code.is_empty() {
            line.push(' ');
        }
        line.extend(
            code.chars()
                .map(|char| if char.is_control() { ' ' } else { char }),
        );
    }
    let mut braces = 0_usize;
    let mut escaped = false;
    let mut portable = String::with_capacity(line.len());
    let mut chars = line.trim().chars().peekable();
    while let Some(char) = chars.next() {
        portable.push(char);
        match char {
            '$' => return None,
            _ if escaped => {}
            '{' => braces += 1,
            '}' => braces = braces.checked_sub(1)?,
            _ => {}
        }
        // To a reader that knows no formulas this would be a tag, or a link.
        // To TeX the space means nothing.
        let next = chars.peek();
        let is_tag = char == '<'
            && next.is_some_and(|next| next.is_ascii_alphabetic() || "/!?".contains(*next));
        if is_tag || (char == ']' && next == Some(&'(')) {
            portable.push(' ');
        }
        escaped = char == '\\' && !escaped;
    }
    (braces == 0 && !escaped && !portable.is_empty()).then_some(portable)
}

fn without_comment(line: &str) -> &str {
    let mut escaped = false;
    for (at, char) in line.char_indices() {
        if char == '%' && !escaped {
            return &line[..at];
        }
        escaped = char == '\\' && !escaped;
    }
    line
}

/// What `MathJax` 2 writes before the script of a formula, or around its
/// `<math>`.
const MATHJAX_CLASSES: &[&str] = &[
    "MJXc-display",
    "MathJax",
    "MathJax_CHTML",
    "MathJax_Display",
    "MathJax_Preview",
    "MathJax_SVG",
    "MathJax_SVG_Display",
];

/// Whether the element at `at` is where Wikipedia puts a formula. It is
/// hidden: the page shows the image after it.
pub(super) fn is_behind_its_image(tree: &Tree, at: usize) -> bool {
    tree.has_class(
        at,
        &[
            "mwe-math-mathml-a11y",
            "mwe-math-mathml-display",
            "mwe-math-mathml-inline",
        ],
    )
}

/// The other copies of the formulas: the one drawn in HTML, the image and the
/// preview.
pub(super) fn copies(tree: &Tree) -> HashSet<usize> {
    let mut copies = HashSet::new();
    let mut frames = HashSet::new();
    for at in (0..tree.len()).filter(|&at| tree.tag(at) == MATH) {
        if tree.attribute(at, SCRIPT).is_some() {
            // What was drawn comes before the script.
            let drawn = std::iter::successors(tree.before(at), |&before| tree.before(before));
            let drawn: Vec<usize> = drawn
                .take(2)
                .take_while(|&before| tree.has_class(before, MATHJAX_CLASSES))
                .collect();
            let has_text = |&before: &usize| !tree.text(before).trim().is_empty();
            if formula(tree, at).tex.is_some() || !drawn.iter().any(has_text) {
                copies.extend(drawn);
            } else {
                copies.insert(at);
            }
            continue;
        }
        for around in tree.ancestors(at).take(4) {
            let is_mathjax = tree.tag(around) == MATHJAX_MATH
                || tree.has_class(around, &["MJX_Assistive_MathML"]);
            let next = || tree.after(around);
            if tree.has_class(around, &["katex-mathml"]) && !tree.is_hidden(around) {
                copies.extend(next().filter(|&next| tree.has_class(next, &["katex-html"])));
            } else if is_behind_its_image(tree, around) {
                copies.extend(next().filter(|&next| {
                    let classes = [
                        "mwe-math-fallback-image-display",
                        "mwe-math-fallback-image-inline",
                    ];
                    tree.tag(next) == "img" && tree.has_class(next, &classes)
                }));
            } else if is_mathjax && !tree.is_hidden(around) {
                let frame = tree.parent(around).filter(|&frame| {
                    tree.tag(frame) == MATHJAX || tree.has_class(frame, MATHJAX_CLASSES)
                });
                if let Some(frame) = frame.filter(|&frame| frames.insert(frame)) {
                    copies.extend(tree.children(frame).filter(|&child| child != around));
                }
            }
        }
    }
    copies
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tex_goes_on_one_line() {
        for (tex, expected) in [
            (" x^2 ", "x^2"),
            (r"\frac{a}{b}", r"\frac{a}{b}"),
            (r"\{x\} \\ y", r"\{x\} \\ y"),
            ("a\n  b\r\nc\rd", "a b c d"),
            ("\n x\n", "x"),
            ("a\u{1}b", "a b"),
            ("a% why\n b", "a b"),
            ("a\n% why\nb", "a b"),
            ("% <![CDATA[\n x \n %]]>", "x"),
            (r"50\% x", r"50\% x"),
            (r"\\% a", r"\\"),
            // Not for a reader without formulas to take for tags and links.
            (r"a<b", r"a< b"),
            (r"a<1", r"a<1"),
            (r"</script>", r"< /script>"),
            (r"[a](b)", r"[a] (b)"),
        ] {
            assert_eq!(portable(tex).as_deref(), Some(expected), "{tex:?}");
        }
    }

    #[test]
    fn tex_that_would_be_read_as_something_else_stays_out() {
        let long = "x".repeat(MAX_TEX + 1);
        for tex in [
            "", " ", "%a", "a$b", r"a\$b", "a\n\nb", "a\n \nb", "a{b", "a}", "a}b{", r"a{b\}",
            r"a\", &long,
        ] {
            assert_eq!(portable(tex), None, "{tex:?}");
        }
    }
}
