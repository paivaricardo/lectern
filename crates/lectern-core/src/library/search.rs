// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The search over `items_fts`: the user's query made safe for FTS5, ranked
//! by `bm25` with the title first, in one section or in the whole library, a
//! page at a time. Written by TAR-055.
//!
//! A search runs once and keeps the ids of all that it found, in order; each
//! page reads its items from them, while the library changes or not:
//!
//! ```
//! use lectern_core::library::connection::Library;
//! use lectern_core::library::search::{search, Query, Results, Scope};
//! use lectern_core::library::types::{Item, View};
//! use lectern_core::library::LibraryError;
//!
//! async fn first_page(
//!     library: &Library,
//!     typed: &str,
//! ) -> Result<Option<(Results, Vec<Item>)>, LibraryError> {
//!     let Some(query) = Query::new(typed) else {
//!         return Ok(None); // Nothing to look for: the section stays.
//!     };
//!     library
//!         .call(move |connection| {
//!             let scope = Scope::Section(View::Archive);
//!             let results = search(connection, scope, &query)?;
//!             let page = results.page(connection, 0, 50)?;
//!             Ok(Some((results, page)))
//!         })
//!         .await
//! }
//!
//! async fn next_page(library: &Library, results: &Results) -> Result<Vec<Item>, LibraryError> {
//!     let results = results.clone();
//!     library
//!         .call(move |connection| results.page(connection, 50, 50))
//!         .await
//! }
//! ```
//!
//! The index does not match a word without the vowel signs of Arabic and Hebrew
//! to the same one with them, a plain letter to "đ", "ł" or "ø", nor the usual
//! letters to full-width ones and ligatures; curly quotes make no phrase; and
//! for an address there is [`items::find_by_url`], as the index has only the
//! domain.
//!
//! A call cannot be stopped, and the others wait for it. So whoever searches
//! while a person types waits for a pause, and for the answer of one search
//! before it asks for the next.

use std::fmt;

use rusqlite::{params, Connection};
use serde_json::Value;

use super::types::{Item, ItemId, View};
use super::{items, LibraryError};

/// What a person typed, ready to search.
///
/// An item is found when it has every word, in any order and in any of the
/// columns of the index. Nothing typed is an error, and nothing in it is
/// syntax but the double quotes:
///
/// - A word is the beginning of one: "read" finds "reading". A mark of ASCII
///   after it closes it, as no word has one at its end: "C++" and "C#" are the
///   word "c", and not all that begins with it. A `*` does not, as people use
///   it for what comes after.
/// - A text in double quotes is a phrase: its words are together, in that
///   order, and whole. While the second quote is missing the person is still
///   typing, so the last word is the beginning of one, as outside the quotes.
/// - The whole word counts more: for "art", "The art of war" comes before "An
///   article about cats".
/// - The index knows only letters and digits, and any other character parts two
///   words. Inside a word, such as "guarda-chuva", "d'água" or "example.org",
///   the parts are a phrase whose last one is the beginning of a word.
///
/// Letters are compared without their case and their accents, both ways. The
/// Chinese and Japanese scripts have no space between words, so there the
/// index has each run of characters as one word, and only its beginning is
/// found.
///
/// Only the first 100 characters are looked for, after the blanks that come
/// before them, and a word that repeats counts once.
#[derive(Clone, PartialEq, Eq)]
pub struct Query {
    /// An expression of FTS5 with each word as it is or as the beginning of
    /// one. The items are the same as with the beginning alone, but `bm25` adds
    /// up what the two are worth, and the one that fewer items have, the word
    /// itself, is worth more.
    whole_first: String,
    /// An expression of FTS5 with each word only as the beginning of one, for
    /// when the other finds nothing. Between its phrases is only a space: it is
    /// an AND that forgives. FTS5 may find no word in what is a letter for
    /// Rust, such as "ⓐ": then this AND goes on without that phrase, while a
    /// written one, which an OR needs, finds nothing.
    expression: String,
}

impl Query {
    /// `None` when `typed` has nothing to look for: no letter and no digit.
    pub fn new(typed: &str) -> Option<Self> {
        let typed: String = typed
            .chars()
            // Nobody sees them: they only guide the line breaks, and the index
            // has none.
            .filter(|c| !matches!(c, '\u{ad}' | '\u{2060}' | '\u{feff}'))
            // A NUL would end the expression for SQLite.
            .map(|c| if c == '\0' { ' ' } else { c })
            .skip_while(|c| c.is_whitespace())
            .take(LONGEST)
            .collect();
        let mut phrases: Vec<Phrase> = Vec::new();
        let mut add = |text: &str, beginning: bool| {
            phrases.extend(phrase(text, beginning).filter(|phrase| !phrases.contains(phrase)));
        };
        // Every second section is between quotes, the last one too when its
        // closing quote is missing. So no section has a quote in it.
        let mut sections = typed.split('"').enumerate().peekable();
        while let Some((place, section)) = sections.next() {
            if place % 2 == 0 {
                for word in section.split_whitespace() {
                    add(word, true);
                }
            } else {
                add(section, sections.peek().is_none());
            }
        }
        let joined = |write: fn(&Phrase) -> String, between: &str| {
            Vec::from_iter(phrases.iter().map(write)).join(between)
        };
        (!phrases.is_empty()).then(|| Self {
            whole_first: joined(Phrase::whole_first, " AND "),
            expression: joined(Phrase::expression, " "),
        })
    }
}

/// How many characters of what is typed are looked for: enough for a long
/// title. Each word costs a walk over the index, so the rest of a text pasted
/// by mistake is left out; it could only make the results fewer.
const LONGEST: usize = 100;

/// Words that are together, and in that order.
#[derive(PartialEq)]
struct Phrase {
    /// With no double quote in it.
    text: String,
    /// Whether the last word may be only the beginning of one.
    open: bool,
}

impl Phrase {
    /// The phrase for FTS5, where nothing between double quotes is syntax.
    fn expression(&self) -> String {
        let star = if self.open { "*" } else { "" };
        format!("\"{}\"{star}", self.text)
    }

    /// The same, and the one with whole words too when it is another.
    fn whole_first(&self) -> String {
        if self.open {
            format!("(\"{0}\" OR \"{0}\"*)", self.text)
        } else {
            self.expression()
        }
    }
}

/// The words of `text`, which has no double quote, as a phrase whose last one
/// may be only the `beginning` of a word. `None` without any word.
fn phrase(text: &str, beginning: bool) -> Option<Phrase> {
    let closed = text
        .trim_end_matches('*')
        .ends_with(|c: char| c.is_ascii() && !c.is_ascii_alphanumeric());
    text.contains(char::is_alphanumeric).then(|| Phrase {
        text: text.to_owned(),
        open: beginning && !closed,
    })
}

impl fmt::Debug for Query {
    /// Without what was typed, which must reach no log.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Query").finish_non_exhaustive()
    }
}

/// The weight of each column of `items_fts`, in the order the schema has
/// them: how many mentions in the text one mention there is worth, in an
/// article as long.
///
/// They are far apart because `bm25` also divides by the length: with 100 for
/// the title, an article eight times longer than the others would come after
/// one that has the word 17 times in its text. With 1,000, it takes 161.
///
/// The tests hold their order, and that the title is far above the text, not the
/// exact values.
const TITLE: f64 = 1_000.0;
const AUTHOR: f64 = 200.0;
const DESCRIPTION: f64 = 50.0;
const DOMAIN: f64 = 10.0;
const BODY: f64 = 1.0;
const TAGS: f64 = 500.0;

/// Where a search looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Every item of the library: archived or not, in a folder or not, and of
    /// any origin.
    Library,
    /// The items of one section, the same that [`items::list`] has in it.
    Section(View),
}

impl Scope {
    /// Which items it holds, as [`items::filter`] says it: a condition on
    /// `items`, and the value of its parameter `?1`, if it has one.
    fn filter(self) -> (&'static str, i64) {
        match self {
            Self::Library => ("true", 0),
            Self::Section(view) => items::filter(view),
        }
    }
}

/// What a search found: every item, the best first, as it was then.
///
/// The score of an item depends on the whole library (how many items have the
/// word, how long the texts are), so any write moves them all, and a place in
/// the order would repeat an item or skip one on the next page. This keeps the
/// order still instead, as ids: cheap to clone into the call of each page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Results {
    scope: Scope,
    items: Vec<ItemId>,
}

