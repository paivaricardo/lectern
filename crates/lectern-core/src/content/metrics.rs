// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a text says about itself: its plain text, which the search indexes
//! (`content.plain_text`), its length in words and in minutes of reading, its
//! language and its direction. Written by TAR-043.
//!
//! [`measure`] reads the Markdown of an article once, with a Markdown parser;
//! [`reading_minutes`] takes a number of words, ours or Instapaper's. Both are
//! pure functions: they never fail, and log nothing.
//!
//! The plain text holds what a person may remember of the article and search
//! for:
//!
//! - everything that is read, code and footnotes included; the mark of a
//!   footnote is not, so that `lake[^1]` is found as "lake";
//! - the description of an image. It may be all that an infographic says, and
//!   it is the name of a video whose link is its poster;
//! - no address of a link or an image, nor the language of a block of code;
//! - no formula: its TeX is neither words to read nor to search, so it counts
//!   for no word and weighs nothing in the language and the direction.
//!
//! Each block, line and row of a table is a line of it, and the cells of a row
//! are apart by a space. Marks leave nothing: `un**believ**able` is one word.

use std::borrow::Cow;
use std::num::NonZeroU32;

use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use whatlang::{Lang, Script};

use super::markdown;
use crate::library::types::TextDirection;

/// How fast an adult reads in silence, in their own language: the mean for
/// non-fiction in English, from a review of 190 studies. For other languages
/// its means go from 181 (Arabic) to 285 (Italian).
///
/// Marc Brysbaert, "How many words do we read per minute? A review and
/// meta-analysis of reading rate", Journal of Memory and Language 109 (2019),
/// 104047.
pub const WORDS_PER_MINUTE: u32 = 238;

/// The measures of a text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metrics {
    /// The text without the syntax of Markdown.
    pub plain_text: String,
    /// The words to read, for [`reading_minutes`]: those of the text, code
    /// inside a sentence and footnotes included, without the blocks of code
    /// and the descriptions of the images. In Chinese, Japanese and Thai,
    /// which have no space between words, they are estimated from the
    /// characters.
    pub words: u32,
    /// The words of the blocks of code, which nobody reads word by word: they
    /// take no reading time.
    pub code_words: u32,
    /// The language most of the text is in, as a BCP 47 primary language
    /// subtag (such as "pt"), when it is known with confidence.
    pub language: Option<&'static str>,
    /// The direction of the script most of the text is in; `None` when there
    /// is no text, or when two scripts of opposite directions share it.
    pub direction: Option<TextDirection>,
}

/// The measures of a text in Markdown.
///
/// The time grows with the size of the text, but the Markdown parser also
/// takes the depth of the quotes and the lists times the lines under them: a
/// file of 250 kB with a list of 62,500 levels and as many lines takes more
/// than ten seconds. The Markdown of an article is at most 256 levels deep.
/// Whoever reads a file of the user limits its depth before calling this.
pub fn measure(markdown: &str) -> Metrics {
    let mut reader = Reader::default();
    for event in Parser::new_ext(markdown, markdown::options()) {
        reader.read(event);
    }
    let mut plain_text = reader.plain_text;
    plain_text.truncate(plain_text.trim_end_matches([' ', '\n']).len());
    let (language, direction) = language_and_direction(&reader.prose);
    Metrics {
        plain_text,
        words: reader.words.total(),
        code_words: reader.code_words.total(),
        language,
        direction,
    }
}

/// The time it takes to read `words`, in whole minutes, the nearest; less than
/// one is one. `None` when there is nothing to read.
pub fn reading_minutes(words: u32) -> Option<NonZeroU32> {
    let minutes = words.saturating_add(WORDS_PER_MINUTE / 2) / WORDS_PER_MINUTE;
    NonZeroU32::new(minutes.max(words.min(1)))
}

// --- The plain text ----------------------------------------------------------

/// The elements whose content is not text of the page.
const HIDDEN: [&str; 5] = ["iframe", "script", "style", "template", "title"];

/// What has to stay between two pieces of text, from the least to the most.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
    #[default]
    None,
    /// The mark of a footnote: a space, where two words would touch.
    Word,
    /// The edge of a cell or of an image: a space.
    Cell,
    /// The end of a line.
    Line,
}

/// Reads the events of a Markdown, and writes its plain text.
#[derive(Default)]
struct Reader {
    plain_text: String,
    /// What to put before the next character.
    gap: Gap,
    words: Words,
    code_words: Words,
    /// The text without code and descriptions of images.
    prose: String,
    /// How many images the text is the description of: one may hold another.
    images: usize,
    /// Whether it is in a block of code.
    in_listing: bool,
    /// Whether it is in code inside a sentence.
    in_code: bool,
    /// The element that it is in, of those that show no text.
    hidden: Option<&'static str>,
    /// Whether it is in the brackets of a reading, which `<rp>` keeps for the
    /// browsers that cannot draw it above its word.
    in_brackets: bool,
    /// The block of HTML being read, which comes line by line.
    html: String,
}

impl Reader {
    fn read(&mut self, event: Event<'_>) {
        match event {
            Event::Text(text) => self.text(&text),
            Event::Code(text) => {
                let in_code = std::mem::replace(&mut self.in_code, true);
                self.text(&text);
                self.in_code = in_code;
            }
            Event::InlineHtml(html) => self.html(&html),
            Event::Html(html) => self.html.push_str(&html),
            Event::End(TagEnd::HtmlBlock) => {
                let html = std::mem::take(&mut self.html);
                self.html(&html);
                self.block();
            }
            Event::Start(Tag::Image { .. }) => self.image(true),
            Event::End(TagEnd::Image) => self.image(false),
            Event::Start(Tag::CodeBlock(_)) => {
                self.block();
                self.in_listing = true;
            }
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. })
            | Event::End(
                TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Link
                // The next cell or the end of the row keeps its text apart.
                | TagEnd::TableCell,
            )
            // This belongs to an extension that is off.
            | Event::TaskListMarker(_) => {}
            // A formula stays TeX in the Markdown (DEC-057), which is neither
            // words to read nor to search; it only keeps its neighbours apart.
            Event::Start(Tag::TableCell) | Event::InlineMath(_) => self.part(Gap::Cell),
            Event::Start(_) | Event::End(_) => self.block(),
            Event::FootnoteReference(_) => self.part(Gap::Word),
            Event::SoftBreak => self.text(" "),
            // A display formula stands on a line of its own.
            Event::DisplayMath(_) | Event::HardBreak | Event::Rule => self.part(Gap::Line),
        }
    }

    /// Keeps the next text apart from the one before.
    fn part(&mut self, gap: Gap) {
        self.gap = self.gap.max(gap);
    }

    /// A block starts or ends, and with it the HTML tags left open.
    fn block(&mut self) {
        self.part(Gap::Line);
        self.in_listing = false;
        self.in_code = false;
        self.hidden = None;
        self.in_brackets = false;
    }

    /// The description of an image starts or ends.
    fn image(&mut self, starts: bool) {
        self.part(Gap::Cell);
        self.images = if starts {
            self.images + 1
        } else {
            self.images.saturating_sub(1)
        };
    }

    fn text(&mut self, text: &str) {
        if self.hidden.is_some() || self.in_brackets {
            return;
        }
        for char in text.chars() {
            let char = match char {
                // They only say where a line may break, or may not: the search
                // would read them as the end of a word.
                '\u{ad}' | '\u{2060}' | '\u{feff}' => continue,
                // As CommonMark asks.
                '\0' => char::REPLACEMENT_CHARACTER,
                char => char,
            };
            if char.is_ascii_whitespace() && !self.in_listing {
                if !self.is_at_space() {
                    self.space(' ');
                }
                continue;
            }
            self.close_gap(char);
            self.plain_text.push(char);
            if self.images > 0 {
                continue;
            }
            if self.in_listing {
                self.code_words.read(char);
            } else {
                self.words.read(char);
                if !self.in_code {
                    self.prose.push(char);
                }
            }
        }
    }

    fn close_gap(&mut self, next: char) {
        match std::mem::take(&mut self.gap) {
            Gap::None => {}
            Gap::Word => {
                let before = self.plain_text.chars().next_back();
                if next.is_alphanumeric() && before.is_some_and(char::is_alphanumeric) {
                    self.space(' ');
                }
            }
            Gap::Cell => {
                if !self.is_at_space() {
                    self.space(' ');
                }
            }
            Gap::Line => {
                let end = self.plain_text.trim_end_matches([' ', '\n']).len();
                self.plain_text.truncate(end);
                if end > 0 {
                    self.space('\n');
                }
            }
        }
    }

    fn is_at_space(&self) -> bool {
        self.plain_text.ends_with([' ', '\n'])
    }

    /// Writes a space, which ends a word wherever it is.
    fn space(&mut self, space: char) {
        self.plain_text.push(space);
        self.prose.push(space);
        self.words.read(space);
        self.code_words.read(space);
    }

    /// Reads a tag, a comment or a whole block of HTML. What has no end takes
    /// the rest, as in a browser.
    fn html(&mut self, html: &str) {
        let mut rest = html;
        while let Some((text, markup)) = rest.split_once('<') {
            self.text(&decoded(text));
            rest = if markup.starts_with("!--") {
                // `<!-->` and `<!--->` end where they start.
                after(&markup[1..], "-->")
            } else if markup.starts_with(['!', '?']) {
                after(markup, ">")
            } else if markup.starts_with(|char: char| char.is_ascii_alphabetic() || char == '/') {
                let (tag, after) = split_tag(markup);
                self.tag(tag, after)
            } else {
                self.text("<");
                markup
            };
        }
        self.text(&decoded(rest));
    }

    /// Reads a tag, without its brackets, and returns what is left to read of
    /// the text after it.
    fn tag<'a>(&mut self, tag: &str, after: &'a str) -> &'a str {
        let (is_start, tag) = match tag.strip_prefix('/') {
            Some(tag) => (false, tag),
            None => (true, tag),
        };
        let name_end = tag.find(|char: char| char.is_ascii_whitespace() || char == '/');
        let (name, attributes) = tag.split_at(name_end.unwrap_or(tag.len()));
        let name = name.to_ascii_lowercase();
        if let Some(hidden) = self.hidden {
            // What looks like another tag is not one, or shows nothing.
            if !is_start && name == hidden {
                self.hidden = None;
            }
            return after;
        }
        self.in_brackets = is_start && name == "rp";
        if is_start {
            self.hidden = HIDDEN.into_iter().find(|hidden| *hidden == name);
            if self.hidden.is_some() {
                return from_end_tag(after, &name);
            }
        }
        match name.as_str() {
            "img" => {
                self.image(true);
                self.text(&decoded(attribute(attributes, "alt").unwrap_or_default()));
                self.image(false);
            }
            "code" => self.in_code = is_start,
            "pre" => {
                self.part(Gap::Line);
                self.in_listing = is_start;
            }
            // The reading of a character is a word of its own, and its end tag
            // may be left out.
            "rp" | "rt" | "td" | "th" => self.part(Gap::Cell),
            // The elements that only mark a part of a sentence, and may be in
            // the middle of a word. Those that a page makes up have a hyphen.
            "a" | "abbr" | "acronym" | "b" | "bdi" | "bdo" | "big" | "cite" | "data" | "del"
            | "dfn" | "em" | "font" | "i" | "ins" | "kbd" | "mark" | "nobr" | "q" | "rb"
            | "ruby" | "s" | "samp" | "small" | "span" | "strike" | "strong" | "sub" | "sup"
            | "time" | "tt" | "u" | "var" | "wbr" => {}
            name if name.contains('-') => {}
            // The blocks, and what is apart from the words around it, such as
            // a button.
            _ => self.part(Gap::Line),
        }
        after
    }
}

