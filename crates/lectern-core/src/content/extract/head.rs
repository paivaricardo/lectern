// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What `balance` leaves out of a page and the extraction still reads: its
//! `<title>` and its JSON-LD. They come from the page as it came, bounded.
//!
//! The JSON-LD is the part to distrust. `dom_smoothie` reads it with `gjson`,
//! which does not check what it is given: after `\u` it skips four bytes
//! whatever they are, and a letter with an accent among them makes a `String`
//! that is not UTF-8, which aborts the app. So a script goes on only if
//! `serde_json` reads it as JSON, which also refuses what nests more than 128
//! levels. And `<` in it is written `\u003c`: a `<!--<script>` in a string
//! would make the HTML parser swallow what comes after it.
//!
//! Each script that goes on is read by `dom_smoothie` against the title and
//! the headings of the page, so thousands of them take minutes: at most
//! [`MAX_JSON_LD`] do. Of 156 real pages the most had 6.

use std::borrow::Cow;
use std::iter;

use serde::de::IgnoredAny;

use super::super::markdown::balance::{attribute, Token, Tokens, RAW_TEXT};

/// The most that is read of the JSON-LD of a page, and of its title, in bytes.
/// Some sites repeat the whole article there: the longest has 41 KB in those
/// pages.
pub(super) const MAX_HEAD: usize = 256 * 1024;

/// The most scripts of JSON-LD that go on.
pub(super) const MAX_JSON_LD: usize = 16;

const JSON_LD: &str = "application/ld+json";

/// The head of `html`, as HTML for `dom_smoothie` to read ahead of the rest.
pub(super) struct Head {
    /// `<title>`, the first of the page that is not a drawing's.
    pub title: String,
    /// The `<script>` elements of JSON-LD that go on.
    pub json_ld: String,
}

impl Head {
    pub(super) fn of(html: &str) -> Self {
        let mut title = None;
        let mut json_ld = String::new();
        let mut scripts = 0;
        for (name, attributes, text) in starts(html) {
            if name == "title" && text.len() <= MAX_HEAD {
                title.get_or_insert(text);
            } else if name == "script"
                && scripts < MAX_JSON_LD
                && json_ld.len() + text.len() <= MAX_HEAD
                && attribute(attributes, "type")
                    .is_some_and(|kind| kind.trim().eq_ignore_ascii_case(JSON_LD))
                && serde_json::from_str::<IgnoredAny>(text).is_ok()
            {
                scripts += 1;
                json_ld.extend(["<script type=\"", JSON_LD, "\">"]);
                json_ld.push_str(&text.replace('<', "\\u003c"));
                json_ld.push_str("</script>");
            }
        }
        Self {
            title: title.unwrap_or_default().to_owned(),
            json_ld,
        }
    }
}

/// The elements of `html`, in order: the name, the attributes, and the text of
/// those whose content is raw text. The `<title>` of a drawing is not the
/// page's.
fn starts(html: &str) -> impl Iterator<Item = (Cow<'_, str>, &str, &str)> {
    let mut tokens = Tokens::new(html);
    let mut drawings = 0_usize;
    iter::from_fn(move || loop {
        match tokens.next_token()? {
            Token::Start { name, attributes } => {
                if name == "svg" && !attributes.trim_end().ends_with('/') {
                    drawings += 1;
                }
                if name == "title" && drawings > 0 {
                    continue;
                }
                let text = if RAW_TEXT.contains(&&*name) {
                    tokens.skip_raw_text(&name)
                } else {
                    ""
                };
                return Some((name, attributes, text));
            }
            Token::End(name) if name == "svg" => drawings = drawings.saturating_sub(1),
            _ => {}
        }
    })
}
