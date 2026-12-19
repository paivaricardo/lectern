// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The attributes that the rest of the work reads, and no others.
//!
//! A tag may have hundreds of attributes, each different, and under the 4 KiB
//! after which `balance` cuts them. `dom_smoothie` joins the attributes of the
//! `<div>` and `<section>` that it unwraps into the one inside, again for each
//! level, so 250 nested `<div>` of 810 attributes took 282 s. What it and the
//! conversion to Markdown read is short, and is the same for every element.
//!
//! Of `dom_smoothie`: `class` and `id` (weights of the candidates), `style`,
//! `hidden` and `aria-hidden` (what is not shown), `role`,
//! `summary` and `datatable` (tables), `itemprop` and `rel` (the author),
//! `aria-modal` (dialogs), `href`, `src` and `srcset` (links and images made
//! absolute), and the `content` and `property` of the `<meta>` tags that
//! `extract` writes for what the page said of itself.
//!
//! Of the conversion, what its sanitizer (`markdown/clean.rs`) allows, which
//! is all that the later steps read: a link's `name`, the size, label, title
//! and poster of a video or an audio, the title and label of a frame, the
//! `colspan` and `rowspan` of a cell, the `start` of a list and the `value` of
//! an item, the language of code, and the marks that `balance` writes. The
//! addresses of lazy images are the constants of `media.rs`. What the
//! conversion reads of an image, which keeps every attribute, is not here.
//!
//! An image and a `<picture>` keep every attribute: `dom_smoothie` looks in all
//! of them, by their values, for the address of a lazy image, whatever the name
//! of the attribute is. They are not joined, and the attributes of one tag are
//! at most 4 KiB. It looks in those of a `<figure>` too, but for each one that
//! may be an address it goes through all that the figure holds, and 97 of them,
//! one in another, with 505 such attributes each, took 48 s. The first one is
//! the only one that it uses, so it is the only one that stays ([`of_figure`]).

use std::sync::LazyLock;

use super::super::markdown::balance::{ENDS, NOSCRIPT};
use super::super::markdown::formulas::{DISPLAY, SCRIPT};
use super::super::markdown::media::{LAZY_SETS, LAZY_SOURCES};

/// The elements that lose the attributes that nobody reads.
pub(super) const ELEMENTS: &str = ":not(img):not(picture):not(figure)";

/// The endings that tell `dom_smoothie` that an attribute is the address of an
/// image, anywhere in it.
const IMAGES: &[&str] = &[".jpg", ".jpeg", ".png", ".webp", ".avif", ".gif"];

/// The names of the attributes of a `<figure>` that stay, of `attributes`, its
/// names and values: those of [`KEPT`], and the first one that may be the
/// address of its image. The others that may be are gone, but for what names or
/// hides the figure.
pub(super) fn of_figure<'a>(
    attributes: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<&'a str> {
    let mut has_image = false;
    attributes
        .into_iter()
        .filter(|(name, value)| {
            let value = value.to_ascii_lowercase();
            // `dom_smoothie` does not look in these three.
            if matches!(*name, "src" | "srcset" | "alt")
                || !IMAGES.iter().any(|ending| value.contains(ending))
            {
                return KEPT.contains(name);
            }
            let is_first = !std::mem::replace(&mut has_image, true);
            is_first || matches!(*name, "class" | "id" | "style" | "hidden")
        })
        .map(|(name, _)| name)
        .collect()
}

/// The attributes that stay.
pub(super) static KEPT: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let mut kept = vec![
        // dom_smoothie.
        "class",
        "id",
        "style",
        "hidden",
        "aria-hidden",
        "role",
        "summary",
        "datatable",
        "itemprop",
        "aria-modal",
        "href",
        "src",
        "srcset",
        "content",
        "property",
        "name",
        "rel",
        // The conversion.
        "width",
        "height",
        "title",
        "aria-label",
        "poster",
        "colspan",
        "rowspan",
        "start",
        "value",
        "data-lang",
        "data-language",
        DISPLAY,
        SCRIPT,
        NOSCRIPT,
        ENDS,
    ];
    kept.extend(LAZY_SOURCES);
    kept.extend(LAZY_SETS);
    kept
});