/// What comes after the first `end`.
fn after<'a>(text: &'a str, end: &str) -> &'a str {
    text.split_once(end).map_or("", |(_, after)| after)
}

/// A tag without its brackets, and what comes after it. A `>` inside a quoted
/// value does not end the tag.
fn split_tag(markup: &str) -> (&str, &str) {
    let mut quote = None;
    let mut is_value = false;
    for (at, byte) in markup.bytes().enumerate() {
        if let Some(open) = quote {
            if byte == open {
                quote = None;
            }
        } else if byte == b'>' {
            return (&markup[..at], &markup[at + 1..]);
        } else if is_value && matches!(byte, b'"' | b'\'') {
            quote = Some(byte);
        }
        if !byte.is_ascii_whitespace() {
            is_value = byte == b'=';
        }
    }
    (markup, "")
}

/// The text from the end tag of `name`, which nothing before it is read as.
fn from_end_tag<'a>(text: &'a str, name: &str) -> &'a str {
    let is_end = |char: char| char.is_ascii_whitespace() || matches!(char, '/' | '>');
    text.match_indices("</")
        .map(|(at, _)| &text[at..])
        .find(|end| {
            let found = end[2..].split(is_end).next();
            found.is_some_and(|found| found.eq_ignore_ascii_case(name))
        })
        .unwrap_or("")
}

/// The value of the attribute `name`, with its entities.
fn attribute<'a>(attributes: &'a str, name: &str) -> Option<&'a str> {
    let is_space = |char: char| char.is_ascii_whitespace();
    let mut rest = attributes;
    loop {
        rest = rest.trim_start_matches(is_space);
        // A name has at least one character, even if it is `=`.
        let (at, _) = rest.char_indices().nth(1).unwrap_or((rest.len(), ' '));
        if at == 0 {
            return None;
        }
        let end = rest[at..].find(|char| is_space(char) || char == '=');
        let (found, after) = rest.split_at(end.map_or(rest.len(), |end| at + end));
        let value;
        (value, rest) = match after.trim_start_matches(is_space).strip_prefix('=') {
            None => ("", after),
            Some(after) => {
                let after = after.trim_start_matches(is_space);
                let quoted = ['"', '\'']
                    .into_iter()
                    .find_map(|quote| after.strip_prefix(quote)?.split_once(quote));
                quoted
                    .unwrap_or_else(|| after.split_at(after.find(is_space).unwrap_or(after.len())))
            }
        };
        if found.eq_ignore_ascii_case(name) {
            return Some(value);
        }
    }
}

/// The text of a piece of HTML that has no tag: its entities are read by the
/// Markdown parser, which knows every one of them.
fn decoded(html: &str) -> Cow<'_, str> {
    if !html.contains('&') {
        return Cow::Borrowed(html);
    }
    let mut text = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find('&') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let is_name = |&(_, byte): &(usize, u8)| byte.is_ascii_alphanumeric() || byte == b'#';
        let mut name = rest.bytes().enumerate().skip(1);
        if let Some((end, b';')) = name.find(|byte| !is_name(byte)) {
            for event in Parser::new(&rest[..=end]) {
                if let Event::Text(piece) = event {
                    text.push_str(&piece);
                }
            }
            rest = &rest[end + 1..];
        } else {
            text.push('&');
            rest = &rest[1..];
        }
    }
    text.push_str(rest);
    Cow::Owned(text)
}

// --- The words ---------------------------------------------------------------

/// Counts words, one character at a time.
///
/// - A word is what is between two spaces and has a letter or a digit, as in a
///   word processor: "guarda-chuva", "don't", "3,5" and an address are one
///   each, and a dash or a sign alone is none. A dash, an ellipsis or a sign of
///   Chinese and Japanese also ends a word without any space.
/// - Chinese and Japanese: three characters are two words. For Chinese it is
///   the rule of the review behind [`WORDS_PER_MINUTE`], "a Chinese word on
///   average has 1.5 characters", with which it finds a speed close to that of
///   English (260). To count Japanese in the same way is our choice.
/// - Thai, Lao, Burmese and Khmer, where a space ends a phrase: four letters
///   are a word. It is a rough estimate, and not from a study.
/// - Every other script by its spaces, Korean too. The few more that have none
///   between words, such as Tibetan, count a phrase as one.
#[derive(Debug, Default)]
struct Words {
    /// Whether the word being read is already counted.
    in_word: bool,
    spaced: usize,
    /// Characters of Chinese and Japanese.
    characters: usize,
    /// Letters of Thai, Lao, Burmese and Khmer.
    letters: usize,
}

impl Words {
    fn read(&mut self, char: char) {
        if !char.is_alphanumeric() {
            self.in_word &= !ends_word(char);
        } else if is_chinese_or_japanese(char) {
            self.in_word = false;
            self.characters += 1;
        } else if is_thai_or_alike(char) {
            self.in_word = false;
            self.letters += 1;
        } else if !self.in_word {
            self.in_word = true;
            self.spaced += 1;
        }
    }

    fn total(&self) -> u32 {
        let total = self.spaced + (self.characters * 2).div_ceil(3) + self.letters.div_ceil(4);
        u32::try_from(total).unwrap_or(u32::MAX)
    }
}

/// Whether a character that is not a letter or a digit ends a word.
fn ends_word(char: char) -> bool {
    char.is_whitespace()
        || matches!(
            char,
            // The zero-width space, the dashes and the ellipsis.
            '\u{200b}' | '\u{2013}'..='\u{2015}' | '\u{2026}'
        )
        || is_wide_sign(char)
}

/// The signs of Chinese and Japanese.
fn is_wide_sign(char: char) -> bool {
    matches!(char, '\u{3000}'..='\u{303f}' | '\u{30fb}' | '\u{ff00}'..='\u{ff65}')
}

/// The characters of the languages that write no space between words.
fn has_no_spaces(char: char) -> bool {
    is_chinese_or_japanese(char) || is_wide_sign(char) || is_thai_or_alike(char)
}

/// Thai, Lao, Burmese and Khmer.
fn is_thai_or_alike(char: char) -> bool {
    matches!(char, '\u{e00}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}')
}

/// The ideographs, the syllables of Japanese and their marks.
fn is_chinese_or_japanese(char: char) -> bool {
    matches!(
        char,
        '\u{3005}'..='\u{3007}'
            | '\u{3040}'..='\u{30ff}'
            | '\u{31f0}'..='\u{31ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff66}'..='\u{ff9f}'
            | '\u{20000}'..='\u{3ffff}'
    )
}

// --- The language ------------------------------------------------------------

/// The language of a text, when whatlang says that it is sure, and the
/// direction of its script.
///
/// whatlang is often unsure of one sentence, and nearly always sure of a
/// paragraph. In eleven languages that it knows, on the same sentences in each
/// and on pieces of them, it was never sure and wrong, not even between
/// Portuguese and Spanish; of Danish and Norwegian it is often unsure, whatever
/// the length. It can be wrong in two cases: a language that it does not know
/// passes for a neighbour, as Galician does for Portuguese; and a few lines
/// that are nearly all names in English, in a language of the same script, may
/// pass for English or French.
///
/// whatlang goes by the script with more letters, and a name in English has
/// many: it is sure that an article about computers in Japanese, Hebrew or
/// Russian is in French. So the scripts compete by their words, and only the
/// letters of the one that wins are read. With as many words as Latin, another
/// script wins; among the others the contest is the same, between the
/// characters of Chinese and Japanese, which are fewer words than letters, and
/// the rest. With more than a quarter of the words (of all the others, not only
/// those of the one that wins), or when the first line with words is in the
/// other script, the text may be an article full of English names as well as a
/// lesson of the other language in English: it has no language, and a direction
/// only if it is that of both, which a script that whatlang does not know (Lao,
/// Syriac) never is. A list of titles in English with a title and a last line of
/// the article's own language has few words of it, and that is what the first
/// line is for. The letters that are of no script (the modifiers, the letterlike
/// symbols, the ligatures and the mathematical letters, such as 𝑓) are neither
/// Latin nor another script: they are not read, and make no doubt.
///
/// The limit that remains: a first line and a last line in the other script
/// around a list of English titles only, such as `# React と Vue`, the list, and
/// `どれもおすすめです。`, are "surely" English when the first line has fewer words
/// than Latin and the rest of the other script is under a quarter.
///
/// It reads the whole text: 8 MB take less than 0.4 s in some scripts and up to
/// 1.5 s in others (Thai is the slowest that was measured), in an optimized
/// build, with the Markdown.
fn language_and_direction(prose: &str) -> (Option<&'static str>, Option<TextDirection>) {
    let words = without_addresses(prose);
    let latin = in_script(&words, true);
    let other = in_script(&words, false);
    let count = |text: &str| {
        let mut words = Words::default();
        text.chars().for_each(|char| words.read(char));
        words.total()
    };
    let (latin_words, other_words) = (count(&latin), count(&other));
    let is_in_latin = latin_words > other_words;
    // The same contest among the others, since a Chinese character is fewer
    // words than a letter: with as many words, the characters win.
    let (characters, letters) = split_characters(&other);
    let other = if count(&characters) >= count(&letters) {
        characters
    } else {
        letters
    };
    let Some(found) = whatlang::detect(if is_in_latin { &latin } else { &other }) else {
        return (None, None);
    };
    let side = direction(found.script());
    let other_side = whatlang::detect_script(&other).map(direction);
    // A list of names in English has few words of the article's own language,
    // often in its title: when the first line with words is not in Latin, the
    // quarter may not see them.
    let opens_in_other = || {
        prose
            .lines()
            .map(without_addresses)
            .map(|line| {
                (
                    count(&in_script(&line, false)),
                    count(&in_script(&line, true)),
                )
            })
            .find(|&(other, latin)| other + latin > 0)
            .is_some_and(|(other, latin)| other >= latin)
    };
    if is_in_latin && (other_words > latin_words / 3 || opens_in_other()) {
        // A script that whatlang does not know has no direction to compare.
        return (None, (other_side == Some(side)).then_some(side));
    }
    let language = found.is_reliable().then(|| subtag(found.lang()));
    (language, Some(side))
}

