// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the screens read: a row of a list, the sidebar, the choices of "Move
//! to Folder…" and the text of an article.
//!
//! A screen holds no rule about where an article belongs or where it may go:
//! it asks [`Row::belongs_to`] whether a row is in the list it shows, and
//! [`FolderChoice::accepts`] whether a folder takes an article.

use std::num::NonZeroU32;

use rusqlite::Connection;

use super::input::Destination;
use super::list::Position;
use crate::content::metrics::reading_minutes;
use crate::library::content::Text;
use crate::library::items::{self, Cursor};
use crate::library::tags::{self, TagCount};
use crate::library::types::{Content, Folder, Item, ItemId, Residence, Tag, TagId, View};
use crate::library::{folders, LibraryError};

// --- A row of a list --------------------------------------------------------

/// Whether the text of an article is in the library, for the row's footer
/// ("Not downloaded" offline, the reading time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextState {
    /// Nothing yet: it comes with the next cycle, or when the article is
    /// opened with the network.
    NotDownloaded,
    /// Instapaper's parse has no text for it; the page is the way to read it.
    Unavailable,
    /// The text is stored; how many words it has, when it is known.
    Ready { words: Option<u32> },
}

impl From<&Text> for TextState {
    fn from(text: &Text) -> Self {
        match text {
            Text::NotFetched => Self::NotDownloaded,
            Text::Unavailable => Self::Unavailable,
            Text::Ready(content) => Self::Ready {
                words: content.words,
            },
        }
    }
}

/// An article of a list, with what its row shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub item: Item,
    /// By name, in the order of the library.
    pub tags: Vec<Tag>,
    pub text: TextState,
    /// The title of the folder the article is in, so that no screen asks for
    /// the folders to word "in Work" (and "Move to Folder…" shows where it is).
    pub folder: Option<String>,
}

/// Where an article is, with the title of its folder when it is in one: what a
/// screen needs to say "Already in Work" or "Moved to Archive".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub destination: Destination,
    /// The title of the folder, when `destination` is a folder.
    pub folder: Option<String>,
}

/// How far the reader has got in an article, for the footer of a row and the
/// line under the title of the reader (`shell.md`, `reader.md`, DEC-059).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reading {
    /// An archived article that was never opened here: "Not downloaded".
    NotDownloaded,
    /// Not opened, or opened and not moved: the time it takes to read ("12
    /// min", "5 min read"); `None` when the text has no words to count.
    NotStarted { minutes: Option<NonZeroU32> },
    /// On the way: the share read, for the ring, and the time left ("5 min
    /// left"); `None` when the words are not known.
    Started {
        progress: f64,
        left: Option<NonZeroU32>,
    },
    /// "Finished": what was seen is 1 (the reader says 1 only at the end).
    Finished,
}

impl Row {
    /// Whether the article is in the list `view` shows. The same rule as the
    /// library's lists, so that a screen that gets [`Event::Articles`] adds,
    /// keeps or drops the row without asking.
    ///
    /// [`Event::Articles`]: super::Event::Articles
    pub fn belongs_to(&self, view: View) -> bool {
        match view {
            View::ToRead => !self.item.archived && self.item.folder_id.is_none(),
            View::Liked => self.item.liked,
            View::Archive => self.item.archived,
            View::Folder(folder) => self.item.folder_id == Some(folder),
            View::Tag(tag) => self.tags.iter().any(|own| own.id == tag),
        }
    }

    /// Where the article is: the one place of DEC-060.
    pub fn place(&self) -> Destination {
        Destination::of_item(&self.item)
    }

    /// Where the article is, with its folder's title.
    pub fn placed(&self) -> Placed {
        Placed {
            destination: self.place(),
            folder: self.folder.clone(),
        }
    }

    /// The place of the row in the order of every list, for inserting it where
    /// it goes (see [`Stretch`](super::list::Stretch)).
    pub fn position(&self) -> Position {
        Position::of(&self.item)
    }

