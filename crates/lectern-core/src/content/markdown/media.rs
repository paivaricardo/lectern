// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which file an image, a video or an audio stands for.

use std::collections::HashSet;

use super::balance::NOSCRIPT;
use super::clean::DOT;
use super::embeds::embed;
use super::links::{percent_decoded, Links};
use super::tree::{Content, Tree};

/// Where pages that load their images and frames late keep the real address;
/// `src` then holds a placeholder.
pub(in crate::content) const LAZY_SOURCES: &[&str] = &[
    "data-src",
    "data-lazy-src",
    "data-original",
    "data-original-src",
    "data-url",
];

/// The same, for `srcset`.
pub(in crate::content) const LAZY_SETS: &[&str] = &["data-srcset", "data-lazy-srcset"];

/// How many children of a `<picture>` are looked at. Each of its images looks
/// for the first one among them, so without a limit a small page takes minutes.
const MAX_SOURCES: usize = 64;

/// The largest side, in pixels, of an image that only counts a visit or
/// fills a space.
const DOT_SIDE: f64 = 2.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Picture {
    pub(super) src: String,
    pub(super) alt: String,
}

/// The image of the `<img>` at `at`: the largest among its own files and
/// those of the `<picture>` around it. None for a tracking pixel and for an
/// image without an address on the web.
pub(super) fn picture(tree: &Tree, at: usize, links: &Links<'_>) -> Option<Picture> {
    if is_pixel(tree, at) {
        return None;
    }
    // A placeholder never wins: the real address is asked for first.
    let mut best = LAZY_SOURCES
        .iter()
        .chain(&["src"])
        .filter_map(|name| tree.attribute(at, name))
        .find_map(|written| web_file(links, written))
        .map(|src| (src, Size::Density(1.0)));
    // The sources are the first image's alone. Reading them again for each
    // one would take minutes of a small page.
    let first_parts = |picture| tree.children(picture).take(MAX_SOURCES);
    let around = tree
        .parent(at)
        .filter(|&parent| tree.tag(parent) == "picture")
        .filter(|&picture| first_parts(picture).find(|&part| tree.tag(part) == "img") == Some(at));
    let sources = around
        .into_iter()
        .flat_map(first_parts)
        .filter(|&child| tree.tag(child) == "source");
    for element in std::iter::once(at).chain(sources) {
        for name in LAZY_SETS.iter().chain(&["srcset"]) {
            for (written, size) in candidates(tree.attribute(element, name).unwrap_or_default()) {
                let wins = best.as_ref().is_none_or(|(_, best)| size.is_over(*best));
                if wins {
                    if let Some(src) = web_file(links, written) {
                        best = Some((src, size));
                    }
                }
            }
        }
    }
    let (src, _) = best?;
    Some(Picture {
        src,
        alt: words(tree.attribute(at, "alt").unwrap_or_default()),
    })
}

/// What the page says of the image at `at`, for one that has no address on
/// the web.
pub(super) fn description(tree: &Tree, at: usize) -> Option<String> {
    let words = words(tree.attribute(at, "alt")?);
    (!words.is_empty() && !is_pixel(tree, at)).then_some(words)
}

/// The images that are the same as the one beside them. A page that loads
/// its images late has each of them twice: the one a script completes, and
/// the one in a `<noscript>` for browsers without scripts.
pub(super) fn copies(tree: &Tree, links: &Links<'_>) -> HashSet<usize> {
    let mut copies = HashSet::new();
    let mut last: Option<usize> = None;
    for at in 0..tree.len() {
        if let Content::Text(text) = tree.content(at) {
            if !text.trim().is_empty() {
                last = None;
            }
            continue;
        }
        if tree.tag(at) != "img" || tree.is_hidden(at) {
            continue;
        }
        let has_address = |at| picture(tree, at, links).is_some();
        if !has_address(at) && description(tree, at).is_none() {
            continue;
        }
        let is_fallback = |at| tree.attribute(at, NOSCRIPT).is_some();
        let pair = last.filter(|&last| is_fallback(last) != is_fallback(at));
        let Some(other) = pair else {
            last = Some(at);
            continue;
        };
        let (fallback, lazy) = if is_fallback(at) {
            (at, other)
        } else {
            (other, at)
        };
        // Only its `src`, which may be a placeholder: the other is the image.
        let knows_its_files = LAZY_SOURCES
            .iter()
            .chain(LAZY_SETS)
            .chain(&["srcset"])
            .any(|name| tree.attribute(lazy, name).is_some())
            || tree
                .parent(lazy)
                .is_some_and(|parent| tree.tag(parent) == "picture");
        let is_lazy_best = match (has_address(lazy), has_address(fallback)) {
            (true, true) => knows_its_files,
            (is_best, _) => is_best,
        };
        copies.insert(if is_lazy_best { fallback } else { lazy });
        last = None;
    }
    copies
}