/// The text with only the characters of Chinese and Japanese, and with only the
/// other letters, and a space for each one that goes.
fn split_characters(text: &str) -> (String, String) {
    let only = |keeps: bool| {
        text.chars()
            .map(|char| {
                if is_chinese_or_japanese(char) == keeps {
                    char
                } else {
                    ' '
                }
            })
            .collect()
    };
    (only(true), only(false))
}

/// The words of a text that have a letter, without the addresses: what is in
/// them is of no language.
///
/// An address has no space in it, but in Chinese, Japanese and Thai it may have
/// none around it either: there it starts and ends where the letters and the
/// signs of those languages do.
fn without_addresses(prose: &str) -> String {
    let is_address =
        |part: &str| part.contains("://") || part.contains('@') || part.starts_with("www.");
    let mut words = String::with_capacity(prose.len());
    for word in prose.split_whitespace() {
        let mut rest = word;
        while let Some(first) = rest.chars().next() {
            let end = rest.find(|char| has_no_spaces(char) != has_no_spaces(first));
            let (part, after) = rest.split_at(end.unwrap_or(rest.len()));
            if part.contains(char::is_alphabetic) && !is_address(part) {
                words.push_str(part);
            }
            rest = after;
        }
        words.push(' ');
    }
    words
}

/// The text with only its Latin letters, or only the others, and a space for
/// each one that goes. The digits are of no script, and neither are the
/// full-width forms, which whatlang takes for Korean, nor the letters that are
/// of no script at all: the modifiers, the letterlike symbols (ℝ), the ligatures
/// (ﬁ) and the mathematical letters (𝑓). A letter of a real script that
/// whatlang does not know, such as Lao or Syriac, is another script.
fn in_script(text: &str, keeps_latin: bool) -> String {
    let keeps = |char: char| {
        let has_no_script = matches!(
            char,
            '\u{ff00}'..='\u{ffef}'
                | '\u{2b0}'..='\u{2ff}'
                | '\u{2100}'..='\u{214f}'
                | '\u{fb00}'..='\u{fb06}'
                | '\u{1d400}'..='\u{1d7ff}'
        );
        let is_other = char.is_alphabetic() && is_latin(char) != keeps_latin;
        !has_no_script && !is_other && !char.is_numeric()
    };
    text.chars()
        .map(|char| if keeps(char) { char } else { ' ' })
        .collect()
}

/// The letters that whatlang takes for Latin.
fn is_latin(char: char) -> bool {
    matches!(
        char,
        'a'..='z' | 'A'..='Z' | '\u{80}'..='\u{2af}' | '\u{1e00}'..='\u{1eff}'
    )
}

fn direction(script: Script) -> TextDirection {
    match script {
        Script::Arabic | Script::Hebrew => TextDirection::RightToLeft,
        _ => TextDirection::LeftToRight,
    }
}