    /// How far the reader has got: what was seen, the last visible line (the
    /// place, the first one, is what goes to Instapaper and is not what a row
    /// shows).
    ///
    /// The minutes are the words at 238 a minute, rounded, and at least one
    /// when there are words (DEC-059); the time left is the words that the
    /// share not yet read leaves. Finished is a progress of 1; an article that
    /// has a progress is started, whether or not its text is here; and one
    /// that has none, and whose text never came, is "Not downloaded".
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the words left are the ceiling of a number from 0 to the words of the text"
    )]
    pub fn reading(&self) -> Reading {
        let words = match self.text {
            TextState::Ready { words } => words,
            TextState::NotDownloaded | TextState::Unavailable => None,
        };
        // What was seen, which the library keeps never behind the place.
        let seen = self
            .item
            .seen
            .or_else(|| self.item.progress.map(|progress| progress.percentage));
        match seen {
            Some(seen) if seen >= 1.0 => Reading::Finished,
            Some(seen) if seen > 0.0 => Reading::Started {
                progress: seen,
                left: words.and_then(|words| {
                    let left = (f64::from(words) * (1.0 - seen)).ceil();
                    reading_minutes(left as u32)
                }),
            },
            _ if self.text == TextState::NotDownloaded => Reading::NotDownloaded,
            _ => Reading::NotStarted {
                minutes: words.and_then(reading_minutes),
            },
        }
    }
}

/// A page of a list: at most the rows asked for, newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub rows: Vec<Row>,
    /// Where the next page begins: `None` at the end of the list.
    pub next: Option<Cursor>,
}

// --- The sidebar ------------------------------------------------------------

/// A folder, with how many articles it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub folder: Folder,
    pub items: u64,
}

/// What the sidebar shows: the counts of the lists, the folders in order, and
/// the tags that are used most.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sidebar {
    pub inbox: u64,
    pub favorites: u64,
    pub archive: u64,
    pub folders: Vec<FolderEntry>,
    /// The tags that have articles, the most used first, at most as many as
    /// asked for. A tag with no article is not here: it is in the list of all
    /// tags, where the user can rename or use it.
    pub tags: Vec<TagCount>,
    /// How many tags have articles in all: more than `tags` is "All Tags…".
    pub tags_total: usize,
    /// The tag that the screen has open, with its count, also when it is not
    /// among `tags` and when it has no article any more: so that the row of the
    /// open tag always says how many. `None` when none was asked for, or it
    /// does not exist.
    pub open_tag: Option<TagCount>,
}

impl Sidebar {
    /// Reads the sidebar from the library, with at most `top_tags` tags, and
    /// the count of `open_tag`, the tag whose list the screen shows.
    pub fn read(
        connection: &Connection,
        top_tags: usize,
        open_tag: Option<TagId>,
    ) -> Result<Self, LibraryError> {
        let folders = folders::list(connection)?
            .into_iter()
            .map(|folder| {
                let items = items::count(connection, View::Folder(folder.id))?;
                Ok(FolderEntry { folder, items })
            })
            .collect::<Result<Vec<_>, LibraryError>>()?;
        let mut tags = tags::list(connection)?;
        let open_tag =
            open_tag.and_then(|id| tags.iter().find(|count| count.tag.id == id).cloned());
        tags.retain(|count| count.items > 0);
        let tags_total = tags.len();
        tags.truncate(top_tags);
        Ok(Self {
            inbox: items::count(connection, View::ToRead)?,
            favorites: items::count(connection, View::Liked)?,
            archive: items::count(connection, View::Archive)?,
            folders,
            tags,
            tags_total,
            open_tag,
        })
    }
}

// --- "Move to Folder…" ------------------------------------------------------

/// A folder offered to an article, and whether it takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderChoice {
    pub folder: Folder,
    /// `false` for a folder only in Lectern, offered to an article that lives
    /// on Instapaper (DEC-052): the screen shows it insensitive, and does not
    /// hide it.
    pub accepts: bool,
}

/// Where an article may go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveChoices {
    /// Where it is now.
    pub current: Destination,
    /// The folders, in order.
    pub folders: Vec<FolderChoice>,
}

/// Whether `folder` takes `item`: an article that lives on Instapaper goes
/// only into the folders that live there too.
pub fn folder_takes(folder: &Folder, item: &Item) -> bool {
    !(item.residence == Residence::Instapaper && folder.residence == Residence::Local)
}