/// A video or an audio, which the Markdown only links to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Clip {
    pub(super) src: String,
    pub(super) poster: Option<String>,
    /// The page's own words for it, or the name of its file or of its site.
    pub(super) label: String,
}

/// The clip of the `<video>`, `<audio>` or `<iframe>` at `at`.
pub(super) fn clip(tree: &Tree, at: usize, links: &Links<'_>) -> Option<Clip> {
    if tree.tag(at) == "iframe" {
        embedded_clip(tree, at, links)
    } else {
        own_clip(tree, at, links)
    }
}

/// The clip of a frame that is the player of a video site.
fn embedded_clip(tree: &Tree, at: usize, links: &Links<'_>) -> Option<Clip> {
    let embed = LAZY_SOURCES
        .iter()
        .chain(&["src"])
        .filter_map(|name| links.web(tree.attribute(at, name)?))
        .find_map(|address| embed(&address))?;
    Some(Clip {
        src: embed.page,
        poster: None,
        label: label(tree, at).unwrap_or_else(|| embed.site.to_owned()),
    })
}

/// The clip of a `<video>` or an `<audio>`, from its own address or from the
/// first of its sources that has one on the web.
fn own_clip(tree: &Tree, at: usize, links: &Links<'_>) -> Option<Clip> {
    let sources = tree
        .children(at)
        .filter(|&child| tree.tag(child) == "source");
    let src = std::iter::once(at)
        .chain(sources)
        .find_map(|element| links.web(tree.attribute(element, "src")?))?;
    let file = || {
        let name = src.path_segments().and_then(|mut path| path.next_back());
        let name = words(&percent_decoded(name.unwrap_or_default()));
        if name.is_empty() {
            src.as_str().to_owned()
        } else {
            name
        }
    };
    Some(Clip {
        label: label(tree, at).unwrap_or_else(file),
        poster: poster(tree, at, links),
        src: src.into(),
    })
}

/// What the page calls the element at `at`.
fn label(tree: &Tree, at: usize) -> Option<String> {
    ["title", "aria-label"]
        .iter()
        .filter_map(|name| tree.attribute(at, name))
        .map(words)
        .find(|label| !label.is_empty())
}

pub(super) fn poster(tree: &Tree, at: usize, links: &Links<'_>) -> Option<String> {
    web_file(links, tree.attribute(at, "poster")?).filter(|_| !is_pixel(tree, at))
}

/// Whether the image or the video at `at` is there only to count the visit.
pub(super) fn is_pixel(tree: &Tree, at: usize) -> bool {
    tree.attribute(at, "style") == Some(DOT)
        || ["width", "height"]
            .iter()
            .any(|side| tree.attribute(at, side).is_some_and(is_dot))
}

/// The address of a file, unless it is a template for a script to fill in,
/// such as `photo_{width}.jpg`.
fn web_file(links: &Links<'_>, written: &str) -> Option<String> {
    (!written.contains(['{', '}'])).then(|| links.web(written).map(String::from))?
}

/// The size a candidate of a `srcset` announces.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Size {
    Density(f64),
    Width(f64),
}