/// The items of `scope` that have what was typed, the best first. Two items as
/// good as each other are in the order of the lists, the one saved last first.
pub fn search(
    connection: &Connection,
    scope: Scope,
    query: &Query,
) -> Result<Results, LibraryError> {
    let mut items = matches(connection, scope, &query.whole_first)?;
    if items.is_empty() {
        items = matches(connection, scope, &query.expression)?;
    }
    Ok(Results { scope, items })
}

/// The items of `scope` that an expression of FTS5 finds, the best first.
fn matches(
    connection: &Connection,
    scope: Scope,
    expression: &str,
) -> Result<Vec<ItemId>, LibraryError> {
    let (filter, argument) = scope.filter();
    let mut statement = connection.prepare_cached(&ranked(filter))?;
    let items = statement.query_map(params![argument, expression], |row| row.get(0))?;
    Ok(items.collect::<rusqlite::Result<_>>()?)
}

/// The query of [`matches`].
///
/// The join is a `CROSS JOIN` for SQLite to keep its order: beginning with the
/// items of a folder or a tag, it would run the whole search for each one. And
/// it is `NOT INDEXED` for SQLite to find each item by its id: with an index of
/// the section, and statistics that say it holds few items, it would walk the
/// whole section for each one found. With `NOT INDEXED` a plain `JOIN` gets the
/// same plan today, as a table that can only be scanned or found by its id is
/// never worth the outer loop; the `CROSS JOIN` keeps the order should that
/// change, and no test can tell them apart.
fn ranked(filter: &str) -> String {
    format!(
        "SELECT items.id
         FROM items_fts CROSS JOIN items NOT INDEXED ON items.id = items_fts.rowid
         WHERE items_fts MATCH ?2 AND {filter}
         ORDER BY
             bm25(
                 items_fts, {TITLE:?}, {AUTHOR:?}, {DESCRIPTION:?}, {DOMAIN:?}, {BODY:?}, {TAGS:?}
             ),
             items.saved_at DESC, items.id DESC"
    )
}

impl Results {
    /// How many items the search found.
    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// The items from the place `start` on, from 0, at most `limit` of them.
    ///
    /// An item that was deleted or left the scope since the search is not in
    /// its page, which is then shorter, and may even be empty: the results end
    /// where `start` reaches [`Self::count`]. One that came in since is not
    /// here until the next search.
    pub fn page(
        &self,
        connection: &Connection,
        start: usize,
        limit: usize,
    ) -> Result<Vec<Item>, LibraryError> {
        let ids = self.items.iter().skip(start).take(limit);
        let ids = Value::from_iter(ids.map(|id| id.0)).to_string();
        let (filter, argument) = self.scope.filter();
        let mut statement = connection.prepare_cached(&listed(filter))?;
        let items = statement.query_map(params![argument, ids], items::from_row)?;
        Ok(items.collect::<rusqlite::Result<_>>()?)
    }
}