impl MoveChoices {
    /// Reads the choices for the article `id`. [`LibraryError::NotFound`] if
    /// there is none.
    pub fn read(connection: &Connection, id: ItemId) -> Result<Self, LibraryError> {
        let item = items::get(connection, id)?;
        let folders = folders::list(connection)?
            .into_iter()
            .map(|folder| FolderChoice {
                accepts: folder_takes(&folder, &item),
                folder,
            })
            .collect();
        Ok(Self {
            current: Destination::of_item(&item),
            folders,
        })
    }
}

// --- The text of an article -------------------------------------------------

/// The text of an article, to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArticleText {
    /// The text, in Markdown.
    Ready(Box<Content>),
    /// The text is not in the library and the network is not there to bring
    /// it (DEC-055): "Not Downloaded Yet". Open it again when online.
    NotDownloaded,
    /// There is no text to be had; the page is the way to read the article.
    Unavailable,
    /// The stored text is damaged. `Core::download_again` fetches it anew.
    Damaged,
}

impl ArticleText {
    /// What the library has, as the reader needs it.
    pub fn from_library(text: Result<Text, LibraryError>) -> Result<Self, LibraryError> {
        match text {
            Ok(Text::Ready(content)) => Ok(Self::Ready(Box::new(content))),
            Ok(Text::NotFetched) => Ok(Self::NotDownloaded),
            Ok(Text::Unavailable) => Ok(Self::Unavailable),
            Err(LibraryError::InvalidData) => Ok(Self::Damaged),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;
    use crate::library::connection::Library;
    use crate::library::items::NewItem;
    use crate::library::types::{ContentSource, FolderId, Origin, Progress, TagId};

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).expect("a time")
    }

    /// An article of the library, in the place it is given.
    fn article(residence: Residence, saved: i64) -> NewItem {
        NewItem {
            url: Some(format!("https://example.org/{saved}")),
            ..NewItem::new(Origin::Url, residence, at(saved))
        }
    }

    fn row(item: Item, tags: Vec<Tag>) -> Row {
        Row {
            item,
            tags,
            text: TextState::NotDownloaded,
            folder: None,
        }
    }

    fn content(words: Option<u32>) -> Content {
        Content {
            markdown: "text".to_owned(),
            plain_text: "text".to_owned(),
            words,
            paywalled: false,
            direction: None,
            language: None,
            images: Vec::new(),
            source: ContentSource::Local,
            fetched_at: at(1),
        }
    }

    #[tokio::test]
    async fn a_row_belongs_to_the_lists_that_the_library_puts_it_in() {
        let library = Library::open_in_memory().await.expect("a library");
        // Every place and mark that an article can have, with two tags.
        let (ids, marks) = library
            .call(|connection| {
                let folder = folders::create(connection, "Reads", Residence::Local)?;
                let rust = tags::create(connection, "rust")?;
                let gnome = tags::create(connection, "gnome")?;
                let mut ids = Vec::new();
                for (n, (archived, in_folder, liked)) in [
                    (false, false, false),
                    (true, false, false),
                    (false, true, false),
                    (false, false, true),
                    (true, false, true),
                    (false, true, true),
                    // What Instapaper may send: archived and in a folder.
                    (true, true, false),
                ]
                .into_iter()
                .enumerate()
                {
                    let mut new = article(Residence::Local, 100 + i64::try_from(n).unwrap_or(0));
                    new.archived = archived;
                    new.liked = liked;
                    new.folder_id = in_folder.then_some(folder.id);
                    let (id, _) = items::upsert(connection, &new)?;
                    if n % 2 == 0 {
                        tags::add_to_item(connection, id, rust)?;
                    }
                    if n % 3 == 0 {
                        tags::add_to_item(connection, id, gnome)?;
                    }
                    ids.push(id);
                }
                Ok((ids, (folder.id, rust, gnome)))
            })
            .await
            .expect("articles");
        let (folder, rust, gnome) = marks;
        let views = [
            View::ToRead,
            View::Liked,
            View::Archive,
            View::Folder(folder),
            View::Tag(rust),
            View::Tag(gnome),
            View::Tag(TagId(999)),
            View::Folder(FolderId(999)),
        ];
        for view in views {
            let (listed, rows) = library
                .call(move |connection| {
                    let listed = items::list(connection, view, None, 100)?;
                    let mut all = Vec::new();
                    for id in 1..=7_i64 {
                        let item = items::get(connection, ItemId(id))?;
                        let tags = tags::of_item(connection, item.id)?;
                        all.push(row(item, tags));
                    }
                    Ok((listed, all))
                })
                .await
                .expect("the lists");
            let mut expected: Vec<ItemId> = rows
                .iter()
                .filter(|row| row.belongs_to(view))
                .map(|row| row.item.id)
                .collect();
            let mut found: Vec<ItemId> = listed.iter().map(|item| item.id).collect();
            expected.sort();
            found.sort();
            assert_eq!(found, expected, "{view:?}");
        }
        assert_eq!(ids.len(), 7);
    }

