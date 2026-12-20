// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The document around the body of an article: its `lang` and `dir`, its title
//! and the head that the reader shows over the text.
//!
//! Nothing here is a sentence of ours. The words of the head (the site, the
//! author, the date, the time it takes to read, the tags) are written by the
//! interface, which owns every sentence the person reads, and are put in the
//! page as text, escaped like any other. What the core writes is only the
//! structure around them.
//!
//! There is no `<style>`, no `style=` and no `<script>` in it: the shell puts
//! the look in a sheet of its own (`adoptedStyleSheets`), and the CSP of the
//! article does not allow an inline style.

use super::body::{self, Tools};
use super::markup;
use super::Header;
use crate::library::types::{Content, Item, TextDirection};

/// The most characters that a word of the head may have.
const MAX_WORD: usize = 1_000;

/// The most tags that the head shows.
const MAX_TAGS: usize = 32;

/// The document of an article.
pub(super) struct Document {
    pub html: String,
    pub language: Option<String>,
    pub direction: TextDirection,
}

/// The whole document of `item`, from its text `content`.
pub(super) fn build(
    item: &Item,
    content: &Content,
    header: &Header,
    tools: &Tools<'_>,
) -> Document {
    let direction = content.direction.unwrap_or(TextDirection::LeftToRight);
    let language = content.language.as_deref().and_then(subtag);
    let body = body::body(&content.markdown, tools, content.direction.is_none());

    let mut html = String::with_capacity(body.html.len() + body.notes.len() + 2_048);
    html.push_str("<!doctype html>\n<html");
    if let Some(language) = &language {
        html.push_str(" lang=\"");
        html.push_str(language);
        html.push('"');
    }
    html.push_str(match direction {
        TextDirection::LeftToRight => " dir=\"ltr\"",
        TextDirection::RightToLeft => " dir=\"rtl\"",
    });
    html.push_str(">\n<head>\n<meta charset=\"utf-8\">\n<title>");
    let title = item.title.as_deref().map_or_else(String::new, clip);
    markup::escape_text(&mut html, &single_line(&title));
    html.push_str("</title>\n</head>\n<body>\n<article class=\"reader\">\n");
    head(&mut html, &title, header);
    html.push_str("<div class=\"reader-body\">\n");
    html.push_str(&body.html);
    html.push_str("</div>\n");
    html.push_str(&body.notes);
    html.push_str("</article>\n</body>\n</html>\n");
    Document {
        html,
        language,
        direction,
    }
}

/// A language that is written as one: two or three letters, which is what the
/// detection of the language gives (`Content::language`). Anything else is not
/// put in `lang`.
fn subtag(language: &str) -> Option<String> {
    let fine =
        (2..=3).contains(&language.len()) && language.bytes().all(|b| b.is_ascii_alphabetic());
    fine.then(|| language.to_ascii_lowercase())
}

/// The head: the site, the title, and under them the byline. What an article
/// does not have leaves nothing behind.
fn head(html: &mut String, title: &str, header: &Header) {
    let source = word(header.source.as_deref());
    let author = word(header.author.as_deref());
    let date = word(header.date.as_deref());
    let reading_time = word(header.reading_time.as_deref());
    let tags: Vec<String> = header
        .tags
        .iter()
        .map(|tag| clip(tag.trim()))
        .filter(|tag| !tag.is_empty())
        .take(MAX_TAGS)
        .collect();
    let title = single_line(title);
    let title = title.trim();
    let mark = header.tile.as_ref().and_then(|tile| {
        let letter = one_character(&tile.letter);
        (!letter.is_empty()).then_some((letter, tile.color.index()))
    });
    let byline = author.is_some() || date.is_some() || reading_time.is_some() || !tags.is_empty();
    if source.is_none() && mark.is_none() && title.is_empty() && !byline {
        return;
    }
    html.push_str("<header class=\"reader-head\">\n");
    if source.is_some() || mark.is_some() {
        html.push_str("<p class=\"reader-source\" dir=\"auto\">");
        if let Some((letter, color)) = mark {
            html.push_str("<span class=\"reader-tile tile-");
            html.push_str(&color.to_string());
            html.push_str("\" aria-hidden=\"true\">");
            markup::escape_text(html, &letter);
            html.push_str("</span>");
        }
        markup::escape_text(html, &single_line(&source.unwrap_or_default()));
        html.push_str("</p>\n");
    }
    if !title.is_empty() {
        element(html, "h1", "reader-title", title);
    }
    if byline {
        html.push_str("<div class=\"reader-byline\">\n");
        for (class, text) in [("author", &author), ("dim", &date), ("dim", &reading_time)] {
            if let Some(text) = text {
                element(html, "span", class, text);
            }
        }
        if !tags.is_empty() {
            html.push_str("<span class=\"chips\">");
            for tag in &tags {
                html.push_str("<span class=\"chip\" dir=\"auto\">");
                markup::escape_text(html, &single_line(tag));
                html.push_str("</span>");
            }
            html.push_str("</span>\n");
        }
        html.push_str("</div>\n");
    }
    html.push_str("</header>\n");
}

fn element(html: &mut String, name: &str, class: &str, text: &str) {
    for part in ["<", name, " class=\"", class, "\" dir=\"auto\">"] {
        html.push_str(part);
    }
    markup::escape_text(html, &single_line(text));
    for part in ["</", name, ">\n"] {
        html.push_str(part);
    }
}

/// A word of the head, trimmed and clipped, or none when it is empty.
fn word(text: Option<&str>) -> Option<String> {
    let text = clip(text?.trim());
    (!text.is_empty()).then_some(text)
}

/// The first character that shows in `text`, with what is written on it
/// (accents, a variation, a skin tone, the parts joined to it by a joiner), as
/// far as eight characters go.
fn one_character(text: &str) -> String {
    let mut characters = text
        .chars()
        .skip_while(|c| c.is_whitespace() || c.is_control());
    let mut letter = String::new();
    let Some(first) = characters.next() else {
        return letter;
    };
    letter.push(first);
    let mut joined = false;
    for next in characters.take(7) {
        let on_top = matches!(next, '\u{300}'..='\u{36f}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{200d}');
        if !(on_top || joined) {
            break;
        }
        joined = next == '\u{200d}';
        letter.push(next);
    }
    letter
}

/// At most [`MAX_WORD`] characters of `text`.
fn clip(text: &str) -> String {
    text.chars().take(MAX_WORD).collect()
}

/// `text` with every break of a line a space: a title is one line.
fn single_line(text: &str) -> String {
    text.chars()
        .map(|character| {
            if matches!(character, '\n' | '\r' | '\t') {
                ' '
            } else {
                character
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
