// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The buttons of a page. One that stands alone, or only beside others, is a
//! control: "Share", "Copy". One in a heading, in a link or in the middle of
//! a sentence is part of the text, and so is one that holds more than a
//! label. A button that holds an image in a figure is the figure's picture, as
//! in the galleries that open it larger; icons in any other button are only
//! controls.

use std::collections::HashSet;

use super::formulas::{MATH, MATHJAX, MATHJAX_DRAWN, MATHJAX_MATH, TEX};
use super::tree::{Content, Tree};

/// The longest label of a control. What is longer is something to read.
const LABEL_CHARS: usize = 60;

/// The buttons that are only controls.
pub(super) fn controls(tree: &Tree) -> HashSet<usize> {
    let mut controls = HashSet::new();
    // The buttons of the line being read, and whether it has words of its own.
    let mut line: Vec<usize> = Vec::new();
    let mut has_words = false;
    // Where the blocks around end, innermost last, and the title or the link.
    let mut blocks: Vec<usize> = Vec::new();
    let mut title = 0;
    // Where the figure around ends, or 0.
    let mut figure = 0;
    let mut at = 0;
    while at <= tree.len() {
        let mut is_edge = at == tree.len();
        while blocks.last().is_some_and(|end| *end <= at) {
            blocks.pop();
            is_edge = true;
        }
        let tag = if at < tree.len() { tree.tag(at) } else { "" };
        if !tag.is_empty() && !is_inline(tag) {
            blocks.push(tree.end(at));
            is_edge = true;
        }
        if is_edge {
            if !has_words {
                controls.extend(line.iter().copied());
            }
            line.clear();
            has_words = false;
        }
        if at == tree.len() {
            break;
        }
        if is_title(tag) {
            title = title.max(tree.end(at));
        }
        if tag == "figure" {
            figure = figure.max(tree.end(at));
        }
        if tag == "button" {
            let is_picture = at < figure && holds_image(tree, at);
            if at >= title && !holds_text(tree, at) && !is_picture {
                line.push(at);
            }
            at = tree.end(at);
            continue;
        }
        if let Content::Text(text) = tree.content(at) {
            has_words |= text.chars().any(char::is_alphanumeric);
        }
        at = if tree.is_hidden(at) {
            tree.end(at)
        } else {
            at + 1
        };
    }
    controls
}

/// Whether the button holds an image: a `<picture>` shows only the `<img>`
/// in it.
fn holds_image(tree: &Tree, button: usize) -> bool {
    (button..tree.end(button)).any(|at| tree.tag(at) == "img")
}

/// Whether the button holds more than the label of a control does.
fn holds_text(tree: &Tree, button: usize) -> bool {
    (button..tree.end(button)).any(|at| {
        matches!(
            tree.tag(at),
            "blockquote"
                | "figure"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "ol"
                | "p"
                | "pre"
                | "table"
                | "ul"
        )
    }) || tree
        .texts(button)
        .flat_map(str::chars)
        .filter(|char| !char.is_whitespace())
        .nth(LABEL_CHARS)
        .is_some()
}

/// The elements whose text names something, whatever it is in.
fn is_title(tag: &str) -> bool {
    matches!(
        tag,
        "a" | "caption"
            | "dt"
            | "figcaption"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "legend"
            | "summary"
            | "th"
    )
}

fn is_inline(tag: &str) -> bool {
    matches!(
        tag,
        "a" | "b"
            | "button"
            | "code"
            | "del"
            | "dfn"
            | "em"
            | "i"
            | "img"
            | "kbd"
            | "picture"
            | "q"
            | "s"
            | "samp"
            | "source"
            | "span"
            | "strike"
            | "strong"
            | "sub"
            | "sup"
            | "tt"
            | "var"
            | "rp"
            | "rt"
            | "ruby"
            | "wbr"
            | MATH
            | MATHJAX
            | MATHJAX_DRAWN
            | MATHJAX_MATH
            | TEX
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(html: &str) -> Vec<String> {
        let tree = Tree::parse(html);
        let mut controls: Vec<usize> = controls(&tree).into_iter().collect();
        controls.sort_unstable();
        controls.into_iter().map(|at| tree.text(at)).collect()
    }

    #[test]
    fn a_button_alone_is_a_control() {
        for html in [
            "<p>a</p><button>b</button><p>c</p>",
            "<div><button>b</button></div>",
            "<div>a</div><button>b</button>",
            "<div><button>b</button><div>a</div></div>",
            "<div><span><button><b>b</b></button></span> | </div>",
            "<p>a</p><pre>c</pre><button>b</button>",
            "<p><span hidden>Copied!</span><button>b</button></p>",
            "<ul><li><button>b</button></li></ul>",
        ] {
            assert_eq!(read(html), ["b"], "{html}");
        }
        assert_eq!(
            read("<div><button>a</button> <button>b</button></div>"),
            ["a", "b"]
        );
        // The indentation of the page is no part of the label.
        let spaces = " ".repeat(100);
        assert_eq!(read(&format!("<button>{spaces}b</button>")).len(), 1);
    }

    #[test]
    fn a_button_with_an_image_in_a_figure_is_the_picture() {
        for html in [
            "<figure><button><img src=\"a.png\"></button><figcaption>c</figcaption></figure>",
            "<figure><div><button><picture><img src=\"a.png\"></picture></button></div></figure>",
            "<figure><button>b<img src=\"a.png\"></button></figure>",
        ] {
            assert!(read(html).is_empty(), "{html}");
        }
        // The figure of which one ended, and the one that holds the button.
        assert!(read(
            "<figure><figure><img src=\"a.png\"></figure><button><img src=\"b.png\"></button></figure>"
        )
        .is_empty());
        // A picture without an image shows nothing.
        assert_eq!(
            read("<figure><button><picture><source srcset=\"a.png\"></picture></button></figure>")
                .len(),
            1
        );
        // The figure ended: the icon of a button is only an icon.
        for html in [
            "<figure><img src=\"a.png\"></figure><button><img src=\"b.png\"></button>",
            "<div><button><img src=\"b.png\"></button></div>",
            "<figure><button>b</button></figure>",
        ] {
            assert_eq!(read(html).len(), 1, "{html}");
        }
    }

    #[test]
    fn a_button_with_something_to_read_is_text() {
        let long = format!("<button>{}</button>", "word ".repeat(20));
        for html in [
            "<h2><button>b</button></h2>",
            "<h2><span><button>b</button></span></h2>",
            "<summary><button>b</button></summary>",
            "<dl><dt><button>b</button></dt></dl>",
            "<dl><dt><a name=\"c\"></a><button>b</button></dt></dl>",
            "<table><tr><th><button>b</button></th></tr></table>",
            "<a href=\"/c\"><button>b</button></a>",
            "<p>a <button>b</button></p>",
            "<p><button>b</button> <b>a</b></p>",
            "<button><h3>b</h3></button>",
            "<button>b<p>c</p></button>",
            &long,
        ] {
            assert!(read(html).is_empty(), "{html}");
        }
    }
}