    #[test]
    fn a_row_says_where_the_article_is() {
        let mut item = placeholder();
        assert_eq!(row(item.clone(), vec![]).place(), Destination::Inbox);
        item.archived = true;
        assert_eq!(row(item.clone(), vec![]).place(), Destination::Archive);
        item.folder_id = Some(FolderId(2));
        assert_eq!(row(item, vec![]).place(), Destination::Folder(FolderId(2)));
    }

    fn placeholder() -> Item {
        Item {
            id: ItemId(1),
            origin: Origin::Url,
            residence: Residence::Local,
            remote_id: None,
            url: None,
            domain: None,
            title: None,
            author: None,
            description: None,
            image_url: None,
            folder_id: None,
            archived: false,
            liked: false,
            progress: None,
            seen: None,
            saved_at: at(1),
            published_at: None,
        }
    }

    fn progress(percentage: f64) -> Progress {
        Progress {
            percentage,
            timestamp: at(5),
        }
    }

    /// A row with the text and what was seen, which the footer reads (the
    /// place is as far, as when only Instapaper's number is there).
    fn reading_row(text: TextState, percentage: Option<f64>) -> Row {
        let mut item = placeholder();
        item.progress = percentage.map(progress);
        item.seen = percentage;
        Row {
            item,
            tags: vec![],
            text,
            folder: None,
        }
    }

    fn minutes(count: u32) -> Option<NonZeroU32> {
        NonZeroU32::new(count)
    }

    #[test]
    fn an_article_not_started_says_how_long_it_takes_to_read() {
        // 238 words a minute, rounded, and one at least when there are words.
        for (words, expected) in [
            (None, None),
            (Some(0), None),
            (Some(1), minutes(1)),
            (Some(238), minutes(1)),
            (Some(2_856), minutes(12)),
            (Some(2_900), minutes(12)),
        ] {
            let row = reading_row(TextState::Ready { words }, None);
            assert_eq!(
                row.reading(),
                Reading::NotStarted { minutes: expected },
                "{words:?} words"
            );
        }
        // A progress of nothing is not started either.
        let row = reading_row(TextState::Ready { words: Some(2_856) }, Some(0.0));
        assert_eq!(
            row.reading(),
            Reading::NotStarted {
                minutes: minutes(12)
            }
        );
        // The text is not here, but it is not an archived one never opened:
        // there is nothing to count.
        let row = reading_row(TextState::Unavailable, None);
        assert_eq!(row.reading(), Reading::NotStarted { minutes: None });
    }

    #[test]
    fn an_article_on_the_way_says_how_long_is_left() {
        let ready = TextState::Ready { words: Some(2_380) };
        // Ten minutes in all; a half read leaves five.
        let row = reading_row(ready, Some(0.5));
        assert_eq!(
            row.reading(),
            Reading::Started {
                progress: 0.5,
                left: minutes(5)
            }
        );
        // The words left are a few: one minute at least, never "0 min left".
        let row = reading_row(ready, Some(0.999));
        assert_eq!(
            row.reading(),
            Reading::Started {
                progress: 0.999,
                left: minutes(1)
            }
        );
        // Started, with no words to count: the ring still shows.
        let row = reading_row(TextState::Unavailable, Some(0.3));
        assert_eq!(
            row.reading(),
            Reading::Started {
                progress: 0.3,
                left: None
            }
        );
        // An article that has a position is started, even if its text is gone
        // from this device.
        let row = reading_row(TextState::NotDownloaded, Some(0.3));
        assert!(matches!(row.reading(), Reading::Started { .. }));
    }