/// The BCP 47 primary language subtag of a language: its ISO 639-1 code, which
/// all of whatlang's have. There is no arm for the others, so that a language
/// that whatlang learns does not compile without its code.
fn subtag(language: Lang) -> &'static str {
    match language {
        Lang::Afr => "af",
        Lang::Aka => "ak",
        Lang::Amh => "am",
        Lang::Ara => "ar",
        Lang::Aze => "az",
        Lang::Bel => "be",
        Lang::Ben => "bn",
        Lang::Bul => "bg",
        Lang::Cat => "ca",
        Lang::Ces => "cs",
        // whatlang knows Chinese by its script, whichever the language is.
        Lang::Cmn => "zh",
        Lang::Cym => "cy",
        Lang::Dan => "da",
        Lang::Deu => "de",
        Lang::Ell => "el",
        Lang::Eng => "en",
        Lang::Epo => "eo",
        Lang::Est => "et",
        Lang::Fin => "fi",
        Lang::Fra => "fr",
        Lang::Guj => "gu",
        Lang::Heb => "he",
        Lang::Hin => "hi",
        Lang::Hrv => "hr",
        Lang::Hun => "hu",
        Lang::Hye => "hy",
        Lang::Ind => "id",
        Lang::Ita => "it",
        Lang::Jav => "jv",
        Lang::Jpn => "ja",
        Lang::Kan => "kn",
        Lang::Kat => "ka",
        Lang::Khm => "km",
        Lang::Kor => "ko",
        Lang::Lat => "la",
        Lang::Lav => "lv",
        Lang::Lit => "lt",
        Lang::Mal => "ml",
        Lang::Mar => "mr",
        Lang::Mkd => "mk",
        Lang::Mya => "my",
        Lang::Nep => "ne",
        Lang::Nld => "nl",
        Lang::Nob => "nb",
        Lang::Ori => "or",
        Lang::Pan => "pa",
        // The Persian of Iran.
        Lang::Pes => "fa",
        Lang::Pol => "pl",
        Lang::Por => "pt",
        Lang::Ron => "ro",
        Lang::Rus => "ru",
        Lang::Sin => "si",
        Lang::Slk => "sk",
        Lang::Slv => "sl",
        Lang::Sna => "sn",
        Lang::Spa => "es",
        Lang::Srp => "sr",
        Lang::Swe => "sv",
        Lang::Tam => "ta",
        Lang::Tel => "te",
        Lang::Tgl => "tl",
        Lang::Tha => "th",
        Lang::Tuk => "tk",
        Lang::Tur => "tr",
        Lang::Ukr => "uk",
        Lang::Urd => "ur",
        Lang::Uzb => "uz",
        Lang::Vie => "vi",
        Lang::Yid => "yi",
        Lang::Zul => "zu",
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use rusqlite::Connection;

    use super::*;
    use crate::library::schema::migrations;

    // --- The plain text ------------------------------------------------------

    #[test]
    fn a_formula_is_neither_text_nor_a_word() {
        for markdown in [
            "$x^2 + y^2 = z^2$",
            "$$\\int_0^1 f(x)\\,dx$$",
            "$$\nE = mc^2\n$$",
        ] {
            let metrics = measure(markdown);
            assert_eq!(metrics.plain_text, "", "{markdown}");
            assert_eq!((metrics.words, metrics.code_words), (0, 0), "{markdown}");
            assert_eq!(metrics.language, None, "{markdown}");
            assert_eq!(metrics.direction, None, "{markdown}");
        }
        check_plain(
            "Let $x_1$ be one and\n\n$$\\alpha\\beta$$\n\ntwo.",
            "Let be one and\ntwo.",
        );
    }

    #[test]
    fn the_words_on_both_sides_of_a_formula_do_not_join() {
        for markdown in ["left$x$right", "left $x$right", "left$x$ right"] {
            check_plain(markdown, "left right");
            assert_eq!(measure(markdown).words, 2, "{markdown}");
        }
    }

    #[test]
    fn a_display_formula_in_a_line_ends_the_line() {
        check_plain("left$$x$$right", "left\nright");
        assert_eq!(measure("left$$x$$right").words, 2);
    }

    #[test]
    fn a_price_is_still_text() {
        check_plain("It costs $5 and $10 today", "It costs $5 and $10 today");
        assert_eq!(measure("It costs $5 and $10 today").words, 6);
    }

    #[test]
    fn a_formula_does_not_weigh_in_the_language_or_the_direction() {
        let prose = "The quick brown fox jumps over the lazy dog while the weather stays calm and the river runs slowly toward the sea.";
        let formula = "$\\alpha\\beta\\gamma\\delta\\epsilon\\zeta\\eta\\theta\\iota\\kappa\\lambda\\mu\\nu\\xi\\pi\\rho\\sigma\\tau\\upsilon\\phi\\chi\\psi\\omega$";
        assert_eq!(
            measure(&format!("{prose} {formula} {formula} {formula}")),
            measure(prose)
        );
    }

    #[track_caller]
    fn check_plain(markdown: &str, expected: &str) {
        assert_eq!(measure(markdown).plain_text, expected, "{markdown}");
    }

    #[test]
    fn escapes_and_entities_are_the_characters_they_stand_for() {
        check_plain(
            r"1986\. Custou R\$ 5 \* 3, \[sic\], snake\_case \<b> &amp; caf&eacute;",
            "1986. Custou R$ 5 * 3, [sic], snake_case <b> & café",
        );
        check_plain(r"\# not a title", "# not a title");
    }

    #[test]
    fn a_mark_inside_a_word_does_not_split_it() {
        for markdown in [
            "un**believ**able",
            "un*believ*able",
            "un~~believ~~able",
            "un`believ`able",
            "un[believ](https://example.com)able",
            "un***be**liev*able",
            "un<!-- -->believable",
            "unbeliev<wbr/>able",
        ] {
            check_plain(markdown, "unbelievable");
            assert_eq!(measure(markdown).words, 1, "{markdown}");
        }
        for tag in [
            "a", "abbr", "acronym", "b", "bdi", "bdo", "big", "cite", "code", "data", "del", "dfn",
            "em", "font", "i", "ins", "kbd", "mark", "my-mark", "nobr", "q", "rb", "ruby", "s",
            "samp", "small", "span", "strike", "strong", "sub", "sup", "time", "tt", "u", "var",
        ] {
            check_plain(
                &format!("un<{tag} id=\"a\">believ</{tag}>able"),
                "unbelievable",
            );
        }
        check_plain("CO<sub>2</sub>, km<sup>2</sup>", "CO2, km2");
    }

    /// A soft hyphen only says where a line may break, and a word joiner
    /// where it may not; nobody types them in a search.
    #[test]
    fn what_only_guides_the_line_breaks_goes() {
        check_plain(
            "infra\u{ad}estru\u{ad}tura 10\u{2060}%\u{feff}",
            "infraestrutura 10%",
        );
    }

    #[test]
    fn blocks_and_breaks_do_not_glue_two_words() {
        check_plain(
            "# one\n\ntwo\\\nthree  \nfour\nfive\n\n- six\n- seven\n  - eight\n\n    nine\n\n\
             1. ten\n2. eleven\n\n> twelve\n>\n> > thirteen\n\n* * *\n\nfourteen\n===\nfifteen",
            "one\ntwo\nthree\nfour five\nsix\nseven\neight\nnine\nten\neleven\ntwelve\nthirteen\n\
             fourteen\nfifteen",
        );
        check_plain("- a\n\n<!-- -->\n\n- b", "a\nb");
        // In a list with no blank lines, the text has no paragraph around it.
        check_plain("- a\n  ```\n  b\n  ```\n  c\n  ***\n  d", "a\nb\nc\nd");
    }

    #[test]
    fn the_cells_of_a_table_stay_apart() {
        check_plain(
            "a\n\n| b | **c** |\n| - | - |\n| 1\\|2<br>3 | [d](https://example.com/d) |\n\
             | 4 |   |\n\ne",
            "a\nb c\n1|2\n3 d\n4\ne",
        );
    }

    #[test]
    fn the_cells_of_a_table_in_html_stay_apart() {
        check_plain(
            "x\n\n<table><caption>c</caption><tbody>\n\
             <tr><th colspan=\"2\">a &lt; b</th></tr>\n<tr><th>Dry</th><th>Wet</th></tr>\n\
             <tr><td>**1**<p>2</p></td><td><ul><li><a href=\"https://example.com/c\">c</a></li>\
             <li>d</li></ul><pre><code>e&#10;&#10;  f</code></pre></td></tr>\n\
             <tr><td>3.2 km<sup>2</sup></td><td>~</td></tr></tbody></table>\n\ny",
            "x\nc\na < b\nDry Wet\n**1**\n2\nc\nd\ne\n\n  f\n3.2 km2 ~\ny",
        );
        assert_eq!(
            measure("<table><tr><td>one</td><td>two</td></tr><tr><td>three</td></tr></table>")
                .words,
            3
        );
    }

    #[test]
    fn names_go_in_and_addresses_stay_out() {
        check_plain(
            "See [the map](https://example.com/map \"Tip\") and <https://example.org>.",
            "See the map and https://example.org.",
        );
        // An image by its description, and a video by its name, which is
        // the description of its poster.
        check_plain(
            "A![a **blue** boat](https://example.com/boat.jpg)B\\\n*The boat*\n\n\
             [![The pour](https://example.com/pour.jpg)](https://example.com/pour.webm)\n\n\
             [Casting a bell](https://www.youtube.com/watch?v=aB3)",
            "A a blue boat B\nThe boat\nThe pour\nCasting a bell",
        );
        check_plain("![](https://example.com/a.png)", "");
        check_plain(
            "![a boat](a.png) at sea, ![the sea](b.png) ",
            "a boat at sea, the sea",
        );
        check_plain(
            "<table><tr><td>a<img src=\"https://example.com/b.png?alt=no\" data-alt=\"no\" \
             alt = \"&quot;x&quot; > y &amp; z\">b</td><td><img src=c.png alt=d></td>\
             <td><img alt='e' src=\"c.png\"/><img alt><img src=\"alt=no\"></td>\
             <td><img alt=\"it's > f\"></td><td><img title='no > \"no' alt='g'></td>\
             <td><IMG ALT=\"h\" alt=\"no\"></td></tr></table>",
            "a \"x\" > y & z b d e it's > f g h",
        );
    }

    #[test]
    fn a_footnote_is_its_text_without_its_mark() {
        check_plain(
            "The lake[^1], in Meren.[^2] Deep[^1]water.\n\n[^1]: A *note*.\n\n    More.\n\n\
             [^2]: Another.",
            "The lake, in Meren. Deep water.\nA note.\nMore.\nAnother.",
        );
        // At the end of a cell it does not glue it to the next one.
        check_plain("| a[^1] | (b) |\n| - | - |\n\n[^1]: c", "a (b)\nc");
    }

    #[test]
    fn code_keeps_its_lines_and_not_the_name_of_its_language() {
        check_plain(
            "Run it:\n\n```rust\nfn a() {\n\n    b(\"*c*\");\n}\n```\n\nThen `cargo  test`.",
            "Run it:\nfn a() {\n\n    b(\"*c*\");\n}\nThen cargo test.",
        );
        check_plain("a\n\n    b\n      c\n\nd", "a\nb\n  c\nd");
        check_plain("```\na\n\n```", "a");
        check_plain("```\na\tb\n\tc\n```", "a\tb\n\tc");
        // In HTML it has a line of its own, inside a sentence too, and there is
        // no space where its line starts.
        check_plain("a<pre>b\tc</pre>d", "a\nb\tc\nd");
        check_plain("<div>a<pre>b\tc</pre>d</div>", "a\nb\tc\nd");
        check_plain("<pre>a\n<img alt=\"b\"></pre>", "a\nb");
    }

    /// Only a file of the user has it: the Markdown written here does not.
    #[test]
    fn other_html_is_read_too() {
        check_plain(
            "<div>\none<hr>two &hearts; &#233;&#x4e;&nope; &\nthree < four<!-- no\n<b>no</b>\n--></div>\n\n\
             five **six**\n\n</div>",
            "one\ntwo ♥ éN&nope; & three < four\nfive six",
        );
        check_plain(
            "<div> a</div><div>b<BR/>c<Span>d</Span><p it's>e &amp; f",
            "a\nb\ncd\ne & f",
        );
        check_plain(
            "<style>\np { color: red }\n</style>\n<script>\nif (a </b> 1) no();\n</SCRIPT>\n\nyes",
            "yes",
        );
        // Inside a sentence the parser gives what is in them as text.
        for name in ["script", "style", "template", "iframe", "title"] {
            let hidden = format!("<{name} id=a>no *no* `no` <b>no</b></title-x></{name}>");
            check_plain(&format!("<div>a{hidden}b</div>"), "ab");
            let markdown = format!("a {hidden} b <{name}>no\n\nc");
            check_plain(&markdown, "a b\nc");
            assert_eq!(measure(&markdown).words, 3, "{markdown}");
        }
        // Only its own end tag closes one.
        for markdown in [
            "a <script>no</style>no</script> b",
            "a <script>no<script>no</script> b",
            "a <script>no</scripts>no</script> b",
            "a <style>no</script>no</style> b",
            "<div>a <script>no</style>no</scripts>no</script > b",
            // The end of a script is the first of its own, whatever comes before.
            "<div>a <script>no</scripts><x a=\"</script> b",
        ] {
            check_plain(markdown, "a b");
        }
        // What looks like a tag in a script is none: this one would take the
        // end of the script, and a style sheet would end it.
        check_plain(
            "<div><script>\"</iframe>\"; if (a<b) no();</script>yes",
            "yes",
        );
        check_plain("<div>a<script><style></style>no", "a");
        check_plain("<div>a<script>no\n\nb", "a\nb");
        check_plain("<div>a<?php no ?>b<!DOCTYPE no>c</div>", "abc");
        check_plain("<div>a & b &amp; c &d &lt; e</div>", "a & b & c &d < e");
        // With nothing to close, it hides nothing.
        check_plain("<div>a</script> b</div>", "a\nb");
        // Two comments with nothing in them.
        check_plain("<!-->a b\n\n<div><!--->c<!-- no --> d</div>", "a b\nc d");
        // A tag or a comment with no end takes what is after it, as in a
        // browser, up to the end of the block.
        for start in ["<a href=\"no", "<!-- no", "<script>no", "<a no", "<?no"] {
            check_plain(&format!("<div>yes{start} no\n\nyes"), "yes\nyes");
        }
    }

    /// The reading of a character is drawn above it, and the brackets only
    /// where it cannot be.
    #[test]
    fn a_reading_stays_apart_from_its_word_and_loses_its_brackets() {
        for markdown in [
            "a <ruby>漢字<rp>(</rp><rt>かんじ</rt><rp>)</rp></ruby>です",
            "a <ruby>漢字<rp>(<rt>かんじ<rp>)</ruby>です",
            "<div>a <ruby>漢字<rp>(</rp><rt>かんじ</rt><rp>)</rp></ruby>です</div>",
        ] {
            check_plain(markdown, "a 漢字 かんじ です");
        }
        check_plain("a <rp>(\n\nb", "a\nb");
    }

    #[test]
    fn a_tag_left_open_ends_with_its_block() {
        let metrics = measure("a <code>b\n\n<div><pre>c</div>\n\nd e");
        assert_eq!(metrics.plain_text, "a b\nc\nd e");
        assert_eq!((metrics.words, metrics.code_words), (4, 1));
        // Here nothing else starts after the block of HTML.
        assert_eq!(measure("- <!-- --><pre>a\n  b").code_words, 1);
        let metrics = measure(&format!("<code>a\n\n{PORTUGUESE}"));
        assert_eq!(metrics.language, Some("pt"));
    }

    #[test]
    fn the_search_finds_what_a_person_remembers() -> Result<(), Box<dyn std::error::Error>> {
        let markdown = "# O barco\n\nUma ideia in**acredit**ável\\\ne a infra\u{ad}estrutura\
                        \u{0}do cais[^1].\n\n| Ilha | População |\n| - | - |\n| Meio | 1.204 |\n\n\
                        ![Um gato na proa](https://cdn.example.com/IMG_0412.jpeg)\n\n\
                        ```\nlet casco = estaleiro();\n```\n\n\
                        [Veja](https://example.org/perfil)\n\n[^1]: Medido por Orsolya.";
        let mut connection = Connection::open_in_memory()?;
        migrations().to_latest(&mut connection)?;
        connection.execute(
            "INSERT INTO items (id, origin, residence, saved_at) VALUES (1, 'url', 'local', 0)",
            [],
        )?;
        connection.execute(
            "INSERT INTO content (item_id, state, markdown, plain_text, source, fetched_at)
             VALUES (1, 'ready', ?1, ?2, 'local', 0)",
            [markdown, &measure(markdown).plain_text],
        )?;
        let finds = |query: &str| -> rusqlite::Result<bool> {
            connection.query_row(
                "SELECT count(*) FROM items_fts WHERE items_fts MATCH ?1",
                [format!("\"{query}\"")],
                |row| Ok(row.get::<_, i64>(0)? == 1),
            )
        };
        for query in [
            "barco",
            "inacreditavel",
            "infraestrutura",
            "cais",
            "ilha populacao",
            "meio 1.204",
            "gato na proa",
            "casco",
            "estaleiro",
            "veja",
            "medido por orsolya",
        ] {
            assert!(finds(query)?, "{query}");
        }
        for query in ["acredit", "cais1", "cdn", "example", "perfil", "jpeg", "n"] {
            assert!(!finds(query)?, "{query}");
        }
        Ok(())
    }

    // --- The words -----------------------------------------------------------

    #[track_caller]
    fn check_words(markdown: &str, expected: u32) {
        let metrics = measure(markdown);
        assert_eq!(metrics.words, expected, "{markdown}");
        assert_eq!(metrics.code_words, 0, "{markdown}");
    }

    #[test]
    fn a_word_is_what_is_between_spaces_with_a_letter_or_a_digit() {
        for (markdown, expected) in [
            ("", 0),
            ("uma palavra", 2),
            ("O guarda-chuva d'água do pé-de-moleque", 5),
            ("It’s a well-known fact, isn't it?", 6),
            ("Em 2026, 3,5 km² por R\\$ 1.204,00", 7),
            ("Às 5h40, de 10/12 a 12/12.", 6),
            ("and/or AT&T C++ user@example.com", 4),
            ("[https://example.com/a-b/c_d?e=f](https://example.com)", 1),
            ("sim\u{a0}não", 2),
            // A sign alone is not a word, and a dash is between two.
            ("sim – não — talvez - nunca", 4),
            ("sim—não talvez–nunca―agora", 5),
            ("wait…what ... \\* & ♥ 🙂 “ ”", 2),
            ("Привет, мир! שלום עולם", 4),
        ] {
            check_words(markdown, expected);
        }
    }

    #[test]
    fn what_the_reader_does_not_read_is_not_counted() {
        check_words("one ![a blue boat](https://example.com/a.png) two", 2);
        check_words("one<img alt=\"a blue boat\">two", 2);
        check_words(
            "one ![a ![blue](b.png) boat](https://example.com/a.png) two",
            2,
        );
        check_words("one[^1] two\n\n[^1]: three four", 4);
    }

    #[test]
    fn a_block_of_code_is_counted_apart() {
        let metrics = measure(
            "Run `cargo test` here:\n\n```sh\nmake lint test  # all of it\n```\n\n\
             <table><tr><td>one<pre>let a = 1;</pre><pre>a</pre>two</td></tr></table>",
        );
        assert_eq!(metrics.words, 6);
        assert_eq!(metrics.code_words, 6 + 3 + 1);
    }

    /// Three characters make two words, as in the study that the reading
    /// speed comes from.
    #[test]
    fn chinese_and_japanese_are_counted_by_the_character() {
        for (markdown, expected) in [
            ("水", 1),
            ("面包", 2),
            ("面包店", 2),
            // 12 characters, and neither the comma nor the stop.
            ("街角的面包店，六点开门。", 7),
            // 15 characters: kanji, hiragana and katakana.
            ("隣の人は、パンとコーヒーを買う。", 10),
            ("佐々木ﾊﾟﾝ", 4),
            // A mark does not change the count.
            ("面**包**店", 2),
            // Small kana, and ideographs that are rare or written twice.
            ("ㇰㇱㇲ", 2),
            ("㐀㐁㐂", 2),
            ("\u{f900}\u{f901}\u{f902}", 2),
            ("\u{9ffd}\u{9ffe}\u{9fff}", 2),
            ("二〇〇〇年", 4),
            ("𠀀𠀁𠀂", 2),
        ] {
            check_words(markdown, expected);
        }
    }

    /// No text of today has so many words, and none breaks the count.
    #[test]
    fn a_count_too_big_is_the_biggest() {
        let words = Words {
            spaced: usize::MAX / 2,
            ..Words::default()
        };
        assert_eq!(words.total(), u32::MAX);
    }

    #[test]
    fn mixed_text_is_counted_by_the_rule_of_each_part() {
        for (markdown, expected) in [
            // Korean has spaces.
            ("빵집은 여섯 시에 문을 연다.", 5),
            // 6 characters, and 3 words: 「Rust」 is one of them.
            ("「Rust」で書く、Tokyo・Osaka編集", 4 + 3),
            ("第3章", 2 + 1),
            ("Tokyo、Osaka，Kobe", 3),
            ("Tokyo「Osaka」Kobe", 3),
            ("T恤衫XL", 1 + 2 + 1),
            ("aกb", 1 + 1 + 1),
            // 18 letters of Thai, without the signs over them, are 5 words.
            ("ร้านขนมปังเปิดหกโมง", 5),
            // So are eight letters of Lao, of Burmese and of Khmer.
            ("ກຂຄງຈສຊຍ", 2),
            ("ကခဂဃငစဆဇ", 2),
            ("កខគឃងចឆជ", 2),
            ("Pão é ขนมปัง e 面包", 3 + 2 + 2),
        ] {
            check_words(markdown, expected);
        }
    }

    // --- The reading time ----------------------------------------------------

    #[test]
    fn the_time_is_in_whole_minutes_and_never_zero() {
        for (words, expected) in [
            (0, None),
            (1, Some(1)),
            (10, Some(1)),
            (238, Some(1)),
            (356, Some(1)),
            (357, Some(2)),
            (595, Some(3)),
            (2_380, Some(10)),
            (u32::MAX, Some(18_046_081)),
        ] {
            let minutes = reading_minutes(words).map(NonZeroU32::get);
            assert_eq!(minutes, expected, "{words}");
        }
    }

    // --- The language --------------------------------------------------------

    /// Sentences that say the same in languages easy to take for one
    /// another, written for this test.
    const PORTUGUESE: &str = "\
A padaria da esquina abre às seis, mas o cheiro de pão chega antes das cinco.
Minha vizinha guarda as chaves de metade do prédio numa lata de biscoitos.
O ônibus atrasou de novo e ninguém no ponto pareceu surpreso.
Choveu tanto em março que o rio entrou pela porta da escola.
O técnico disse que o conserto leva dois dias, o que quer dizer uma semana.
A prefeitura prometeu plantar mil árvores e plantou trezentas.
Quando a luz acabou, as crianças descobriram que as estrelas continuavam lá.
Meu avô consertava relógios e nunca chegava na hora.";
    const SPANISH: &str = "\
La panadería de la esquina abre a las seis, pero el olor a pan llega antes de las cinco.
Mi vecina guarda las llaves de medio edificio en una lata de galletas.
El autobús llegó tarde otra vez y nadie en la parada pareció sorprendido.
Llovió tanto en marzo que el río entró por la puerta de la escuela.
El técnico dijo que el arreglo tarda dos días, lo que quiere decir una semana.
El ayuntamiento prometió plantar mil árboles y plantó trescientos.
Cuando se fue la luz, los niños descubrieron que las estrellas seguían allí.
Mi abuelo arreglaba relojes y nunca llegaba a la hora.";
    const ENGLISH: &str = "\
The bakery on the corner opens at six, but the smell of bread arrives before five.
My neighbour keeps the keys to half the building in a biscuit tin.
The bus was late again and nobody at the stop seemed surprised.
It rained so much in March that the river came in through the school door.
The technician said the repair takes two days, which means a week.
The council promised to plant a thousand trees and planted three hundred.
When the lights went out, the children found that the stars were still there.
My grandfather mended watches and never arrived on time.";
    const DANISH: &str = "\
Bageren på hjørnet åbner klokken seks, men duften af brød kommer før fem.
Min nabo gemmer nøglerne til den halve bygning i en kagedåse.
Bussen var forsinket igen, og ingen ved stoppestedet så overraskede ud.
Det regnede så meget i marts, at floden løb ind ad skolens dør.
Teknikeren sagde, at reparationen tager to dage, hvilket betyder en uge.
Kommunen lovede at plante tusind træer og plantede tre hundrede.
Da strømmen gik, opdagede børnene, at stjernerne stadig var der.
Min bedstefar reparerede ure og kom aldrig til tiden.";
    const NORWEGIAN: &str = "\
Bakeren på hjørnet åpner klokken seks, men lukten av brød kommer før fem.
Naboen min oppbevarer nøklene til halve bygningen i en kakeboks.
Bussen var forsinket igjen, og ingen på holdeplassen så overrasket ut.
Det regnet så mye i mars at elven kom inn gjennom skoledøren.
Teknikeren sa at reparasjonen tar to dager, noe som betyr en uke.
Kommunen lovet å plante tusen trær og plantet tre hundre.
Da strømmen gikk, oppdaget barna at stjernene fortsatt var der.
Bestefaren min reparerte klokker og kom aldri presis.";
    const SWEDISH: &str = "\
Bageriet på hörnet öppnar klockan sex, men doften av bröd kommer före fem.
Min granne förvarar nycklarna till halva huset i en kakburk.
Bussen var försenad igen och ingen vid hållplatsen såg förvånad ut.
Det regnade så mycket i mars att floden kom in genom skolans dörr.
Teknikern sa att reparationen tar två dagar, vilket betyder en vecka.
Kommunen lovade att plantera tusen träd och planterade trehundra.
När strömmen gick upptäckte barnen att stjärnorna fortfarande var där.
Min morfar lagade klockor och kom aldrig i tid.";
    const JAPANESE: &str = "\
角のパン屋は朝六時に開くが、パンの匂いは五時前に届く。
隣の人は、建物の半分の鍵をビスケットの缶にしまっている。
バスはまた遅れたが、停留所では誰も驚かなかった。
三月は雨が多く、川の水が学校の入り口まで来た。";

    const SENTENCES: [(&str, &str); 7] = [
        ("pt", PORTUGUESE),
        ("es", SPANISH),
        ("en", ENGLISH),
        ("da", DANISH),
        ("nb", NORWEGIAN),
        ("sv", SWEDISH),
        ("ja", JAPANESE),
    ];

    fn language(markdown: &str) -> Option<&'static str> {
        measure(markdown).language
    }

    #[test]
    fn the_language_of_an_article_is_known() {
        for (name, text) in SENTENCES {
            // Danish and Norwegian are too close for these few sentences.
            if !matches!(name, "da" | "nb") {
                assert_eq!(language(text), Some(name));
                // And one long sentence may be enough.
                assert_eq!(language(text.lines().next().unwrap()), Some(name));
            }
        }
    }

    /// Every sentence alone, and every three and five in a row.
    #[test]
    fn close_languages_are_not_taken_for_one_another() {
        for (name, text) in SENTENCES {
            let sentences: Vec<&str> = text.lines().collect();
            for length in [1, 3, 5] {
                for part in sentences.windows(length) {
                    let part = part.join(" ");
                    let found = language(&part);
                    assert!(found.is_none() || found == Some(name), "{found:?}: {part}");
                }
            }
        }
    }

    #[test]
    fn a_text_too_short_to_tell_has_no_language() {
        for text in [
            "",
            "Olá, mundo!",
            "The end.",
            "I am begging pardon",
            "Page not found",
            "Barco azul",
            "R\\$ 310 mil",
            "2026",
            "！！！",
            "\u{feff}",
            "♥ 🙂",
        ] {
            assert_eq!(language(text), None, "{text}");
        }
    }

    /// The confidence of whatlang is from 0 to 1; only above 0.9 it calls
    /// itself reliable, and only then it is believed. When it changes its
    /// numbers, look for other sentences.
    #[test]
    fn whatlang_is_believed_only_when_it_is_reliable() {
        for (text, confidence) in [
            ("Meu avô consertava relógios e nunca chegava na hora.", 0.86),
            (
                "My grandfather mended watches and never arrived on time.",
                0.86,
            ),
            (
                "Minha vizinha guarda as chaves de metade do prédio numa lata de biscoitos.",
                0.74,
            ),
        ] {
            let found = whatlang::detect(text).unwrap().confidence();
            assert!((found - confidence).abs() < 0.01, "{found}: {text}");
            assert_eq!(language(text), None, "{text}");
        }
    }

    #[test]
    fn code_and_addresses_have_no_language() {
        let listing =
            "for line in open_the_file(path): print(the_number_of(line)) # and that is all";
        let address =
            "https://example.com/the-title-of-a-post/and-what-it-was-about/when-it-was-new";
        assert_eq!(language(&listing.replace('_', " ")), Some("en"));
        for markdown in [
            format!("```\n{}\n```", listing.replace('_', " ")),
            format!("`{}`", listing.replace('_', " ")),
            format!("a <code>{}</code>", listing.replace('_', " ")),
            format!("a <code>`b` {}</code>", listing.replace('_', " ")),
            format!("[{address}]({address})"),
            format!("![{}](a.png)", ENGLISH.replace('\n', " ")),
            "the-author-of-the-post@and-of-all-that.example.com".to_owned(),
            "www.the-title-of-a-post.example.com/and-what-it-was-about".to_owned(),
        ] {
            assert_eq!(language(&markdown), None, "{markdown}");
        }
        // Nor do they change that of the text around them.
        let around = format!(
            "```\n{0}\n```\n\n{PORTUGUESE}\n\n```\n{0}\n```",
            ENGLISH.repeat(5)
        );
        assert_eq!(language(&around), Some("pt"));
        let around = format!("`a`\n{address}\n{PORTUGUESE}");
        assert_eq!(language(&around), Some("pt"));
    }

    /// A text in two languages has that of the larger part, or none.
    #[test]
    fn the_smaller_part_of_a_text_does_not_name_its_language() {
        for (name, text) in SENTENCES {
            for (other, other_text) in SENTENCES {
                let part: Vec<&str> = other_text.lines().take(3).collect();
                let found = language(&format!("{text}\n\n{}", part.join(" ")));
                // Three sentences of Japanese are as long as its whole text.
                let is_fair = name != other && name != "ja";
                assert!(
                    !is_fair || found.is_none() || found == Some(name),
                    "{name}, then {other}: {found:?}"
                );
            }
        }
    }

    /// Articles about computers, where the names in English have more letters
    /// than the rest: whatlang alone is sure that each one is in French or Latin.
    const DENSE: [(&str, TextDirection, &str); 8] = [
        (
            "ja",
            TextDirection::LeftToRight,
            "Next.js 15 にアップグレードしたら build が失敗しました。原因は webpack の plugin で、\
             Turbopack に切り替えると直りました。\n\nStorybook と Playwright の設定も見直し、\
             Chromium と Firefox と WebKit で end-to-end test を回しています。",
        ),
        (
            "zh",
            TextDirection::LeftToRight,
            "Figma 的 Auto Layout 很像 CSS 的 Flexbox。要让 Design System 和 Storybook 保持同步，\
             可以用 Tokens Studio。",
        ),
        (
            "ko",
            TextDirection::LeftToRight,
            "Figma의 Auto Layout은 CSS의 Flexbox와 비슷합니다. Design System을 Storybook과 \
             맞추려면 Tokens Studio가 편리합니다.",
        ),
        (
            "he",
            TextDirection::RightToLeft,
            "אחרי השדרוג ל-Next.js 15 ה-build נכשל. הסיבה הייתה plugin של webpack, והמעבר \
             ל-Turbopack פתר את זה.\n\nעדכנו גם את Storybook ואת Playwright, והבדיקות רצות \
             ב-Chromium, ב-Firefox וב-WebKit.",
        ),
        (
            "ar",
            TextDirection::RightToLeft,
            "بعد الترقية إلى Next.js 15 فشل build. كان السبب plugin في webpack، وانتهت المشكلة \
             مع Turbopack.\n\nراجعنا أيضا إعداد Storybook و Playwright، ونشغل end-to-end test \
             على Chromium و Firefox و WebKit.",
        ),
        (
            "ru",
            TextDirection::LeftToRight,
            "После перехода на Next.js 15 сломался build. Виноват был plugin для webpack, и с \
             Turbopack всё заработало.\n\nМы поправили Storybook и Playwright и гоняем \
             end-to-end test в Chromium, Firefox и WebKit.",
        ),
        (
            "uk",
            TextDirection::LeftToRight,
            "Після переходу на Next.js 15 зламався build. Винен був plugin для webpack, а з \
             Turbopack усе запрацювало.\n\nМи також оновили Storybook і Playwright і запускаємо \
             end-to-end test у Chromium, Firefox та WebKit.",
        ),
        (
            "el",
            TextDirection::LeftToRight,
            "Το Auto Layout του Figma μοιάζει με το Flexbox της CSS. Για να συμβαδίζει το \
             Design System με το Storybook, βολεύει το Tokens Studio.",
        ),
    ];

    #[test]
    fn names_in_english_do_not_name_the_language() {
        for (language, direction, text) in DENSE {
            let metrics = measure(text);
            assert_eq!(metrics.language, Some(language), "{text}");
            assert_eq!(metrics.direction, Some(direction), "{text}");
        }
        // A number is of no script, nor is one inside a name.
        let names = "Os modelos A1, A2, A3, A4, A5, B1, B2, B3, B4 e B5 têm a mesma câmera, e a \
                     diferença de preço vem da bateria.";
        assert_eq!(language(names), Some("pt"));
        // The letters of Vietnamese are far from the others of Latin.
        let vietnamese = "Tiệm bánh ở góc phố mở cửa lúc sáu giờ, nhưng mùi bánh mì bay đến trước \
                          năm giờ. Hàng xóm của tôi giữ chìa khóa của nửa tòa nhà trong hộp bánh.";
        assert_eq!(language(vietnamese), Some("vi"));
        // A sign of Chinese has no language, wherever it is.
        for text in ["好！！！", "ＮＨＫ的节目"] {
            assert_eq!(language(text), Some("zh"), "{text}");
        }
        assert_eq!(language("Ｑ＆Ａ"), None);
    }

    /// Where words have no space between them, neither has an address.
    #[test]
    fn an_address_takes_no_more_of_a_sentence_than_itself() {
        for (expected, text) in [
            (
                "zh",
                "菜谱放在https://example.com/mianbao，有问题就写信告诉我。",
            ),
            ("zh", "昨天@小红送来一篮子桃子，我们吃了一个下午。"),
            ("ja", "写真はwww.example.comにあります。"),
            ("ja", "質問はmaria@example.comまで送ってください。"),
            ("th", "ดูสูตรได้ที่https://example.com/breadแล้วบอกเราด้วย"),
        ] {
            let metrics = measure(text);
            assert_eq!(metrics.language, Some(expected), "{text}");
            assert_eq!(
                metrics.direction,
                Some(TextDirection::LeftToRight),
                "{text}"
            );
        }
        // And all of the address goes, with what is before and after its sign.
        let address = "https://example.com/the/bread/of/the/corner/shop,www.example.com";
        for text in [
            format!("见{address}。"),
            format!("见{address}，和the.baker.of.the.corner@example.com。"),
            "见：www.example.com、www.example.org、www.example.net/the/bread。".to_owned(),
        ] {
            assert_eq!(language(&text), Some("zh"), "{text}");
        }
    }

    #[test]
    fn words_of_another_script_do_not_name_the_language() {
        for (expected, text) in [
            (
                "en",
                "The word 木漏れ日 has no equal in English: it is the light that comes through \
                 the leaves. My grandmother used to say it every spring, standing under the plum \
                 tree, and then she would ask for tea.\n\nTwo other words of hers were \
                 懐かしい, for what brings back a happy memory, and 積読, for the books that we \
                 buy and never open.",
            ),
            (
                "en",
                "The root كتب gives كتاب, a book, and مكتب, an office, and مكتبة, a library. \
                 From درس we get مدرسة, a school, and مدرس, a teacher. Learn the root first, and \
                 then the pattern of each word.",
            ),
            (
                "pt",
                "A palavra φιλία costuma ser traduzida por amizade, mas os antigos usavam o termo \
                 também para a família e para os vizinhos da mesma cidade. Já ἔρως ficava para \
                 outra conversa, quase sempre depois do jantar.",
            ),
        ] {
            let metrics = measure(text);
            assert_eq!(metrics.language, Some(expected), "{text}");
            assert_eq!(
                metrics.direction,
                Some(TextDirection::LeftToRight),
                "{text}"
            );
        }
    }

    /// The letters cannot tell a lesson of Hebrew in English from an article
    /// in Hebrew full of English names.
    #[test]
    fn a_text_shared_by_two_scripts_is_left_in_doubt() {
        let hebrew = "המכתב נמצא במגירה בחורף שעבר, ואף אחד לא יודע מי כתב אותו.";
        let greek = "Το γράμμα βρέθηκε σε ένα συρτάρι πέρσι τον χειμώνα και κανείς δεν ξέρει.";
        let english =
            "The letter was found in a drawer last winter, and nobody knows who wrote it.";
        let left = Some(TextDirection::LeftToRight);
        for (text, direction) in [
            (format!("{english}\n\n{hebrew}"), None),
            (format!("{english}\n\n{greek}"), left),
            (
                "يشبه Auto Layout في Figma خاصية Flexbox في CSS. لمزامنة Design System مع \
                 Storybook استخدم Tokens Studio."
                    .to_owned(),
                None,
            ),
            (
                "Bread is לחם. Water is מים. Milk is חלב. House is בית. Book is ספר. Door is \
                 דלת. Sun is שמש. Moon is ירח. Day is יום. Night is לילה."
                    .to_owned(),
                None,
            ),
        ] {
            let metrics = measure(&text);
            assert_eq!(metrics.language, None, "{text}");
            assert_eq!(metrics.direction, direction, "{text}");
        }
    }

    /// Mathematical letters and ligatures are of no script that whatlang
    /// knows: they are not a second script, and make no doubt.
    #[test]
    fn letters_of_no_script_are_no_doubt() {
        let left = Some(TextDirection::LeftToRight);
        let formulas = "Let 𝑓 be a function from 𝐴 to 𝐵, and let 𝑥 and 𝑦 be in 𝐴. If 𝑓(𝑥) = 𝑓(𝑦) \
                        gives 𝑥 = 𝑦, then 𝑓 is injective.\n\nFor each 𝑏 in 𝐵 there is at most one 𝑎 \
                        in 𝐴 with 𝑓(𝑎) = 𝑏.";
        let metrics = measure(formulas);
        assert_eq!(
            (metrics.language, metrics.direction),
            (Some("en"), left),
            "{formulas}"
        );
        // A ligature at the start of a line makes it no more "in another script".
        let ligature =
            "ﬁnding the right ﬁle is the ﬁrst step\n\nThe bakery on the corner opens at \
                        six, and the smell of fresh bread reaches our street long before the doors \
                        are unlocked. My neighbour keeps a spare key in a box of old tins.";
        let metrics = measure(ligature);
        assert_eq!(
            (metrics.language, metrics.direction),
            (Some("en"), left),
            "{ligature}"
        );
    }

    /// A list of titles in English may have the article's own language only in
    /// the title and in the last line: few words, and the quarter does not see
    /// them. The first line with letters says that it may be so.
    #[test]
    fn a_list_of_names_that_opens_in_another_script_is_left_in_doubt() {
        let left = Some(TextDirection::LeftToRight);
        for (text, direction) in [
            (
                "# ההרצאות הכי טובות מהכנס\n\n- The Future of the Web Platform\n- What We \
                 Learned from Ten Years of Microservices\n- Writing Documentation That People \
                 Read\n- How to Say No to a Feature\n- The Hidden Cost of Dependencies\n\nכל \
                 ההרצאות ביוטיוב.",
                None,
            ),
            (
                "# 我的书单\n\n- The Pragmatic Programmer\n- Designing Data-Intensive \
                 Applications\n- A Philosophy of Software Design\n- The Mythical Man-Month\n- \
                 Structure and Interpretation of Computer Programs\n\n都值得读两遍。",
                left,
            ),
            // An address is no line with letters.
            (
                "https://example.com/talks\n\n# ההרצאות הכי טובות מהכנס\n\n- The Future of the \
                 Web Platform\n- What We Learned from Ten Years of Microservices\n- Writing \
                 Documentation That People Read\n- How to Say No to a Feature\n- The Hidden \
                 Cost of Dependencies",
                None,
            ),
            // A line with no letters is not the first, and a tie opens in the other.
            (
                "2024\n\n12:30\n\nשלום עולם\n\n- The Future of the Web Platform\n- What We \
                 Learned from Ten Years of Microservices\n- Writing Documentation That People \
                 Read\n- How to Say No to a Feature\n- The Hidden Cost of Dependencies",
                None,
            ),
            (
                "# Hello שלום\n\n- The Future of the Web Platform\n- What We Learned from Ten \
                 Years of Microservices\n- Writing Documentation That People Read\n- How to Say \
                 No to a Feature\n- The Hidden Cost of Dependencies",
                None,
            ),
        ] {
            let metrics = measure(text);
            assert_eq!(metrics.language, None, "{text}");
            assert_eq!(metrics.direction, direction, "{text}");
        }
        // The first line with letters is the first, not a line of numbers, and a
        // title with more words in English than in the other script is in English.
        for title in ["2024\n\n12:30\n\n# The best talks", "# Hello world שלום"] {
            let text = format!(
                "{title}\n\n- The Future of the Web Platform\n- What We Learned from Ten Years \
                 of Microservices\n- Writing Documentation That People Read\n- How to Say No to \
                 a Feature\n- The Hidden Cost of Dependencies\n\nכל ההרצאות ביוטיוב."
            );
            assert_eq!(language(&text), Some("en"), "{text}");
        }
        // The same list, with its title in English, has its language.
        let english = "# The best talks of the conference\n\n- The Future of the Web Platform\n- \
                       What We Learned from Ten Years of Microservices\n- Writing Documentation \
                       That People Read\n- How to Say No to a Feature\n- The Hidden Cost of \
                       Dependencies\n\nכל ההרצאות ביוטיוב.";
        assert_eq!(language(english), Some("en"));
    }

    /// The doubt starts at a quarter of all the words, not at a fifth.
    #[test]
    fn a_fifth_of_the_words_in_another_script_is_no_doubt() {
        let english = "The bakery on the corner opens at six, and the smell of fresh bread \
                       reaches our street long before the doors are unlocked. My neighbour keeps \
                       a spare key in a box of old tins.";
        let hebrew = "המאפייה בפינה נפתחת בשש והריח של לחם טרי מגיע";
        let text = format!("{english}\n\n{hebrew}");
        assert_eq!(measure(&text).words, 44);
        let metrics = measure(&text);
        assert_eq!(metrics.language, Some("en"), "{text}");
        assert_eq!(
            metrics.direction,
            Some(TextDirection::LeftToRight),
            "{text}"
        );
    }

    /// Chinese has fewer words than letters, and whatlang goes by the letters:
    /// the contest by words is also between the Chinese or Japanese characters
    /// and the rest of the others.
    #[test]
    fn a_chinese_sentence_about_a_word_of_another_script_is_in_chinese() {
        let left = Some(TextDirection::LeftToRight);
        for (expected, text) in [
            ("zh", "希腊语的 φιλοσοφία 由 φίλος 和 σοφία 两部分组成，意思是爱智慧。"),
            (
                "zh",
                "阿拉伯语里“你好”是 السلام عليكم，回答是 وعليكم السلام。早上好说 صباح الخير，晚上好说 \
                 مساء الخير。谢谢是 شكرا جزيلا。",
            ),
            (
                "ja",
                "ギリシャ語の φιλοσοφία は φίλος と σοφία からできていて、知を愛するという意味です。\
                 いまでも大学の哲学科ではこの言葉を最初の授業で教えています。",
            ),
        ] {
            let metrics = measure(text);
            assert_eq!(metrics.language, Some(expected), "{text}");
            assert_eq!(metrics.direction, left, "{text}");
        }
        // The other way, a Greek sentence about a Chinese word is in Greek.
        let greek = "Η λέξη 哲学 στα ιαπωνικά σημαίνει φιλοσοφία, και οι φοιτητές την μαθαίνουν \
                     από το πρώτο μάθημα του πανεπιστημίου.";
        assert_eq!(language(greek), Some("el"));
        // With as many words, the characters win: three are two words.
        let metrics = measure("好好好 كتب كتاب");
        assert_eq!(metrics.direction, left);
    }

    /// Mathematical letters are of no script: they do not make a doubt, and do
    /// not compete with the characters of Japanese.
    #[test]
    fn mathematical_letters_do_not_compete_with_japanese() {
        let left = Some(TextDirection::LeftToRight);
        let attention = "# Attention の数式\n\nTransformer の Scaled Dot-Product Attention は 𝑄 と 𝐾 と 𝑉 \
                         の三つを使う。\n\n- 𝑄 : Query matrix\n- 𝐾 : Key matrix\n- 𝑉 : Value matrix\n- \
                         𝑑 : Dimension of the Key vectors\n- 𝑛 : Batch size\n- 𝑊 : Weight matrix of \
                         the Linear layer\n- 𝐿 : Cross Entropy Loss function";
        let metrics = measure(attention);
        assert_eq!(
            (metrics.language, metrics.direction),
            (None, left),
            "{attention}"
        );
    }

    #[test]
    fn a_japanese_formula_is_japanese() {
        let left = Some(TextDirection::LeftToRight);
        let metrics = measure("𝑓(𝑥) = 𝑎𝑥² + 𝑏𝑥 + 𝑐 とする。");
        assert_eq!((metrics.language, metrics.direction), (Some("ja"), left));
    }

    /// A letter of a script that whatlang does not know (Lao, Syriac) is another
    /// script all the same, and leaves a doubt.
    #[test]
    fn a_script_that_whatlang_does_not_know_is_a_doubt() {
        let english =
            "The bakery on the corner opens at six, and the smell of fresh bread reaches \
                       our street long before the doors are unlocked. My neighbour keeps a spare \
                       key in a box of old tins.";
        for (script, other) in [
            (
                "Lao",
                "ບົດຄວາມນີ້ ອະທິບາຍ ການຕັ້ງຄ່າ ລະບົບ ແລະ ວິທີ ໃຊ້ງານ ຢ່າງ ງ່າຍດາຍ ສຳລັບ ທຸກຄົນ",
            ),
            (
                "Syriac",
                "ܗܕܐ ܡܠܬܐ ܥܠ ܗܘܦܟܐ ܕܡܚܫܒܬܐ ܘܥܠ ܡܕܪܫܬܐ ܕܩܪܝܢܝܐ ܐܝܟ ܕܐܡܪ ܡܪܝܐ ܒܝܘܡܐ",
            ),
        ] {
            let text = format!("{english}\n\n{other}");
            let metrics = measure(&text);
            assert_eq!(
                (metrics.language, metrics.direction),
                (None, None),
                "{script}: {text}"
            );
        }
    }

    /// The modifier letters, the letterlike symbols and the ligatures are of no
    /// script: where they are, they are no second script.
    #[test]
    fn modifiers_symbols_and_ligatures_are_no_second_script() {
        let left = Some(TextDirection::LeftToRight);
        for (expected, text) in [
            (
                Some("uz"),
                "Oʻzbekiston Respublikasi Markaziy Osiyoda joylashgan davlat boʻlib, poytaxti \
                 Toshkent shahri hisoblanadi. Gʻarbda Turkmaniston, shimolda Qozogʻiston, \
                 janubda Afgʻoniston bilan chegaradosh, oʻrmonlari va togʻlari bilan mashhur.",
            ),
            (
                Some("en"),
                "Let ℕ ⊂ ℤ ⊂ ℚ ⊂ ℝ ⊂ ℂ be the usual sets of numbers. Then ℕ is a subset of ℝ, \
                 and the bakery on the corner opens at six, when the smell of fresh bread \
                 reaches our street long before the doors are unlocked.",
            ),
            (
                None,
                "The ofﬁce staff ﬁnished the ﬁnal ﬁle after the ﬂight; efﬁcient ﬂow of ﬁnance \
                 ﬁgures ﬁxed the ﬂaws in the ﬁrst draft, and the ﬂoor of the ﬁeld ﬂooded.",
            ),
        ] {
            let metrics = measure(text);
            assert_eq!(metrics.direction, left, "{text}");
            if expected.is_some() {
                assert_eq!(metrics.language, expected, "{text}");
            }
        }
    }

    /// Each block of the letters that are of no script, in a line of nothing
    /// else: not a word of another script, whatever their number.
    #[test]
    fn a_line_of_letters_of_no_script_is_no_doubt() {
        let english = "The bakery on the corner opens at six, and the smell of fresh bread \
                       reaches our street.";
        for pair in [
            // Modifier letters, from the start of their block and after it.
            ["ʻ", "ˈ"],
            // Letterlike symbols, from the start and from the Hebrew ones.
            ["ℝ", "ℵ"],
            // Ligatures, the first and the last.
            ["ﬀ", "ﬆ"],
            ["ﬃ", "ﬄ"],
            // Mathematical letters, the first and the last, and after the first block.
            ["𝐀", "𝟋"],
            ["𝔸", "𝕏"],
        ] {
            let line = format!("{} {} ", pair[0], pair[1]).repeat(8);
            let text = format!("{english}\n\n{line}");
            let metrics = measure(&text);
            assert_eq!(
                (metrics.language, metrics.direction),
                (Some("en"), Some(TextDirection::LeftToRight)),
                "{text}"
            );
        }
    }

    /// The doubt counts the words of all the other scripts, not only those of
    /// the one that wins among them.
    #[test]
    fn the_words_of_all_the_other_scripts_make_a_doubt() {
        let english =
            "The bakery on the corner opens at six, and the smell of fresh bread reaches \
                       our street long before the doors are unlocked.";
        let text = format!("{english}\n\nφίλος σοφία λόγος κόσμος φύσις 学习朋友图书馆长");
        let metrics = measure(&text);
        assert_eq!(
            (metrics.language, metrics.direction),
            (None, Some(TextDirection::LeftToRight))
        );
    }

    /// The script of the doubt is that of the winner among the others, as the
    /// language would be.
    #[test]
    fn the_direction_in_doubt_is_that_of_the_winner_among_the_others() {
        let english =
            "The bakery on the corner opens at six, and the smell of fresh bread reaches \
                       our street long before the doors are unlocked.";
        let text = format!("{english}\n\n学习朋友图书馆长 המאפייה בפינה נפתחת");
        let metrics = measure(&text);
        assert_eq!(
            (metrics.language, metrics.direction),
            (None, Some(TextDirection::LeftToRight))
        );
    }

    /// The ordinals of Portuguese and Spanish are Latin letters.
    #[test]
    fn the_ordinal_signs_are_latin() {
        let text = "Veja o nº 3 e o nº 4, depois o nº 5 e o nº 6: nº 7, nº 8, nº 9 e nº 10 \
                    da coleção; nº 11, nº 12, nº 13.";
        let metrics = measure(text);
        assert_eq!(
            (metrics.language, metrics.direction),
            (Some("pt"), Some(TextDirection::LeftToRight)),
            "{text}"
        );
    }

    /// Letters of the other script may be more than the Latin ones and still
    /// be fewer words: whatlang reads only the letters of the script that wins.
    #[test]
    fn the_letters_of_the_smaller_script_do_not_choose_the_script() {
        let words =
            "Is it so, or is it me? I am up to it, as we go on to do it so as to be in it, \
                     if it is to be so. It is, as I am.";
        let arabic = "الاستقلالية المؤسساتية الاستراتيجية الدبلوماسية";
        let metrics = measure(&format!("{words}\n\n{arabic} {arabic}"));
        assert_eq!(metrics.direction, Some(TextDirection::LeftToRight));
    }

    /// The Latin of Romanian, Turkish and the Americas goes beyond the first
    /// blocks, and a letter of it is not a word of another script.
    #[test]
    fn the_latin_letters_beyond_the_first_blocks_are_latin() {
        let romanian = "Șoseaua țării șerpuiește printre șanțuri; țăranii șterg țarcurile și \
                        șezătorile, iar șoferii știu că șoapta țânțarilor ține șapte ceasuri, \
                        țesută de șaisprezece țigani șireți.";
        let metrics = measure(romanian);
        assert_eq!(metrics.language, Some("ro"), "{romanian}");
        assert_eq!(
            metrics.direction,
            Some(TextDirection::LeftToRight),
            "{romanian}"
        );
    }

    /// A digit ends a word of its script in the contest, and a letter of the
    /// other script that goes does not glue two words.
    #[test]
    fn a_digit_between_letters_makes_two_words_in_the_contest() {
        let hebrew = "המאפייה בפינה נפתחת בשש והריח של לחם טרי";
        let text =
            format!("{hebrew}\n\nbread2butter bread2butter bread2butter bread2butter bread2butter");
        let metrics = measure(&text);
        assert_eq!(
            (metrics.language, metrics.direction),
            (None, None),
            "{text}"
        );
    }

    /// A sign has no language, even one that whatlang counts in a script.
    #[test]
    fn a_sign_alone_is_no_word_of_a_script() {
        let english = "The bakery on the corner opens at six, and the smell of fresh bread \
                       reaches our street long before the doors are unlocked.";
        let text = format!("{english}\n\n{}", "।".repeat(300));
        let metrics = measure(&text);
        assert_eq!(metrics.language, Some("en"), "{text}");
    }

    /// The codes come from the tables of ISO 639: the two letters of the
    /// three that whatlang knows a language by. Mandarin and Iranian Persian
    /// have none of their own, and take those of Chinese and Persian.
    #[test]
    fn every_language_has_its_subtag() {
        let expected = "epo eo, eng en, rus ru, cmn zh, spa es, por pt, ita it, ben bn, fra fr, \
             deu de, ukr uk, kat ka, ara ar, hin hi, jpn ja, heb he, yid yi, pol pl, \
             amh am, jav jv, kor ko, nob nb, dan da, swe sv, fin fi, tur tr, nld nl, \
             hun hu, ces cs, ell el, bul bg, bel be, mar mr, kan kn, ron ro, slv sl, \
             hrv hr, srp sr, mkd mk, lit lt, lav lv, est et, tam ta, vie vi, urd ur, \
             tha th, guj gu, uzb uz, pan pa, aze az, ind id, tel te, pes fa, mal ml, \
             ori or, mya my, nep ne, sin si, khm km, tuk tk, aka ak, zul zu, sna sn, \
             afr af, lat la, slk sk, cat ca, tgl tl, hye hy, cym cy";
        let found: Vec<String> = Lang::all()
            .iter()
            .map(|&language| format!("{} {}", language.code(), subtag(language)))
            .collect();
        assert_eq!(found.join(", "), expected);
    }

    // --- The direction -------------------------------------------------------

    #[test]
    fn the_direction_is_that_of_the_script() {
        let left = Some(TextDirection::LeftToRight);
        let right = Some(TextDirection::RightToLeft);
        for (text, expected) in [
            ("Olá", left),
            ("Привет", left),
            ("角のパン屋", left),
            ("المخبز في الزاوية يفتح في السادسة", right),
            ("המאפייה בפינה נפתחת בשש", right),
            // Most of the text decides, not its first word.
            ("WordPress: המאפייה בפינה נפתחת בשש", right),
            ("The word שלום means peace", left),
            ("", None),
            ("123 ♥ «» ©", None),
            ("```\ncode\n```", None),
        ] {
            assert_eq!(measure(text).direction, expected, "{text}");
        }
    }

    /// When whatlang knows a new script, this says to look at its direction.
    #[test]
    fn the_scripts_written_to_the_left_are_two() {
        assert_eq!(Script::all().len(), 25);
        let to_the_left: Vec<&Script> = Script::all()
            .iter()
            .filter(|&&script| direction(script) == TextDirection::RightToLeft)
            .collect();
        assert_eq!(to_the_left, [&Script::Arabic, &Script::Hebrew]);
    }

    // --- Whole texts ---------------------------------------------------------

    #[test]
    fn a_whole_article() {
        let markdown = "## A `lista`\n\nO programa conta as linhas do arquivo e não guarda \
                        nenhuma delas, porque a memória também acaba.[^1]\n\n\
                        ```rust\nlet lines = count(&path)?;\n```\n\n\
                        | Versão | Tempo |\n| - | - |\n| antiga | 3,1 s |\n\n\
                        [^1]: Quase sempre.";
        assert_eq!(
            measure(markdown),
            Metrics {
                plain_text: "A lista\n\
                             O programa conta as linhas do arquivo e não guarda nenhuma delas, \
                             porque a memória também acaba.\n\
                             let lines = count(&path)?;\n\
                             Versão Tempo\n\
                             antiga 3,1 s\n\
                             Quase sempre."
                    .to_owned(),
                words: 2 + 17 + 2 + 3 + 2,
                code_words: 3,
                language: Some("pt"),
                direction: Some(TextDirection::LeftToRight),
            }
        );
        let japanese = measure(JAPANESE);
        assert_eq!(japanese.language, Some("ja"));
        assert_eq!((japanese.words, japanese.code_words), (63, 0));
        assert_eq!(measure(PORTUGUESE).words, 97);
        assert_eq!(measure(ENGLISH).words, 103);
        assert_eq!(measure(""), Metrics::default());
        assert_eq!(measure(" \n\n* * *\n"), Metrics::default());
    }

    // --- Hostile and odd input -----------------------------------------------

    #[test]
    fn odd_characters_are_only_text() {
        check_plain(
            "a\0b \u{202e}c\u{202c} \u{200f}d e\u{301}\u{301}",
            "a\u{fffd}b \u{202e}c\u{202c} \u{200f}d e\u{301}\u{301}",
        );
        // A space that does not break a line, or has a width of its own.
        check_plain("10\u{a0}km, 漢\u{3000}字", "10\u{a0}km, 漢\u{3000}字");
        for (text, words) in [
            ("\0", 0),
            ("a\0b", 1),
            ("\u{200f}\u{200e} \u{202e}", 0),
            ("\u{200f}a\u{200e}", 1),
            ("\u{301}\u{301}", 0),
            ("👩\u{200d}👩\u{200d}👧 a", 1),
            ("a\u{200b}b", 2),
            ("\u{fffd}", 0),
        ] {
            assert_eq!(measure(text).words, words, "{text:?}");
        }
    }

    /// Each text takes minutes, or overflows the stack, when something here
    /// reads it in more than linear time or by recursion. The quotes and the
    /// lists are deep on one line only: with many lines under them the time of
    /// the parser is not linear, and [`measure`] says who limits it.
    #[test]
    fn hostile_sizes_take_linear_time() {
        const SIZE: usize = 512 * 1024;
        for (piece, size) in [
            (PORTUGUESE, 8 * 1024 * 1024),
            ("a", SIZE),
            (" ", SIZE),
            ("漢", SIZE),
            ("\u{ad}", SIZE),
            ("**a", SIZE),
            ("*a **b ", SIZE),
            ("[", SIZE),
            ("[a](", SIZE),
            ("![a", SIZE),
            ("![a](b) ", SIZE),
            ("`", SIZE),
            ("<sub>", SIZE),
            ("a[^1]", SIZE),
            ("| a ", SIZE),
            ("> ", SIZE),
            ("1. ", SIZE),
            ("- a\n", SIZE),
            ("\\", SIZE),
            ("&amp;", SIZE),
            ("&", SIZE),
        ] {
            measure(&piece.repeat(size / piece.len()));
        }
        // A table with many columns and many short rows, which the parser
        // fills with empty cells.
        let columns = SIZE / 8;
        measure(&format!(
            "{}\n{}\n{}",
            "|a".repeat(columns),
            "|-".repeat(columns),
            "|b\n".repeat(columns)
        ));
        // The same, in a block of HTML.
        for piece in [
            "<",
            "<a",
            "<a ",
            "<a \"",
            "<a b=\"",
            "<td>",
            "<pre>",
            "<script>",
            "</script>",
            "<!--",
            "-->",
            "&",
            "&amp;",
            "&#",
            "<img alt=",
            "<img alt=\"a\">",
            " ",
            "=",
            "<a =",
        ] {
            measure(&format!("<div>{}", piece.repeat(SIZE / piece.len())));
        }
    }

    #[test]
    fn no_text_breaks_it() {
        const PIECES: [&str; 48] = [
            "a",
            "word",
            "é",
            "漢字",
            "ไทย",
            " ",
            "\n",
            "\n\n",
            "\n    ",
            "\u{a0}",
            "\u{ad}",
            "\0",
            "\u{200f}",
            "*",
            "**",
            "_",
            "`",
            "```",
            "~~",
            "# ",
            "- ",
            "1. ",
            "> ",
            "| ",
            "\n| - | - |\n",
            "[",
            "]",
            "(",
            ")",
            "](x)",
            "![",
            "[^1]",
            "\n[^1]: ",
            "\\",
            "&",
            "&amp;",
            "&#42;",
            "<",
            ">",
            "<br>",
            "<code>",
            "</code>",
            "<table><tr><td>",
            "</td></tr></table>",
            "<pre>",
            "<!--",
            "-->",
            "<img alt=\"b\">",
        ];
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..2_000 {
            let mut markdown = String::new();
            for _ in 0..20 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let piece = usize::try_from(seed >> 33).unwrap() % PIECES.len();
                write!(markdown, "{}", PIECES[piece]).unwrap();
            }
            let metrics = measure(&markdown);
            let text = &metrics.plain_text;
            assert_eq!(text.trim_end_matches([' ', '\n']), text, "{markdown:?}");
            assert!(!text.contains(['\0', '\u{ad}']), "{markdown:?}");
            // Every word counted is in the plain text.
            let mut all = Words::default();
            text.chars().for_each(|char| all.read(char));
            assert!(
                metrics.words.max(metrics.code_words) <= all.total(),
                "{markdown:?}: {text:?}"
            );
        }
    }
}