/// The query of [`Results::page`], with the join of [`ranked`]. Here the list
/// of ids is small and `json_each` is costed the same for any length, so even
/// with an index of `items` SQLite looks each item up by its id; `NOT INDEXED`
/// only says so in the query, and no test can tell the two apart.
fn listed(filter: &str) -> String {
    format!(
        "SELECT {}
         FROM json_each(?2) AS listed CROSS JOIN items NOT INDEXED ON items.id = listed.value
         WHERE {filter}
         ORDER BY listed.key",
        items::COLUMNS
    )
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use rusqlite::Transaction;

    use super::*;
    use crate::instapaper::types::{self as remote, BookmarkId};
    use crate::library::content;
    use crate::library::folders;
    use crate::library::items::NewItem;
    use crate::library::schema::migrations;
    use crate::library::tags;
    use crate::library::types::{
        Content, ContentSource, FolderId, Origin, Progress, Residence, TagId,
    };
    use crate::testing::logged;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A library in memory at the latest schema, with the foreign keys on,
    /// as the connection opens one.
    fn library() -> Result<Connection, Box<dyn std::error::Error>> {
        let mut connection = Connection::open_in_memory()?;
        connection.pragma_update(None, "foreign_keys", true)?;
        migrations().to_latest(&mut connection)?;
        Ok(connection)
    }

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    /// An article saved at `second` with a title.
    fn article(second: i64, title: &str) -> NewItem {
        NewItem {
            title: Some(title.to_owned()),
            ..NewItem::new(Origin::Url, Residence::Local, at(second))
        }
    }

    /// A library with an article for each title, the ids from 1 on.
    fn titled(titles: &[&str]) -> Result<Connection, Box<dyn std::error::Error>> {
        let connection = library()?;
        for title in titles {
            items::upsert(&connection, &article(0, title))?;
        }
        Ok(connection)
    }

    /// The places, from 0, of the titles that `typed` finds; `None` when
    /// there is nothing to look for.
    fn found(titles: &[&str], typed: &str) -> Result<Option<Vec<usize>>, LibraryError> {
        let connection = titled(titles).map_err(|_| LibraryError::Closed)?;
        let Some(query) = Query::new(typed) else {
            return Ok(None);
        };
        let ids = search(&connection, Scope::Library, &query)?.items;
        let mut places = Vec::from_iter(ids.iter().map(|id| usize::try_from(id.0).unwrap() - 1));
        places.sort_unstable();
        Ok(Some(places))
    }

    /// Checks which titles each text finds: those with a `true`.
    fn check<const N: usize>(titles: [&str; N], cases: &[(&str, [bool; N])]) -> TestResult {
        for (typed, expected) in cases {
            let expected = (0..N).filter(|place| expected[*place]).collect::<Vec<_>>();
            assert_eq!(found(&titles, typed)?, Some(expected), "{typed}");
        }
        Ok(())
    }

    const YES: bool = true;
    const NO: bool = false;

    // --- What is typed -------------------------------------------------------

    /// Every sequence of up to three of these is searched.
    #[test]
    fn nothing_typed_is_an_error() -> TestResult {
        const PIECES: [&str; 25] = [
            "\"", "*", "-", "+", "(", ")", ":", "^", "{", "}", ",", "'", ".", "\\", "%", "\0", " ",
            "a", "é", "5", "NEAR", "AND", "NOT", "title", "🎉",
        ];
        let connection = titled(&["a near and not title 5 é"])?;
        let mut statement =
            connection.prepare("SELECT count(*) FROM items_fts WHERE items_fts MATCH ?1")?;
        let mut check = |typed: &str| -> TestResult {
            let Some(query) = Query::new(typed) else {
                // Only a text with no letter and no digit has nothing to find.
                assert!(!typed.contains(char::is_alphanumeric), "{typed:?}");
                return Ok(());
            };
            for expression in [&query.whole_first, &query.expression] {
                statement
                    .query_row([expression], |row| row.get::<_, i64>(0))
                    .map_err(|error| format!("{typed:?}: {error}"))?;
            }
            Ok(())
        };
        for first in PIECES {
            check(first)?;
            for second in PIECES {
                check(&format!("{first}{second}"))?;
                for third in PIECES {
                    check(&format!("{first}{second}{third}"))?;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn the_syntax_of_fts5_is_only_text() -> TestResult {
        check(
            [
                "Reading on a near planet",
                "Title and author",
                "Another one",
            ],
            &[
                // Words, whatever they mean to FTS5.
                ("NEAR", [YES, NO, NO]),
                ("reading NEAR planet", [YES, NO, NO]),
                ("near(planet)", [YES, NO, NO]),
                // With no space, the parts of a word are together.
                ("NEAR(reading planet)", [NO, NO, NO]),
                ("title AND author", [NO, YES, NO]),
                ("title OR author", [NO, NO, NO]),
                ("title NOT author", [NO, NO, NO]),
                ("another NOT author", [NO, NO, NO]),
                // No column, no first word of one, and no word left out.
                ("title:author", [NO, NO, NO]),
                ("title:and", [NO, YES, NO]),
                ("{title body}:another", [NO, NO, NO]),
                ("^one", [NO, NO, YES]),
                ("-author", [NO, YES, NO]),
                ("title -author", [NO, YES, NO]),
                ("(title) + author", [NO, YES, NO]),
            ],
        )
    }

    #[test]
    fn every_word_is_the_beginning_of_one() -> TestResult {
        check(
            ["Reading walnut desks", "A desk to read at", "Walnuts"],
            &[
                ("read", [YES, YES, NO]),
                ("read desk", [YES, YES, NO]),
                // In any order, and all of them.
                ("desk read", [YES, YES, NO]),
                ("walnut", [YES, NO, YES]),
                ("walnut read", [YES, NO, NO]),
                // Any white space parts them.
                ("  walnut \t\n read  ", [YES, NO, NO]),
                ("desks\treading", [YES, NO, NO]),
                ("desks\u{3000}reading", [YES, NO, NO]),
                ("desks\u{a0}reading", [YES, NO, NO]),
                ("READ", [YES, YES, NO]),
                // Only the beginning.
                ("ding", [NO, NO, NO]),
                // A mark after it closes the word, but for the `*`.
                ("read,", [NO, YES, NO]),
                ("read.", [NO, YES, NO]),
                ("read*", [YES, YES, NO]),
                ("read**", [YES, YES, NO]),
                ("read,*", [NO, YES, NO]),
            ],
        )
    }

    #[test]
    fn a_quoted_text_is_a_phrase() -> TestResult {
        check(
            ["The walnut desk", "Desk of walnut", "A walnut desktop"],
            &[
                ("walnut desk", [YES, YES, YES]),
                // Together, in that order, and whole words.
                ("\"walnut desk\"", [YES, NO, NO]),
                ("\"walnut\"", [YES, YES, YES]),
                ("\"desk\"", [YES, YES, NO]),
                ("\"walnut desk", [YES, NO, YES]),
                // The word is over once a space follows it.
                ("\"walnut desk ", [YES, NO, NO]),
                ("\"walnut ", [YES, YES, YES]),
                // The first word is whole, even while the phrase is open.
                ("\"wal desk", [NO, NO, NO]),
                // With words around it.
                ("the \"walnut desk\"", [YES, NO, NO]),
                ("\"walnut desk\" the", [YES, NO, NO]),
                ("the\"walnut desk\"", [YES, NO, NO]),
                ("\"the walnut\" \"desk\"", [YES, NO, NO]),
                // Quotes with nothing inside, doubled or left over.
                ("\"\" desk", [YES, YES, YES]),
                ("\"\"walnut desk\"\"", [YES, YES, YES]),
                ("walnut desk\"", [YES, YES, YES]),
                ("walnut \"\"\" desk", [YES, YES, YES]),
            ],
        )
    }

    #[test]
    fn there_may_be_nothing_to_look_for() {
        for typed in [
            "", " ", "\t\n", "\"", "\"\"", "\" \"", "*", "++", "-- ...", "(:)", "\0", "🎉",
            "\u{3000}", "。",
        ] {
            assert_eq!(Query::new(typed), None, "{typed:?}");
        }
        for typed in ["a", "5", "é", "東", "🎉 a", "\"a", "\0a"] {
            assert!(Query::new(typed).is_some(), "{typed:?}");
        }
    }

    /// A word that is only marks is not looked for, and does not hide what
    /// the others find.
    #[test]
    fn marks_alone_leave_the_other_words_in_peace() -> TestResult {
        check(
            ["Rust & GTK: the basics", "Rust"],
            &[
                ("rust &", [YES, YES]),
                ("& rust", [YES, YES]),
                ("rust & gtk", [YES, NO]),
                ("rust - the 🎉 basics ...", [YES, NO]),
                ("rust \"&\" gtk", [YES, NO]),
                // A letter in a circle is one to Rust, and a mark to FTS5.
                ("ⓐ rust", [YES, YES]),
                ("rust ⓐ", [YES, YES]),
                // A NUL is a space.
                ("rust\0gtk", [YES, NO]),
                ("\0rust\0", [YES, YES]),
            ],
        )
    }

    /// The 100th character is looked for and the 101st is not: with a limit of
    /// 99 the word "w" is gone, and with 101 it is "wa".
    #[test]
    fn the_hundredth_character_is_the_last_one_looked_for() -> TestResult {
        let filler = format!("{} ", "b ".repeat(49));
        assert_eq!(filler.chars().count(), 99);
        let at_the_limit = Query::new(&format!("{filler}w")).ok_or("nothing")?;
        let cut = Query::new(&format!("{filler}wa")).ok_or("nothing")?;
        let before = Query::new(&filler).ok_or("nothing")?;
        assert_eq!(at_the_limit.whole_first, cut.whole_first);
        assert_ne!(at_the_limit.whole_first, before.whole_first);
        assert!(at_the_limit.whole_first.contains("\"w\""));
        assert!(!at_the_limit.whole_first.contains("\"wa\""));
        Ok(())
    }

    /// Each word costs a walk over the index, so only the beginning of a long
    /// text is looked for, and a word that repeats counts once.
    #[test]
    fn a_long_text_is_looked_for_by_its_beginning() -> TestResult {
        // A long title, pasted, is found, and what follows it is not read.
        let title = "The unreasonable effectiveness of mathematics in the natural sciences";
        let after = format!("{title} and in another place that this article knows nothing of");
        check([title, "Mathematics"], &[(title, [YES, NO])])?;
        assert_eq!(found(&[title], &after)?, Some(vec![]));
        let long = format!("{title} {title} {}", "zebra ".repeat(1_600));
        assert_eq!(found(&[title], &long)?, Some(vec![0]));

        // They are characters, and not bytes: 60 of these are 120 or 240.
        for letter in ["é", "𐐷"] {
            let word = letter.repeat(60);
            let both = format!("{word} walnut");
            check([&both, &word], &[(&both, [YES, NO])])?;
        }
        // What nobody sees takes no place, and neither do the blanks before
        // the first word.
        for nothing in ["\u{ad}", "\u{feff}", " ", "\n", "\u{a0}", "\0", " \u{2060}"] {
            let typed = nothing.repeat(200) + "mathematics";
            assert_eq!(
                found(&[title, "Oak"], &typed)?,
                Some(vec![0]),
                "{nothing:?}"
            );
        }

        // The cut may fall inside a word or a phrase: what is left of them is
        // the beginning of one.
        let word = "é".repeat(120);
        assert_eq!(found(&[&word], &"e".repeat(10_000))?, Some(vec![0]));
        let phrase = format!("\"{title} {title} {title}\"");
        let twice = format!("{title} {title}");
        assert_eq!(found(&[&twice, title], &phrase)?, Some(vec![0]));

        // Thousands of words are as many as fit.
        for typed in [
            Vec::from_iter((0..5_000).map(|n| n.to_string())).join(" "),
            "a-".repeat(5_000),
            "\"".repeat(10_001),
            "\"a".repeat(5_000),
            "a ".repeat(5_000),
            "🎉".repeat(10_000) + "a",
        ] {
            let query = Query::new(&typed);
            assert!(query.is_none_or(|query| {
                query.expression.len() < 400 && query.whole_first.len() < 1_000
            }));
            found(&[title], &typed)?;
        }
        Ok(())
    }

    #[test]
    fn a_word_that_repeats_counts_once() {
        let once = Query::new("new york \"new york\"");
        assert!(once.is_some());
        assert_eq!(Query::new("new york new \"new york\" york"), once);
        // These are not the same: one is whole, one is the beginning.
        assert_ne!(Query::new("york york!"), Query::new("york"));
    }

    // --- The words -----------------------------------------------------------

    #[test]
    fn accents_and_case_do_not_matter() -> TestResult {
        // The second one has its accent as a character of its own.
        let titles = ["Um café em São Tomé", "Cafe\u{301}", "The cafe", "AÇÃO"];
        check(
            titles,
            &[
                ("café", [YES, YES, YES, NO]),
                ("cafe", [YES, YES, YES, NO]),
                ("CAFÉ", [YES, YES, YES, NO]),
                ("cafe\u{301}", [YES, YES, YES, NO]),
                ("caf", [YES, YES, YES, NO]),
                ("sao tome", [YES, NO, NO, NO]),
                ("\"são tomé\"", [YES, NO, NO, NO]),
                ("\"SAO TOME\"", [YES, NO, NO, NO]),
                ("acao", [NO, NO, NO, YES]),
                ("ação", [NO, NO, NO, YES]),
                // The accent on its own is in the word, not a mark after it.
                ("aça\u{303}", [NO, NO, NO, YES]),
            ],
        )?;
        // Vietnamese has two accents in one character.
        check(
            ["Hà Nội", "Hanoi"],
            &[
                ("ha noi", [YES, NO]),
                ("hà nội", [YES, NO]),
                ("nô\u{323}i", [YES, NO]),
            ],
        )?;
        // These letters have no accent to lose.
        check(
            ["Smørrebrød", "Straße"],
            &[
                ("smørre", [YES, NO]),
                ("SMØRRE", [YES, NO]),
                ("smorre", [NO, NO]),
                ("straße", [NO, YES]),
                ("strasse", [NO, NO]),
            ],
        )
    }

    /// What the module says that it does not match, for who changes the
    /// tokenizer to know.
    #[test]
    fn some_ways_to_write_a_word_do_not_match() -> TestResult {
        check(
            ["كَتَبَ", "كتب", "שָׁלוֹם", "שלום"],
            &[
                ("كتب", [NO, YES, NO, NO]),
                ("كَتَبَ", [YES, NO, NO, NO]),
                ("שלום", [NO, NO, NO, YES]),
                ("שָׁלוֹם", [NO, NO, YES, NO]),
            ],
        )?;
        check(
            ["đường", "Łódź", "Ｌｅｃｔｅｒｎ", "The o\u{fb03}ce"],
            &[
                ("đường", [YES, NO, NO, NO]),
                ("duong", [NO, NO, NO, NO]),
                ("łodz", [NO, YES, NO, NO]),
                ("lodz", [NO, NO, NO, NO]),
                ("lectern", [NO, NO, NO, NO]),
                ("office", [NO, NO, NO, NO]),
            ],
        )?;
        // Curly quotes are marks: the words may be anywhere.
        check(
            ["The walnut desk", "Desk of walnut"],
            &[
                ("“walnut desk”", [YES, YES]),
                ("\"walnut desk\"", [YES, NO]),
            ],
        )
    }

    /// "guarda-chuva" is two words for the index, next to each other.
    #[test]
    fn a_word_with_marks_inside_is_found_as_it_is_written() -> TestResult {
        check(
            ["O guarda-chuva", "Guarda a chuva", "Guarda chuvas"],
            &[
                ("guarda-chuva", [YES, NO, YES]),
                ("guarda-", [YES, YES, YES]),
                ("guarda-c", [YES, NO, YES]),
                ("guarda chuva", [YES, YES, YES]),
                ("\"guarda-chuva\"", [YES, NO, NO]),
                ("chuva", [YES, YES, YES]),
                ("guardachuva", [NO, NO, NO]),
                ("chuva-guarda", [NO, NO, NO]),
            ],
        )?;
        // The apostrophe of a keyboard, and the one of a printed text.
        check(
            ["Copo d'água", "Copo d’água", "I don't", "I don’t", "Água"],
            &[
                ("d'água", [YES, YES, NO, NO, NO]),
                ("d’agua", [YES, YES, NO, NO, NO]),
                ("d'", [YES, YES, NO, NO, NO]),
                ("água", [YES, YES, NO, NO, YES]),
                ("dagua", [NO, NO, NO, NO, NO]),
                ("don't", [NO, NO, YES, YES, NO]),
                ("don’t", [NO, NO, YES, YES, NO]),
                ("don", [NO, NO, YES, YES, NO]),
                ("dont", [NO, NO, NO, NO, NO]),
            ],
        )?;
        check(
            [
                "From example.org",
                "www.example.org",
                "An example of org",
                "example.com",
            ],
            &[
                ("example.org", [YES, YES, NO, NO]),
                ("www.example.org", [NO, YES, NO, NO]),
                ("example.", [YES, YES, YES, YES]),
                ("example.o", [YES, YES, YES, NO]),
                ("example.or", [YES, YES, NO, NO]),
                (".org", [YES, YES, YES, NO]),
                // The index has the domain of an article, not its address.
                ("https://example.org/", [NO, NO, NO, NO]),
            ],
        )?;
        Ok(())
    }

    /// A word copied from a page may have marks that nobody sees, such as a
    /// soft hyphen. The plain text of an article has none.
    #[test]
    fn marks_that_nobody_sees_are_not_in_a_word() -> TestResult {
        check(
            ["Reception at 10%", "Recep tion"],
            &[
                ("recep\u{ad}tion", [YES, NO]),
                ("\"recep\u{ad}tion\"", [YES, NO]),
                ("recep\u{2060}tion", [YES, NO]),
                ("recep\u{feff}tion", [YES, NO]),
                ("recep\u{ad}", [YES, YES]),
            ],
        )?;
        assert_eq!(Query::new("\u{ad}\u{feff}"), None);
        Ok(())
    }

    /// A title copied from a page may have them too, as an author, a
    /// description or a tag.
    #[test]
    fn marks_that_nobody_sees_hide_no_word_of_the_library() -> TestResult {
        for mark in ["\u{ad}", "\u{2060}", "\u{feff}"] {
            let word = format!("recep{mark}tion");
            // The domain and the text of an article have none.
            for column in [0, 1, 2, 5] {
                let mut words = ["oak", "oak", "oak", "oak", "oak", "oak"];
                words[column] = &word;
                let connection = library()?;
                let id = store(&connection, 1, words)?;
                for typed in ["reception", "\"reception\"", &word] {
                    let found = ids(&connection, Scope::Library, typed)?;
                    assert_eq!(found, [id], "{typed:?} in {words:?}");
                }
            }
        }
        Ok(())
    }

    /// The index has no marks: C, C++ and C# are one word in it.
    #[test]
    fn the_marks_after_a_word_close_it() -> TestResult {
        check(
            [
                "Modern C++",
                "C# in depth",
                "The C language",
                "Cooking",
                "F#",
            ],
            &[
                ("c", [YES, YES, YES, YES, NO]),
                ("C++", [YES, YES, YES, NO, NO]),
                ("C#", [YES, YES, YES, NO, NO]),
                ("\"C\"", [YES, YES, YES, NO, NO]),
                ("modern c++", [YES, NO, NO, NO, NO]),
                ("f#", [NO, NO, NO, NO, YES]),
                (".c", [YES, YES, YES, YES, NO]),
            ],
        )
    }

    #[test]
    fn numbers_are_words() -> TestResult {
        check(
            [
                "The year 2026",
                "Version 3.14",
                "3 of 14",
                "R$ 1.500,00",
                "50% off",
            ],
            &[
                ("2026", [YES, NO, NO, NO, NO]),
                ("20", [YES, NO, NO, NO, NO]),
                ("026", [NO, NO, NO, NO, NO]),
                ("3.14", [NO, YES, NO, NO, NO]),
                ("3 14", [NO, YES, YES, NO, NO]),
                ("1.500", [NO, NO, NO, YES, NO]),
                ("1500", [NO, NO, NO, NO, NO]),
                ("R$ 1.500,00", [NO, NO, NO, YES, NO]),
                ("50%", [NO, NO, NO, NO, YES]),
            ],
        )
    }

    /// What has no space between its words is one word for the index, up to
    /// the next mark: only its beginning is found.
    #[test]
    fn a_script_without_spaces_is_found_only_by_the_beginning() -> TestResult {
        check(
            [
                "東京の天気",
                "今日、東京へ行く",
                "今日は東京",
                "Tokyo 東京 2026",
                "서울에서 만나요",
            ],
            &[
                ("東京", [YES, YES, NO, YES, NO]),
                ("東京の", [YES, NO, NO, NO, NO]),
                ("天気", [NO, NO, NO, NO, NO]),
                ("今日", [NO, YES, YES, NO, NO]),
                ("今日、東京", [NO, YES, NO, NO, NO]),
                // Korean has spaces, and its particles come at the end.
                ("서울", [NO, NO, NO, NO, YES]),
                ("만나", [NO, NO, NO, NO, YES]),
            ],
        )
    }

    // --- The order -----------------------------------------------------------

    /// The text of an article, with a link in its Markdown that the plain text
    /// has not.
    fn text(plain_text: &str) -> Content {
        Content {
            markdown: format!("[{plain_text}](https://example.net/linked)"),
            plain_text: plain_text.to_owned(),
            words: None,
            paywalled: false,
            direction: None,
            language: None,
            images: Vec::new(),
            source: ContentSource::Local,
            fetched_at: at(0),
        }
    }

    /// Stores an article with one word in each column of the index, in their
    /// order, and answers with its id.
    fn store(
        connection: &Connection,
        second: i64,
        [title, author, description, domain, body, tag]: [&str; 6],
    ) -> Result<ItemId, LibraryError> {
        let item = NewItem {
            author: Some(author.to_owned()),
            description: Some(description.to_owned()),
            url: Some(format!("https://{domain}/")),
            ..article(second, title)
        };
        let (id, _) = items::upsert(connection, &item)?;
        content::store(connection, id, &text(body))?;
        let tag = match tags::find_by_name(connection, tag)? {
            Some(tag) => tag.id,
            None => tags::create(connection, tag)?,
        };
        tags::add_to_item(connection, id, tag)?;
        Ok(id)
    }

    /// The ids of what `typed` finds in `scope`, in order.
    fn ids(
        connection: &Connection,
        scope: Scope,
        typed: &str,
    ) -> Result<Vec<ItemId>, LibraryError> {
        let query = Query::new(typed).ok_or(LibraryError::NotFound)?;
        Ok(search(connection, scope, &query)?.items)
    }

    /// One article per column, all as long, with the word in that column
    /// alone. The later ones are the newer, so a tie would turn them around.
    #[test]
    fn each_column_has_its_weight() -> TestResult {
        let connection = library()?;
        let order = ["title", "tags", "author", "description", "domain", "body"];
        let columns = ["title", "author", "description", "domain", "body", "tags"];
        let mut expected = Vec::new();
        for (second, column) in (0..).zip(order) {
            let words = columns.map(|name| if name == column { "walnut" } else { "oak" });
            expected.push(store(&connection, second, words)?);
        }
        assert_eq!(ids(&connection, Scope::Library, "walnut")?, expected);
        Ok(())
    }

    /// "car" finds "care" too, after what has the word itself, in a title as
    /// in a text full of the longer word. As in any library, many texts have a
    /// word that begins with it, and few have the word.
    #[test]
    fn the_whole_word_comes_before_the_longer_ones() -> TestResult {
        let connection = library()?;
        // The later ones are the newer, so a tie would turn them around.
        let add = |second, title: &str, body: &str| {
            store(&connection, second, [title, "a", "b", "c", body, "d"])
        };
        let art = add(1, "The art of war", "oak")?;
        let article = add(2, "An article about cats", "oak")?;
        let car = add(3, "oak", "one car and nine other words of no matter here")?;
        let care = add(
            4,
            "oak",
            "care care care care care care care care care care",
        )?;
        let umbrella = add(5, "O guarda-chuva", "oak")?;
        let umbrellas = add(6, "Os guarda-chuvas", "oak")?;
        for second in 7..20 {
            let body = if second % 2 == 0 {
                "oak"
            } else {
                "a careful oak"
            };
            add(second, "oak", body)?;
        }
        for (typed, expected) in [
            ("art", [art, article]),
            ("car", [car, care]),
            ("guarda-chuva", [umbrella, umbrellas]),
            ("\"guarda chuva", [umbrella, umbrellas]),
            ("chuva guarda", [umbrella, umbrellas]),
        ] {
            let found = ids(&connection, Scope::Library, typed)?;
            assert_eq!(found[..2], expected, "{typed}");
        }
        Ok(())
    }

    /// The length of a text and the mentions in it weigh less than the title.
    #[test]
    fn a_title_comes_before_a_text_full_of_the_word() -> TestResult {
        let connection = library()?;
        let long = "oak ".repeat(3_000);
        let full = "walnut ".repeat(40) + &"oak ".repeat(400);
        let titled = store(&connection, 1, ["walnut", "a", "b", "c", &long, "d"])?;
        let mentioned = store(&connection, 2, ["oak", "a", "b", "c", &full, "d"])?;
        let once = store(&connection, 3, ["oak", "a", "b", "c", "walnut", "d"])?;
        for second in 4..10 {
            store(&connection, second, ["oak", "a", "b", "c", "oak", "d"])?;
        }
        assert_eq!(
            ids(&connection, Scope::Library, "walnut")?,
            [titled, mentioned, once]
        );
        Ok(())
    }

    #[test]
    fn a_tie_goes_to_the_one_saved_last() -> TestResult {
        let connection = library()?;
        // The ids are not in the order of the times, and two have the same.
        let [a, b, c, d] = [20, 30, 10, 20].map(|second| {
            items::upsert(&connection, &article(second, "Walnut desk")).map(|(id, _)| id)
        });
        assert_eq!(ids(&connection, Scope::Library, "desk")?, [b?, d?, a?, c?]);
        Ok(())
    }

    /// The words of a search may be anywhere in an article.
    #[test]
    fn the_words_may_be_in_different_columns() -> TestResult {
        let connection = library()?;
        let id = store(
            &connection,
            1,
            ["Walnut", "Ines", "Wood", "example.org", "desk", "home"],
        )?;
        store(
            &connection,
            2,
            ["Walnut", "Rui", "Wood", "example.org", "desk", "home"],
        )?;
        for typed in ["walnut ines", "home desk ines", "example.org wood in"] {
            assert_eq!(ids(&connection, Scope::Library, typed)?, [id], "{typed}");
        }
        // But the words of a phrase are in one column.
        assert_eq!(ids(&connection, Scope::Library, "\"walnut ines\"")?, []);
        Ok(())
    }

    // --- The scope -----------------------------------------------------------

    /// Articles in every section, with a folder that holds some and the tag of
    /// some. The titles say where each one is; all but "Oak" have the word.
    fn sections() -> Result<(Connection, FolderId, TagId), Box<dyn std::error::Error>> {
        let connection = library()?;
        let folder = folders::create(&connection, "Someday", Residence::Local)?.id;
        let tag = tags::create(&connection, "home")?;
        // Archived, liked, in the folder, with the tag.
        for (second, (title, archived, liked, filed, tagged)) in (0..).zip([
            ("Walnut", false, false, false, false),
            ("Walnut, liked", false, true, false, false),
            ("Walnut, archived", true, false, false, false),
            ("Walnut, filed", false, false, true, false),
            ("Walnut, tagged", false, false, false, true),
            ("Walnut, all", true, true, true, true),
            ("Oak", false, true, true, true),
            ("Oak, archived", true, true, true, true),
        ]) {
            let (id, _) = items::upsert(&connection, &article(second, title))?;
            let folder_id = filed.then_some(folder);
            items::set_place(
                &connection,
                id,
                items::Place {
                    archived,
                    folder_id,
                },
            )?;
            items::set_liked(&connection, id, liked)?;
            if tagged {
                tags::add_to_item(&connection, id, tag)?;
            }
        }
        Ok((connection, folder, tag))
    }

    /// The titles of `items`, in alphabetical order.
    fn titles(items: Vec<Item>) -> Vec<String> {
        let mut titles = Vec::from_iter(items.into_iter().filter_map(|item| item.title));
        titles.sort();
        titles
    }

    /// A section is what its list says it is, whatever that is.
    #[test]
    fn a_search_stays_in_its_section() -> TestResult {
        let (connection, folder, tag) = sections()?;
        let query = Query::new("walnut").ok_or("nothing to look for")?;
        let expected_of = |view| -> Result<Vec<String>, LibraryError> {
            let mut listed = titles(items::list(&connection, view, None, 99)?);
            listed.retain(|title| title.starts_with("Walnut"));
            Ok(listed)
        };
        for (view, some) in [
            (View::ToRead, "Walnut"),
            (View::Liked, "Walnut, liked"),
            (View::Archive, "Walnut, archived"),
            (View::Folder(folder), "Walnut, filed"),
            (View::Tag(tag), "Walnut, tagged"),
        ] {
            let results = search(&connection, Scope::Section(view), &query)?;
            let found = titles(results.page(&connection, 0, 99)?);
            assert_eq!(found, expected_of(view)?, "{view:?}");
            assert_eq!(found.len(), results.count(), "{view:?}");
            assert!(found.iter().any(|title| title == some), "{view:?}");
        }
        for view in [View::Folder(FolderId(99)), View::Tag(TagId(99))] {
            assert_eq!(ids(&connection, Scope::Section(view), "walnut")?, []);
        }
        Ok(())
    }

    #[test]
    fn a_search_of_the_library_finds_every_item() -> TestResult {
        let (connection, ..) = sections()?;
        for (origin, title) in [
            (Origin::Instapaper, "Walnut of Instapaper"),
            (Origin::Feed, "Walnut of a feed"),
            (Origin::Document, "Walnut of a document"),
            (Origin::Book, "Walnut of a book"),
        ] {
            let item = NewItem {
                origin,
                ..article(9, title)
            };
            items::upsert(&connection, &item)?;
        }
        let query = Query::new("walnut").ok_or("nothing to look for")?;
        let results = search(&connection, Scope::Library, &query)?;
        assert_eq!(results.count(), 10);
        let page = results.page(&connection, 0, 99)?;
        assert_eq!(
            titles(page),
            [
                "Walnut",
                "Walnut of Instapaper",
                "Walnut of a book",
                "Walnut of a document",
                "Walnut of a feed",
                "Walnut, all",
                "Walnut, archived",
                "Walnut, filed",
                "Walnut, liked",
                "Walnut, tagged",
            ]
        );

        // Nothing leaves this scope but what is deleted.
        items::set_archived(&connection, ItemId(1), true)?;
        items::delete(&connection, ItemId(2))?;
        assert_eq!(results.page(&connection, 0, 99)?.len(), 9);
        Ok(())
    }

    /// The search runs once, and each item it finds is looked up by its id,
    /// even when SQLite knows that a folder and a tag have one item each, and
    /// takes the same for an Inbox with no folder, which `items_by_place` has
    /// an index for (DEC-058).
    #[test]
    fn the_index_leads_the_query_in_every_scope() -> TestResult {
        let connection = library()?;
        for number in 1..=200 {
            let (id, _) = items::upsert(&connection, &article(number, "Oak"))?;
            let name = number.to_string();
            let folder = folders::create(&connection, &name, Residence::Local)?.id;
            items::set_folder(&connection, id, Some(folder))?;
            tags::add_to_item(&connection, id, tags::create(&connection, &name)?)?;
        }
        connection.execute_batch("ANALYZE")?;
        for (filter, argument) in [
            Scope::Library.filter(),
            Scope::Section(View::ToRead).filter(),
            Scope::Section(View::Liked).filter(),
            Scope::Section(View::Archive).filter(),
            Scope::Section(View::Folder(FolderId(1))).filter(),
            Scope::Section(View::Tag(TagId(1))).filter(),
        ] {
            for (query, text, first) in [
                (ranked(filter), "\"a\"*", "SCAN items_fts VIRTUAL TABLE"),
                (listed(filter), "[1]", "SCAN listed VIRTUAL TABLE"),
            ] {
                let steps: Vec<String> = connection
                    .prepare(&format!("EXPLAIN QUERY PLAN {query}"))?
                    .query_map(params![argument, text], |row| row.get(3))?
                    .collect::<rusqlite::Result<_>>()?;
                assert!(steps[0].starts_with(first), "{filter}: {steps:?}");
                assert_eq!(
                    steps[1], "SEARCH items USING INTEGER PRIMARY KEY (rowid=?)",
                    "{filter}"
                );
            }
        }
        Ok(())
    }

    // --- The pages -----------------------------------------------------------

    /// The article at a place of the results of [`pages`], from 0. Neither the
    /// ids nor the times follow the places, up or down.
    fn at_place(place: i64) -> ItemId {
        ItemId(place * 7 % 25 + 1)
    }

    /// Twenty-five articles to find, and the ids of them all, in order.
    fn pages() -> Result<(Connection, Results), Box<dyn std::error::Error>> {
        let connection = library()?;
        for id in 1..=25 {
            // Each one is longer than the one before it, and so worse.
            let place = (0..25).position(|place| at_place(place) == ItemId(id));
            let title = format!("Walnut{}", " oak".repeat(place.ok_or("no place")?));
            items::upsert(&connection, &article(id, &title))?;
        }
        let query = Query::new("walnut").ok_or("nothing to look for")?;
        let results = search(&connection, Scope::Section(View::ToRead), &query)?;
        Ok((connection, results))
    }

    /// The places of the articles of a page.
    fn page(
        connection: &Connection,
        results: &Results,
        start: usize,
        limit: usize,
    ) -> Result<Vec<i64>, LibraryError> {
        let items = results.page(connection, start, limit)?;
        let place = |item: &Item| (0..25).find(|place| at_place(*place) == item.id);
        Ok(items.iter().filter_map(place).collect())
    }

    #[test]
    fn the_pages_hold_what_was_found_once() -> TestResult {
        let (connection, results) = pages()?;
        assert_eq!(results.count(), 25);
        for (start, places) in [(0, 0..10), (10, 10..20), (20, 20..25)] {
            assert_eq!(
                page(&connection, &results, start, 10)?,
                Vec::from_iter(places)
            );
        }
        // Past the end, nothing; and no numbers are too large.
        for (start, limit) in [(25, 10), (26, 1), (0, 0), (usize::MAX, usize::MAX)] {
            assert!(results.page(&connection, start, limit)?.is_empty());
        }
        assert_eq!(page(&connection, &results, 24, usize::MAX)?, [24]);

        // Whole items, as the list has them.
        let first = results.page(&connection, 0, 1)?;
        assert_eq!(first, [items::get(&connection, at_place(0))?]);
        Ok(())
    }

    /// Whatever happens to the library between two pages, no item repeats or
    /// is skipped.
    #[test]
    fn the_pages_stay_in_place_while_the_library_changes() -> TestResult {
        let (connection, results) = pages()?;
        assert_eq!(page(&connection, &results, 0, 5)?, [0, 1, 2, 3, 4]);

        // New ones, of which one would be the first; and every score changes.
        for title in ["Walnut", "Walnut walnut", "Oak"] {
            items::upsert(&connection, &article(99, title))?;
        }
        // One already shown goes away, one becomes worse and one better.
        items::delete(&connection, at_place(1))?;
        for (place, title) in [(2, "Walnut or something else altogether"), (23, "Walnut")] {
            let details = items::Details {
                title: Some(title.to_owned()),
                ..items::Details::default()
            };
            items::set_details(&connection, at_place(place), &details)?;
        }
        assert_eq!(page(&connection, &results, 5, 5)?, [5, 6, 7, 8, 9]);

        // One deleted and one archived are not in their page, and leave the
        // others where they were.
        items::delete(&connection, at_place(11))?;
        items::set_archived(&connection, at_place(13), true)?;
        assert_eq!(page(&connection, &results, 10, 5)?, [10, 12, 14]);
        assert_eq!(page(&connection, &results, 15, 5)?, [15, 16, 17, 18, 19]);
        assert_eq!(results.count(), 25);

        // The next search has it all new.
        let query = Query::new("walnut").ok_or("nothing to look for")?;
        let again = search(&connection, Scope::Section(View::ToRead), &query)?;
        assert_eq!(again.count(), 24);
        assert!(!again.items.contains(&at_place(11)));
        assert!(again.items[..5].contains(&at_place(23)));
        Ok(())
    }

    // --- The triggers --------------------------------------------------------

    /// Every word of the index, with its item, column and place.
    type Words = Vec<(i64, String, i64, String)>;

    /// The words of the index, and the score of each item by each of the words
    /// of `scored`.
    type Index = (Words, Vec<(String, i64, f64)>);

    /// What the full-text table `name` holds.
    fn index(connection: &Connection, schema: &str, name: &str) -> Result<Index, LibraryError> {
        connection.execute_batch(&format!(
            "CREATE VIRTUAL TABLE temp.words USING fts5vocab ({schema}, {name}, instance)"
        ))?;
        let words: Words = connection
            .prepare("SELECT doc, col, offset, term FROM temp.words ORDER BY 1, 2, 3")?
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        connection.execute_batch("DROP TABLE temp.words")?;

        let mut scores = Vec::new();
        let mut statement = connection.prepare(&format!(
            "SELECT rowid, bm25({name}, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0)
             FROM {schema}.{name} WHERE {name} MATCH ?1 ORDER BY rowid"
        ))?;
        for word in ["walnut", "oak", "home", "w* OR o* OR h*"] {
            for score in statement.query_map([word], |row| Ok((row.get(0)?, row.get(1)?)))? {
                let (item, score) = score?;
                scores.push((word.to_owned(), item, score));
            }
        }
        Ok((words, scores))
    }

    /// Fails unless the index has the words and the scores of one made now
    /// from what the library answers about each item, and returns it.
    ///
    /// This does not read `items_fts_source`, which would hide its own faults.
    fn check_index(
        connection: &Connection,
        when: &str,
    ) -> Result<Index, Box<dyn std::error::Error>> {
        let schema: String = connection.query_row(
            "SELECT sql FROM sqlite_schema WHERE name = 'items_fts'",
            [],
            |row| row.get(0),
        )?;
        connection.execute_batch(&schema.replacen("items_fts", "temp.rebuilt", 1))?;
        let ids: Vec<ItemId> = connection
            .prepare("SELECT id FROM items ORDER BY id")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in ids {
            let item = items::get(connection, id)?;
            let body = match content::get(connection, id)? {
                content::Text::Ready(content) => Some(content.plain_text),
                _ => None,
            };
            let mut tags = tags::of_item(connection, id)?;
            tags.sort_by_key(|tag| tag.id);
            let tags: Vec<String> = tags.into_iter().map(|tag| tag.name).collect();
            connection.execute(
                "INSERT INTO temp.rebuilt
                     (rowid, title, author, description, domain, body, tags)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    item.title,
                    item.author,
                    item.description,
                    item.domain,
                    body,
                    tags.join(" "),
                ],
            )?;
        }
        let stored = index(connection, "main", "items_fts")?;
        let rebuilt = index(connection, "temp", "rebuilt")?;
        connection.execute_batch("DROP TABLE temp.rebuilt")?;
        assert_eq!(stored, rebuilt, "the index is out of step: {when}");
        Ok(stored)
    }

    /// A bookmark in a folder of Instapaper, with every column of the index
    /// that an item has.
    fn bookmark(remote_id: i64, title: &str) -> NewItem {
        NewItem {
            origin: Origin::Instapaper,
            residence: Residence::Instapaper,
            remote_id: Some(BookmarkId(remote_id)),
            url: Some(format!("https://n{remote_id}.example.org/walnut")),
            author: Some("Inês Carvalho".to_owned()),
            description: Some("About a home".to_owned()),
            ..article(remote_id, title)
        }
    }

    fn remote_tag(id: i64, name: &str) -> remote::Tag {
        remote::Tag {
            id: remote::TagId(id),
            name: name.to_owned(),
            slug: String::new(),
            count: 1,
        }
    }

    fn remote_folder(id: i64, title: &str) -> remote::Folder {
        remote::Folder {
            id: remote::FolderId(id),
            title: title.to_owned(),
            slug: String::new(),
            position: id,
            public: false,
            count: 1,
        }
    }

    /// Takes one step of a test, and says whether the index changed.
    fn step(
        connection: &mut Connection,
        name: &str,
        write: impl FnOnce(&mut Transaction<'_>) -> Result<(), LibraryError>,
    ) -> Result<bool, Box<dyn std::error::Error>> {
        let before = check_index(connection, "before")?;
        let mut transaction = connection.transaction()?;
        write(&mut transaction).map_err(|error| format!("{name}: {error}"))?;
        // Before the commit too: a search may follow a write in one call.
        let inside = check_index(&transaction, name)?;
        transaction.commit()?;
        assert_eq!(check_index(connection, name)?, inside, "{name}");
        Ok(inside != before)
    }

    #[test]
    fn the_index_follows_every_change_of_an_item() -> TestResult {
        let mut connection = library()?;
        let c = &mut connection;
        let (one, two, three) = (ItemId(1), ItemId(2), ItemId(3));
        let place = Progress {
            percentage: 0.5,
            timestamp: at(9),
        };
        let details = items::Details {
            title: Some("Oak shelves".to_owned()),
            author: Some("Rui".to_owned()),
            description: Some("For a walnut home".to_owned()),
            ..items::Details::default()
        };

        assert!(step(c, "insert", |t| {
            items::upsert(t, &bookmark(501, "Walnut desk"))?;
            items::upsert(t, &article(1, "Oak table"))?;
            items::upsert(t, &NewItem::new(Origin::Book, Residence::Local, at(2)))?;
            Ok(())
        })?);
        assert!(step(c, "update", |t| {
            items::upsert(t, &bookmark(501, "Oak desk")).map(drop)
        })?);
        assert!(!step(c, "update with the same", |t| {
            items::upsert(t, &bookmark(501, "Oak desk")).map(drop)
        })?);
        assert!(step(c, "details", |t| items::set_details(
            t, two, &details
        ))?);
        assert!(step(c, "details of an empty item", |t| {
            items::set_details(t, three, &details)
        })?);
        assert!(!step(c, "what the index does not have", |t| {
            items::set_archived(t, one, true)?;
            items::set_liked(t, one, true)?;
            items::set_progress(t, one, place)?;
            items::set_local_only(t, one)?;
            items::set_on_instapaper(t, one, Some(BookmarkId(501)))
        })?);

        // The duplicate has what the other one lacks, the longer text and
        // another tag.
        assert!(step(c, "before a merge", |t| {
            let tag = tags::create(t, "home")?;
            tags::add_to_item(t, two, tag)?;
            content::store(t, two, &text("Walnut and oak"))?;
            content::store(t, one, &text("Oak"))?;
            items::set_on_instapaper(t, two, None)
        })?);
        assert!(step(c, "merge", |t| items::merge(t, two, one))?);
        assert!(!step(c, "a merge that is refused", |t| {
            assert!(items::merge(t, three, one).is_err());
            Ok(())
        })?);
        assert!(step(c, "delete", |t| items::delete(t, one))?);
        assert!(step(c, "delete the last", |t| items::delete(t, three))?);
        assert_eq!(check_index(c, "nothing left")?, (vec![], vec![]));
        Ok(())
    }

    #[test]
    fn the_index_follows_every_change_of_a_text() -> TestResult {
        let mut connection = library()?;
        let c = &mut connection;
        let (one, two) = (ItemId(1), ItemId(2));
        items::upsert(c, &bookmark(501, "Walnut desk"))?;
        items::upsert(c, &article(1, "Oak table"))?;

        assert!(step(c, "store", |t| {
            content::store(t, one, &text("A home of walnut"))
        })?);
        assert!(step(c, "store another", |t| {
            content::store(t, one, &text("A home of oak"))
        })?);
        assert!(!step(c, "store the same", |t| {
            let mut same = text("A home of oak");
            same.markdown = "# A home of *oak*".to_owned();
            content::store(t, one, &same)
        })?);
        assert!(!step(c, "marks", |t| {
            content::mark_unavailable(t, one, ContentSource::Local, at(1))?;
            content::mark_unavailable(t, two, ContentSource::Local, at(1))
        })?);
        assert!(step(c, "store over a mark", |t| {
            content::store(t, two, &text("Walnut"))
        })?);
        assert!(step(c, "delete", |t| content::delete(t, two))?);
        assert!(!step(c, "a mark and back", |t| {
            content::mark_unavailable(t, two, ContentSource::Local, at(2))?;
            content::unmark_unavailable(t, two)
        })?);
        assert!(step(c, "an empty text", |t| {
            content::store(t, one, &text(""))
        })?);
        Ok(())
    }

    #[test]
    fn the_index_follows_every_change_of_a_tag() -> TestResult {
        let mut connection = library()?;
        let c = &mut connection;
        let (one, two) = (ItemId(1), ItemId(2));
        items::upsert(c, &bookmark(501, "Walnut desk"))?;
        items::upsert(c, &article(1, "Oak table"))?;
        content::store(c, one, &text("A text to keep"))?;

        assert!(!step(c, "create", |t| {
            for name in ["home", "wood", "Oak things", "to do"] {
                tags::create(t, name)?;
            }
            Ok(())
        })?);
        let [home, wood, oak, to_do] = [1, 2, 3, 4].map(TagId);
        assert!(step(c, "add", |t| {
            tags::add_to_item(t, one, home)?;
            tags::add_to_item(t, two, home)?;
            tags::add_to_item(t, one, oak).map(drop)
        })?);
        assert!(!step(c, "add again", |t| {
            tags::add_to_item(t, one, home).map(drop)
        })?);
        assert!(step(c, "rename one that two items have", |t| {
            tags::rename(t, home, "walnut home").map(drop)
        })?);
        assert!(step(c, "set", |t| {
            tags::set_for_item(t, one, &[wood, to_do]).map(drop)
        })?);
        assert!(step(c, "remove", |t| {
            tags::remove_from_item(t, one, to_do).map(drop)
        })?);
        assert!(!step(c, "a remote id", |t| {
            tags::set_remote_id(t, wood, remote::TagId(72))
        })?);
        assert!(step(c, "the tags of a bookmark", |t| {
            let tags = tags::mirror_bookmark(t, &[remote_tag(72, "wood"), remote_tag(75, "new")])?;
            tags::set_for_item(t, one, &tags).map(drop)
        })?);
        assert!(step(c, "the account renames one into another", |t| {
            // "wood" becomes "walnut home", which is only here: they are one.
            let account = [remote_tag(72, "Walnut Home"), remote_tag(75, "newer")];
            tags::mirror_account(t, &account)?
                .delete_unused(t)
                .map(drop)
        })?);
        assert!(step(c, "the account swaps two", |t| {
            let account = [remote_tag(72, "newer"), remote_tag(75, "walnut home")];
            tags::mirror_account(t, &account)?
                .delete_unused(t)
                .map(drop)
        })?);
        assert!(step(c, "the account loses one", |t| {
            let mirrored = tags::mirror_account(t, &[remote_tag(75, "walnut home")])?;
            for stale in &mirrored.stale {
                tags::remove_from_item(t, stale.item, stale.tag)?;
            }
            mirrored.delete_unused(t).map(drop)
        })?);
        assert!(!step(c, "the account leaves", |t| {
            items::set_local_only(t, one)?;
            tags::detach_all(t)
        })?);
        Ok(())
    }

    /// What no function of the library does today, each column alone.
    #[test]
    fn the_index_follows_plain_sql() -> TestResult {
        let mut connection = library()?;
        let c = &mut connection;
        let one = items::upsert(c, &bookmark(501, "Walnut desk"))?.0;
        items::upsert(c, &article(1, "Oak table"))?;
        content::store(c, one, &text("A home"))?;
        tags::add_to_item(c, one, tags::create(c, "home")?)?;
        tags::create(c, "wood")?;
        for sql in [
            "UPDATE items SET title = 'Plum' WHERE id = 1",
            "UPDATE items SET author = 'Plum' WHERE id = 1",
            "UPDATE items SET description = 'Plum' WHERE id = 1",
            "UPDATE items SET domain = 'plum' WHERE id = 1",
            "UPDATE item_tags SET tag_id = 2",
            "UPDATE item_tags SET item_id = 2",
            "UPDATE content SET item_id = 2",
            "DELETE FROM tags WHERE id = 2",
            "UPDATE items SET id = 7 WHERE id = 1",
        ] {
            let changed = step(c, sql, |t| Ok(t.execute_batch(sql)?))?;
            assert!(changed, "{sql}");
        }
        Ok(())
    }

    /// The index has no folders, and nothing done to them may touch it.
    #[test]
    fn the_index_does_not_mind_the_folders() -> TestResult {
        let mut connection = library()?;
        let c = &mut connection;
        let (one, two) = (ItemId(1), ItemId(2));
        items::upsert(c, &bookmark(501, "Walnut desk"))?;
        items::upsert(c, &article(1, "Oak table"))?;
        content::store(c, one, &text("A home"))?;
        assert!(!step(c, "every write of the folders", |t| {
            let walnut = folders::create(t, "Walnut", Residence::Instapaper)?.id;
            let oak = folders::create(t, "Oak", Residence::Local)?.id;
            items::set_folder(t, one, Some(walnut))?;
            items::set_folder(t, two, Some(oak))?;
            folders::rename(t, oak, "Home")?;
            folders::reorder(t, &[oak, walnut])?;
            folders::link(t, walnut, remote::FolderId(81))?;
            folders::mirror(t, &[remote_folder(81, "Oak"), remote_folder(82, "Home")])?;
            folders::mirror(t, &[])?;
            let unpushed = folders::create(t, "Desk", Residence::Instapaper)?.id;
            folders::make_local(t, unpushed)?;
            folders::detach_all(t)?;
            for folder in folders::list(t)? {
                folders::delete(t, folder.id)?;
            }
            Ok(())
        })?);
        Ok(())
    }

    /// What a transaction wrote leaves the index with it.
    #[test]
    fn the_index_goes_back_with_a_transaction() -> TestResult {
        let mut connection = library()?;
        items::upsert(&connection, &bookmark(501, "Walnut desk"))?;
        content::store(&connection, ItemId(1), &text("A home"))?;
        let before = check_index(&connection, "before")?;
        let transaction = connection.transaction()?;
        items::upsert(&transaction, &bookmark(501, "Oak desk"))?;
        content::store(&transaction, ItemId(1), &text("Oak"))?;
        items::upsert(&transaction, &article(1, "Oak table"))?;
        assert_ne!(check_index(&transaction, "written")?, before);
        drop(transaction);
        assert_eq!(check_index(&connection, "dropped")?, before);
        Ok(())
    }

    // --- The speed -----------------------------------------------------------

    /// The beginnings of one and two letters have lists of their own.
    /// Without them, each search for one reads every word that begins with it.
    #[test]
    fn the_short_beginnings_are_indexed() -> TestResult {
        let connection = library()?;
        let (id, _) = items::upsert(&connection, &article(0, "Every word of three letters"))?;
        let letters = || 'a'..='z';
        let words = letters()
            .flat_map(|a| letters().flat_map(move |b| letters().map(move |c| [a, b, c])))
            .map(String::from_iter);
        content::store(&connection, id, &text(&Vec::from_iter(words).join(" ")))?;
        // FTS5 keeps the first word of each page here, after a digit: 0 for the
        // index of the words, and then one for each length of `prefix`.
        let indexes: Vec<(String, i64)> = connection
            .prepare(
                "SELECT CAST(substr(term, 1, 1) AS TEXT), max(length(term)) - 1
                 FROM items_fts_idx WHERE length(term) > 0 GROUP BY 1 ORDER BY 1",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(
            indexes,
            [("0", 3), ("1", 1), ("2", 2)].map(|(index, n)| (index.to_owned(), n))
        );
        Ok(())
    }

    // --- What nobody else reads ----------------------------------------------

    /// What a person looks for is theirs: no error, no log and no `Debug` has
    /// it, not even when the search fails.
    #[test]
    fn what_is_typed_reaches_no_error_and_no_log() -> TestResult {
        let working = library()?;
        items::upsert(&working, &article(1, "A walnut desk"))?;
        // It has no tables: every statement is wrong.
        let broken = Connection::open_in_memory()?;

        let (seen, log) = logged(|| {
            let mut seen = Vec::new();
            for typed in ["walnut", "\"walnut", "walnut\0", "walnut:walnut ^walnut*"] {
                let query = Query::new(typed).unwrap();
                seen.push(format!("{query:?} {query:#?}"));
                for connection in [&working, &broken] {
                    match search(connection, Scope::Library, &query) {
                        Ok(results) => seen.push(format!("{results:?}")),
                        Err(error) => seen.push(format!("{error:?} {error}")),
                    }
                }
            }
            // The message of FTS5 quotes what it cannot read.
            let wrong = Query {
                whole_first: "walnut AND \"walnut".to_owned(),
                expression: String::new(),
            };
            assert_eq!(
                search(&working, Scope::Library, &wrong),
                Err(LibraryError::Statement)
            );
            seen
        });
        assert!(log.contains("a statement of the library is wrong"), "{log}");
        for text in seen.iter().chain([&log]) {
            assert!(!text.to_lowercase().contains("walnut"), "{text}");
        }
        Ok(())
    }
}