    #[test]
    fn an_article_is_finished_at_a_progress_of_one_and_not_before() {
        for text in [
            TextState::Ready { words: Some(500) },
            TextState::NotDownloaded,
            TextState::Unavailable,
        ] {
            assert_eq!(
                reading_row(text, Some(1.0)).reading(),
                Reading::Finished,
                "{text:?}"
            );
        }
        // The reader stops at 99% until it is finished.
        let row = reading_row(TextState::Ready { words: Some(5_000) }, Some(0.99));
        assert!(matches!(row.reading(), Reading::Started { .. }));
    }

    #[test]
    fn the_row_shows_what_was_seen_and_not_the_place() {
        let ready = TextState::Ready { words: Some(2_380) };
        // The first visible line is at a fifth, the last one at six tenths: the
        // ring and the minutes follow the last one.
        let mut row = reading_row(ready, Some(0.2));
        row.item.seen = Some(0.6);
        assert_eq!(
            row.reading(),
            Reading::Started {
                progress: 0.6,
                left: minutes(4)
            }
        );
        // Seen to the end: finished, whatever the place is.
        row.item.seen = Some(1.0);
        assert_eq!(row.reading(), Reading::Finished);
        // Nothing seen but a place (a number that only came from Instapaper,
        // before the library kept the other): the place stands for both.
        row.item.seen = None;
        assert_eq!(
            row.reading(),
            Reading::Started {
                progress: 0.2,
                left: minutes(8)
            }
        );
    }

    #[test]
    fn an_article_whose_text_never_came_says_it_is_not_downloaded() {
        let row = reading_row(TextState::NotDownloaded, None);
        assert_eq!(row.reading(), Reading::NotDownloaded);
        // Only when it was never opened: a position beats it.
        let row = reading_row(TextState::NotDownloaded, Some(0.0));
        assert_eq!(row.reading(), Reading::NotDownloaded);
    }

    #[test]
    fn the_state_of_a_text_follows_what_the_library_has() {
        assert_eq!(TextState::from(&Text::NotFetched), TextState::NotDownloaded);
        assert_eq!(TextState::from(&Text::Unavailable), TextState::Unavailable);
        assert_eq!(
            TextState::from(&Text::Ready(content(Some(12)))),
            TextState::Ready { words: Some(12) }
        );
    }

    #[test]
    fn a_text_is_ready_missing_unavailable_or_damaged() {
        assert_eq!(
            ArticleText::from_library(Ok(Text::NotFetched)),
            Ok(ArticleText::NotDownloaded)
        );
        assert_eq!(
            ArticleText::from_library(Ok(Text::Unavailable)),
            Ok(ArticleText::Unavailable)
        );
        assert_eq!(
            ArticleText::from_library(Err(LibraryError::InvalidData)),
            Ok(ArticleText::Damaged)
        );
        assert_eq!(
            ArticleText::from_library(Err(LibraryError::NotFound)),
            Err(LibraryError::NotFound)
        );
        let ready = content(Some(3));
        assert_eq!(
            ArticleText::from_library(Ok(Text::Ready(ready.clone()))),
            Ok(ArticleText::Ready(Box::new(ready)))
        );
    }

    #[tokio::test]
    async fn the_sidebar_counts_the_lists_and_keeps_the_top_tags() {
        let library = Library::open_in_memory().await.expect("a library");
        let sidebar = library
            .call(|connection| {
                let folder = folders::create(connection, "Reads", Residence::Local)?;
                folders::create(connection, "Later", Residence::Local)?;
                let busy = tags::create(connection, "busy")?;
                let quiet = tags::create(connection, "quiet")?;
                tags::create(connection, "unused")?;
                for n in 0..3_i64 {
                    let mut new = article(Residence::Local, 10 + n);
                    new.archived = n == 0;
                    new.liked = n == 1;
                    new.folder_id = (n == 2).then_some(folder.id);
                    let (id, _) = items::upsert(connection, &new)?;
                    tags::add_to_item(connection, id, busy)?;
                    if n == 0 {
                        tags::add_to_item(connection, id, quiet)?;
                    }
                }
                Sidebar::read(connection, 2, None)
            })
            .await
            .expect("the sidebar");
        assert_eq!(
            (sidebar.inbox, sidebar.favorites, sidebar.archive),
            (1, 1, 1)
        );
        let counts: Vec<(&str, u64)> = sidebar
            .folders
            .iter()
            .map(|entry| (entry.folder.title.as_str(), entry.items))
            .collect();
        assert_eq!(counts, [("Reads", 1), ("Later", 0)]);
        // The tag that has no article is not counted, nor shown.
        assert_eq!(sidebar.tags_total, 2);
        assert_eq!(sidebar.open_tag, None);
        let names: Vec<&str> = sidebar
            .tags
            .iter()
            .map(|count| count.tag.name.as_str())
            .collect();
        assert_eq!(names, ["busy", "quiet"]);
    }

