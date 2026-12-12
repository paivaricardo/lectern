// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sanitizer: ammonia, with the tags and the attributes the rest of the
//! conversion reads and nothing else.
//!
//! An element left out of [`TAGS`] goes and its content stays; one in
//! [`DROPPED_WITH_CONTENT`] goes whole. The lazy images' `data-` attributes
//! and `srcset`'s candidates pass as plain text: no address reaches the
//! Markdown without going through [`super::links::Links`].

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use super::balance::{ENDS, NOSCRIPT};
use super::formulas::{DISPLAY, MATH, MATHJAX, MATHJAX_DRAWN, MATHJAX_MATH, SCRIPT, TEX};
use super::media::{is_dot, LAZY_SETS, LAZY_SOURCES};

/// What is left of an inline style: whether it hides the element, and
/// whether it makes it no larger than a dot.
pub(super) const HIDDEN: &str = "hidden";
pub(super) const DOT: &str = "dot";

pub(super) const TAGS: &[&str] = &[
    // Inline.
    "a",
    "audio",
    "b",
    "br",
    "button",
    "code",
    "del",
    "dfn",
    "em",
    "i",
    "iframe",
    "img",
    "kbd",
    "picture",
    "q",
    "s",
    "samp",
    "source",
    "span",
    "strike",
    "strong",
    "sub",
    "sup",
    "tt",
    "var",
    "video",
    "rp",
    "rt",
    "ruby",
    "wbr",
    // Formulas.
    MATH,
    MATHJAX,
    MATHJAX_DRAWN,
    MATHJAX_MATH,
    TEX,
    // Blocks.
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "legend",
    "li",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "search",
    "section",
    "summary",
    "ul",
    // Tables.
    "caption",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
];

/// What no article shows as text: code, and the controls of a form, but for
/// buttons, which have rules of their own.
const DROPPED_WITH_CONTENT: &[&str] = &[
    "datalist", "embed", "input", "meter", "noembed", "noframes", "noscript", "progress", "script",
    "select", "style", "svg", "template", "textarea", "title",
];

/// The clean HTML of `html`: no script, style, form control, event handler,
/// comment or address with a scheme other than the web's and `mailto`. Of a
/// frame only the element stays, with its address and name, for `embeds` to
/// tell whether it is a video; none is ever written.
pub(super) fn clean(html: &str) -> String {
    let mut images: HashSet<&str> = ["alt", "height", NOSCRIPT, "src", "srcset", "width"].into();
    images.extend(LAZY_SOURCES);
    images.extend(LAZY_SETS);
    let media = HashSet::from(["aria-label", "height", "poster", "src", "title", "width"]);
    let mut frames: HashSet<&str> = ["aria-label", "src", "title"].into();
    frames.extend(LAZY_SOURCES);
    let cells = HashSet::from(["colspan", "rowspan"]);
    let attributes = HashMap::from([
        ("a", HashSet::from(["href", "name"])),
        ("audio", media.clone()),
        ("iframe", frames),
        ("img", images.clone()),
        (MATH, HashSet::from([DISPLAY, SCRIPT])),
        ("li", HashSet::from(["value"])),
        ("ol", HashSet::from(["start"])),
        ("source", images),
        ("td", cells.clone()),
        ("th", cells),
        ("video", media),
        ("wbr", HashSet::from([ENDS])),
    ]);
    ammonia::Builder::empty()
        .tags(TAGS.iter().copied().collect())
        .clean_content_tags(DROPPED_WITH_CONTENT.iter().copied().collect())
        .tag_attributes(attributes)
        .generic_attributes(HashSet::from([
            "class",
            "data-lang",
            "data-language",
            "hidden",
            "id",
            "role",
            "style",
        ]))
        .url_schemes(HashSet::from(["http", "https", "mailto"]))
        .link_rel(None)
        .attribute_filter(|_, attribute, value| keep(attribute, value))
        .clean(html)
        .to_string()
}

/// Of a `style`, only what [`HIDDEN`] and [`DOT`] say.
fn keep<'v>(attribute: &str, value: &'v str) -> Option<Cow<'v, str>> {
    if attribute != "style" {
        return Some(value.into());
    }
    let [mut is_gone, mut is_invisible, mut is_narrow, mut is_low, mut grows] = [false; 5];
    for declaration in value.split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let value = value.trim().to_ascii_lowercase();
        let value = value.trim_end_matches("!important").trim_end();
        match property.trim().to_ascii_lowercase().as_str() {
            "display" => is_gone = value == "none",
            "visibility" => is_invisible = value == "hidden",
            "width" => is_narrow = is_dot(value),
            "height" => is_low = is_dot(value),
            // How some pages let an image fill its frame: no size of its
            // own, and a least one.
            "min-width" | "min-height" => grows = true,
            _ => {}
        }
    }
    if is_gone || is_invisible {
        Some(HIDDEN.into())
    } else if is_narrow && is_low && !grows {
        Some(DOT.into())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn scripts_and_handlers_go_and_text_stays() {
        assert_eq!(
            clean(
                "<p onclick=\"x()\">a<script>b</script><style>c</style></p>\
                 <custom-tag>e</custom-tag><!-- f -->"
            ),
            "<p>a</p>e"
        );
        assert_eq!(
            clean(
                "<iframe src=\"https://example.com\" srcdoc=\"<script>a</script>\" \
                 onload=\"b()\" title=\"c\"></iframe>"
            ),
            "<iframe src=\"https://example.com\" title=\"c\"></iframe>"
        );
    }

    #[test]
    fn form_controls_go_with_their_text() {
        assert_eq!(
            clean(
                "<form action=\"/\"><label>a</label><input value=\"b\">\
                 <select><option>c</option></select><textarea>d</textarea></form>"
            ),
            "<form>a</form>"
        );
    }

    #[test]
    fn addresses_keep_only_the_schemes_of_the_web_and_of_mail() {
        for (html, cleaned) in [
            (
                "<a href=\"https://example.com/\">a</a>",
                "<a href=\"https://example.com/\">a</a>",
            ),
            ("<a href=\"/b\">a</a>", "<a href=\"/b\">a</a>"),
            (
                "<a href=\"mailto:a@example.com\">a</a>",
                "<a href=\"mailto:a@example.com\">a</a>",
            ),
            ("<a href=\"javascript:b()\">a</a>", "<a>a</a>"),
            ("<a href=\" JavaScript&colon;b()\">a</a>", "<a>a</a>"),
            ("<a href=\"data:text/html,b\">a</a>", "<a>a</a>"),
            ("<img src=\"data:image/gif;base64,R0\">", "<img>"),
        ] {
            assert_eq!(clean(html), cleaned, "{html}");
        }
    }

    #[test]
    fn of_a_style_only_what_it_hides_is_left() {
        assert_eq!(
            clean(
                "<p style=\"color: red\">a</p><p style=\"Display : None\">b</p>\
                 <p hidden>c</p><img style=\"width:1px; height:0\">"
            ),
            "<p>a</p><p style=\"hidden\">b</p><p hidden=\"\">c</p><img style=\"dot\">"
        );
    }
}