impl Size {
    /// A width says more than a density, which is relative to a size the
    /// page does not tell.
    fn is_over(self, other: Self) -> bool {
        match (self, other) {
            (Self::Width(a), Self::Width(b)) | (Self::Density(a), Self::Density(b)) => a > b,
            (Self::Width(_), Self::Density(_)) => true,
            (Self::Density(_), Self::Width(_)) => false,
        }
    }
}

/// The candidates of a `srcset`, each with its size. An address may hold
/// commas: only whitespace ends it, and the commas at its end.
fn candidates(srcset: &str) -> Vec<(&str, Size)> {
    let mut found = Vec::new();
    let mut rest = srcset;
    loop {
        rest = rest.trim_start_matches(|char: char| char.is_ascii_whitespace() || char == ',');
        if rest.is_empty() {
            return found;
        }
        let end = rest
            .find(|char: char| char.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let (written, after) = rest.split_at(end);
        let address = written.trim_end_matches(',');
        let descriptors = if address.len() < written.len() {
            rest = after;
            ""
        } else {
            let end = after.find(',').unwrap_or(after.len());
            rest = &after[end..];
            &after[..end]
        };
        let size = descriptors
            .split_ascii_whitespace()
            .find_map(|descriptor| {
                let number = |unit| descriptor.strip_suffix(unit)?.parse().ok();
                number('w')
                    .map(Size::Width)
                    .or_else(|| number('x').map(Size::Density))
            })
            .unwrap_or(Size::Density(1.0));
        found.push((address, size));
    }
}

/// Whether a `width` or a `height` (`1`, `1px`; not `1%`) is that of a dot.
pub(super) fn is_dot(side: &str) -> bool {
    let side = side.trim().to_ascii_lowercase();
    side.strip_suffix("px")
        .unwrap_or(&side)
        .trim_end()
        .parse::<f64>()
        .is_ok_and(|pixels| (0.0..=DOT_SIDE).contains(&pixels))
}

/// `text` with each run of whitespace as one space, and none around.
pub(super) fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use url::Url;

    fn at<T>(html: &str, tag: &str, read: impl Fn(&Tree, usize, &Links<'_>) -> T) -> T {
        let base = Url::parse("https://example.com/post/").unwrap();
        let tree = Tree::parse(html);
        let element = (0..tree.len()).find(|&at| tree.tag(at) == tag).unwrap();
        read(&tree, element, &Links { base: Some(&base) })
    }

    fn src(html: &str) -> Option<String> {
        at(html, "img", picture).map(|picture| picture.src)
    }

    #[test]
    fn srcset_gives_the_largest_image() {
        for (html, file) in [
            ("<img src=\"a.png\">", "a.png"),
            (
                "<img src=\"a.png\" srcset=\"b.png 320w, c.png 1280w, d.png 640w\">",
                "c.png",
            ),
            (
                "<img src=\"a.png\" srcset=\"b.png 2x, c.png 1.5x\">",
                "b.png",
            ),
            ("<img src=\"a.png\" srcset=\"b.png, c.png 1x\">", "a.png"),
            ("<img srcset=\"b.png, c.png 0.5x\">", "b.png"),
            (
                "<picture><source srcset=\"b.png 2x\"><img srcset=\"a.png 9w\"></picture>",
                "a.png",
            ),
            (
                "<img src=\"a.png\" srcset=\"w_80,h_80/b.png 80w,w_900,h_900/c.png 900w\">",
                "w_900,h_900/c.png",
            ),
            (
                "<picture><source srcset=\"b.webp 800w, c.webp 1600w\">\
                 <source srcset=\"d.jpg 1600w\"><img src=\"a.jpg\"></picture>",
                "c.webp",
            ),
            (
                "<picture><source srcset=\"b.webp\"><img src=\"a.jpg\"></picture>",
                "a.jpg",
            ),
            (
                "<picture><source data-srcset=\"b.webp\"><img></picture>",
                "b.webp",
            ),
        ] {
            let url = format!("https://example.com/post/{file}");
            assert_eq!(src(html), Some(url), "{html}");
        }
    }

    #[test]
    fn only_the_first_image_of_a_picture_has_its_sources() {
        let html = "<picture><source srcset=\"b.webp 800w\"><img src=\"a.jpg\">\
                    <img src=\"c.jpg\"></picture>";
        let base = Url::parse("https://example.com/").unwrap();
        let tree = Tree::parse(html);
        let files: Vec<String> = (0..tree.len())
            .filter(|&at| tree.tag(at) == "img")
            .filter_map(|at| picture(&tree, at, &Links { base: Some(&base) }))
            .map(|picture| picture.src)
            .collect();
        assert_eq!(
            files,
            ["https://example.com/b.webp", "https://example.com/c.jpg"]
        );
    }

    #[test]
    fn a_lazy_image_is_the_real_one() {
        for html in [
            "<img src=\"blank.gif\" data-src=\"a.png\">",
            "<img src=\"data:image/gif;base64,R0\" data-original=\"a.png\">",
            "<img src=\"blank.gif\" data-src=\"b_{width}.png\" data-lazy-src=\"a.png\">",
            "<img src=\"blank.gif\" data-srcset=\"b.png 100w, a.png 200w\">",
        ] {
            assert_eq!(
                src(html).as_deref(),
                Some("https://example.com/post/a.png"),
                "{html}"
            );
        }
    }

    #[test]
    fn every_name_of_a_late_address_is_known() {
        for name in LAZY_SOURCES {
            let html = format!("<img src=\"/wait.gif\" {name}=\"/a.jpg\">");
            assert_eq!(
                src(&html).as_deref(),
                Some("https://example.com/a.jpg"),
                "{name}"
            );
        }
        for name in LAZY_SETS {
            let html = format!("<img src=\"/wait.gif\" {name}=\"/a.jpg 2x\">");
            assert_eq!(
                src(&html).as_deref(),
                Some("https://example.com/a.jpg"),
                "{name}"
            );
        }
    }

    #[test]
    fn pixels_and_images_without_an_address_are_left_out() {
        for html in [
            "<img src=\"a.png\" width=\"1\" height=\"1\">",
            "<img src=\"a.png\" height=\"1px\">",
            "<img src=\"a.png\" width=\" 1 \">",
            "<img src=\"a.png\" width=\"0\">",
            "<img src=\"data:image/png;base64,AA\">",
            "<img src=\"\">",
            "<img alt=\"a\">",
            // Only a `<picture>` has sources.
            "<p><img alt=\"a\"><source srcset=\"b.png\"></p>",
        ] {
            assert_eq!(src(html), None, "{html}");
        }
        assert!(src("<img src=\"a.png\" width=\"100%\" height=\"auto\">").is_some());
    }

    #[test]
    fn the_description_of_an_image_is_one_line() {
        let html = "<img src=\"a.png\" alt=\" a\n  b \">";
        assert_eq!(at(html, "img", picture).unwrap().alt, "a b");
    }

    #[test]
    fn a_clip_is_named_by_the_page_or_by_its_file() {
        for (html, clip) in [
            (
                "<video src=\"a%20b.mp4\" poster=\"p.jpg\"></video>",
                ("a%20b.mp4", Some("p.jpg"), "a b.mp4"),
            ),
            (
                "<video title=\" The  bridge \"><source src=\"a.webm\"><source src=\"b.mp4\">\
                 </video>",
                ("a.webm", None, "The bridge"),
            ),
            (
                "<audio aria-label=\"The bridge\" src=\"blob:x\"><source src=\"a.mp3\"></audio>",
                ("a.mp3", None, "The bridge"),
            ),
        ] {
            let file = |name: &str| format!("https://example.com/post/{name}");
            let expected = Clip {
                src: file(clip.0),
                poster: clip.1.map(file),
                label: clip.2.into(),
            };
            let tag = if html.starts_with("<video") {
                "video"
            } else {
                "audio"
            };
            assert_eq!(at(html, tag, super::clip), Some(expected), "{html}");
        }
        assert_eq!(at("<video><p>a</p></video>", "video", super::clip), None);
    }
}