    #[tokio::test]
    async fn the_open_tag_comes_with_its_count_wherever_it_stands() {
        let library = Library::open_in_memory().await.expect("a library");
        let (unused, rare, sidebar) = library
            .call(|connection| {
                let busy = tags::create(connection, "busy")?;
                let rare = tags::create(connection, "rare")?;
                let unused = tags::create(connection, "unused")?;
                for n in 0..3_i64 {
                    let (id, _) = items::upsert(connection, &article(Residence::Local, 10 + n))?;
                    tags::add_to_item(connection, id, busy)?;
                    if n == 0 {
                        tags::add_to_item(connection, id, rare)?;
                    }
                }
                let sidebar = Sidebar::read(connection, 1, Some(rare))?;
                Ok((unused, rare, sidebar))
            })
            .await
            .expect("the sidebar");
        // Only the first tag is in the list; the open one is not.
        assert_eq!(sidebar.tags.len(), 1);
        assert_eq!(sidebar.tags_total, 2);
        let open = sidebar.open_tag.expect("the open tag");
        assert_eq!((open.tag.id, open.items), (rare, 1));
        // A tag that has no article is not in the list, but when it is the
        // one that is open its count is there: nothing.
        let sidebar = library
            .call(move |connection| Sidebar::read(connection, 5, Some(unused)))
            .await
            .expect("the sidebar");
        assert!(sidebar.tags.iter().all(|count| count.tag.id != unused));
        let open = sidebar.open_tag.expect("the open tag");
        assert_eq!((open.tag.id, open.items), (unused, 0));
        // A tag that does not exist is nothing.
        let sidebar = library
            .call(|connection| Sidebar::read(connection, 5, Some(TagId(999))))
            .await
            .expect("the sidebar");
        assert_eq!(sidebar.open_tag, None);
    }

    #[tokio::test]
    async fn a_folder_only_in_lectern_is_offered_but_refused_to_an_article_on_instapaper() {
        let library = Library::open_in_memory().await.expect("a library");
        let (local_item, remote_item, remote_folder) = library
            .call(|connection| {
                let local = folders::create(connection, "Mine", Residence::Local)?;
                let remote = folders::create(connection, "Theirs", Residence::Instapaper)?;
                let (local_item, _) = items::upsert(connection, &article(Residence::Local, 1))?;
                let (remote_item, _) =
                    items::upsert(connection, &article(Residence::Instapaper, 2))?;
                assert_eq!(local.title, "Mine");
                Ok((local_item, remote_item, remote.id))
            })
            .await
            .expect("articles");
        for (id, accepts) in [(local_item, [true, true]), (remote_item, [false, true])] {
            let choices = library
                .call(move |connection| MoveChoices::read(connection, id))
                .await
                .expect("the choices");
            assert_eq!(choices.current, Destination::Inbox);
            let seen: Vec<bool> = choices
                .folders
                .iter()
                .map(|choice| choice.accepts)
                .collect();
            assert_eq!(seen, accepts);
        }
        // What the choices say is what the library does.
        let local_folder = library
            .call(|connection| Ok(folders::list(connection)?[0].id))
            .await
            .expect("a folder");
        let refused = library
            .call(move |connection| items::set_folder(connection, remote_item, Some(local_folder)))
            .await;
        assert_eq!(refused, Err(LibraryError::LocalFolder));
        let taken = library
            .call(move |connection| items::set_folder(connection, remote_item, Some(remote_folder)))
            .await;
        assert!(taken.is_ok());
        let missing = library
            .call(|connection| MoveChoices::read(connection, ItemId(999)))
            .await;
        assert_eq!(missing, Err(LibraryError::NotFound));
    }
}
