// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The words under the title of the page, and the small facts of an article that
//! the head repeats. No widget in here: what the core says goes in, a sentence
//! comes out.

use gettextrs::pgettext;
use lectern_core::content::metrics::reading_minutes;
use lectern_core::facade::row::{Reading, Row};
use lectern_core::library::types::Item;

/// "5 min read" at the start, "3 min left" on the way and "Finished" at the
/// end (`reader.md`, "Progress"). Where the core has no minutes to give (the
/// words are not known, the text is not here) the line is the source, or the
/// author (`shell.md`, "Headers"), so that it is never a number that is not
/// true. Empty when the article has none of them.
pub fn under_the_title(row: &Row) -> String {
    let counted = match row.reading() {
        Reading::NotStarted {
            minutes: Some(minutes),
        } => Some(read(minutes.get())),
        Reading::Started {
            left: Some(left), ..
        } => Some(left_to_read(left.get())),
        Reading::Finished => Some(pgettext("reader, under the title", "Finished")),
        Reading::NotDownloaded
        | Reading::NotStarted { minutes: None }
        | Reading::Started { left: None, .. } => None,
    };
    counted
        .or_else(|| site(&row.item).map(str::to_owned))
        .or_else(|| author(&row.item).map(str::to_owned))
        .unwrap_or_default()
}

/// "5 min read": the time that a whole article takes.
pub fn read(minutes: u32) -> String {
    pgettext("reader, reading time", "{} min read").replace("{}", &minutes.to_string())
}

/// "3 min left": the time that what is not yet read takes.
pub fn left_to_read(minutes: u32) -> String {
    pgettext("reader, reading time left", "{} min left").replace("{}", &minutes.to_string())
}

/// The time that a text of `words` takes, for the head: the same rule as the
/// list's (238 a minute, one at least), which is the core's.
pub fn whole(words: Option<u32>) -> Option<String> {
    words
        .and_then(reading_minutes)
        .map(|minutes| read(minutes.get()))
}

/// The site, as the list shows it: the host, without `www.`.
pub fn site(item: &Item) -> Option<&str> {
    item.domain
        .as_deref()
        .map(|domain| domain.strip_prefix("www.").unwrap_or(domain))
        .filter(|domain| !domain.is_empty())
}

/// The author, when there is one that says something.
pub fn author(item: &Item) -> Option<&str> {
    item.author
        .as_deref()
        .map(str::trim)
        .filter(|author| !author.is_empty())
}

/// What the page says of itself under its title, when it says something.
pub fn description(item: &Item) -> Option<&str> {
    item.description
        .as_deref()
        .map(str::trim)
        .filter(|description| !description.is_empty())
}

#[cfg(test)]
mod tests {
    use lectern_core::facade::row::TextState;
    use lectern_core::library::types::{ItemId, Origin, Progress, Residence};

    use super::*;

    fn at(second: i64) -> jiff::Timestamp {
        jiff::Timestamp::from_second(second).expect("a time")
    }

    fn row(words: Option<u32>, place: Option<f64>) -> Row {
        let mut item = Item {
            id: ItemId(1),
            origin: Origin::Url,
            residence: Residence::Local,
            remote_id: None,
            url: Some("https://www.example.org/a".to_owned()),
            domain: Some("www.example.org".to_owned()),
            title: Some("A title".to_owned()),
            author: Some("Ana".to_owned()),
            description: None,
            image_url: None,
            folder_id: None,
            archived: false,
            liked: false,
            progress: None,
            seen: None,
            saved_at: at(1),
            published_at: None,
        };
        item.progress = place.map(|percentage| Progress {
            percentage,
            timestamp: at(2),
        });
        item.seen = place;
        Row {
            item,
            tags: Vec::new(),
            text: TextState::Ready { words },
            folder: None,
        }
    }

    #[test]
    fn an_article_not_started_says_how_long_it_takes() {
        assert_eq!(under_the_title(&row(Some(2_380), None)), "10 min read");
    }

    #[test]
    fn an_article_on_the_way_says_how_long_is_left() {
        assert_eq!(under_the_title(&row(Some(2_380), Some(0.5))), "5 min left");
    }

    #[test]
    fn an_article_at_its_end_says_finished() {
        assert_eq!(under_the_title(&row(Some(2_380), Some(1.0))), "Finished");
    }

    #[test]
    fn where_there_is_no_count_the_site_is_the_line_and_then_the_author() {
        let mut row = row(None, None);
        assert_eq!(under_the_title(&row), "example.org");
        row.item.domain = None;
        assert_eq!(under_the_title(&row), "Ana");
        row.item.author = Some("   ".to_owned());
        assert_eq!(under_the_title(&row), "");
    }

    #[test]
    fn an_article_that_was_never_downloaded_says_its_site() {
        let mut row = row(None, None);
        row.text = TextState::NotDownloaded;
        assert_eq!(under_the_title(&row), "example.org");
    }

    #[test]
    fn the_head_counts_the_whole_text() {
        assert_eq!(whole(Some(2_380)).as_deref(), Some("10 min read"));
        assert_eq!(whole(Some(3)).as_deref(), Some("1 min read"));
        assert_eq!(whole(None), None);
        assert_eq!(whole(Some(0)), None);
    }

    #[test]
    fn a_site_or_an_author_that_says_nothing_is_none() {
        let mut row = row(None, None);
        row.item.domain = Some(String::new());
        assert_eq!(site(&row.item), None);
        assert_eq!(under_the_title(&row), "Ana", "the author, then");
        row.item.author = Some("  \t".to_owned());
        assert_eq!(author(&row.item), None, "blank is not a name");
        row.item.author = Some("  Ana  ".to_owned());
        assert_eq!(author(&row.item), Some("Ana"));
    }
}
