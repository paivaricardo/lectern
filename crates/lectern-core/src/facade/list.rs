// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The order of a list, and the part of it that a screen has loaded.
//!
//! A screen shows the first pages of a list and loads the next ones as the
//! reader goes down. An event says that an article changed; whether the screen
//! must show it, and where, is a question of order: an article that now
//! belongs to the list but sorts **after** the last row loaded is not shown,
//! since the next page brings it; one that sorts before it is inserted where
//! it goes. The core owns that rule, so that no screen writes its own.
//!
//! [`Position`] is the place of an article in the order of every list: newest
//! first, the one with the greater id first among those saved in the same
//! second. It is `Ord`, with the first in the list the least. [`Stretch`] is
//! what a screen has loaded, from the top to the last row it holds.

use jiff::Timestamp;

use super::row::{Page, Row};
use crate::library::items::Cursor;
use crate::library::types::{Item, ItemId, View};

/// Where an article is in a list: the order of `items::list` (`saved_at`
/// descending, then id descending). The least position is the first row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position {
    saved_at: Timestamp,
    id: ItemId,
}

impl Position {
    pub fn of(item: &Item) -> Self {
        Self {
            saved_at: item.saved_at,
            id: item.id,
        }
    }

    /// The cursor that asks for the page after this row.
    pub fn cursor(self) -> Cursor {
        Cursor {
            saved_at: self.saved_at,
            id: self.id,
        }
    }
}

impl From<Cursor> for Position {
    fn from(cursor: Cursor) -> Self {
        Self {
            saved_at: cursor.saved_at,
            id: cursor.id,
        }
    }
}

impl Ord for Position {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Newest first: the greater time is the lesser position.
        other
            .saved_at
            .cmp(&self.saved_at)
            .then_with(|| other.id.cmp(&self.id))
    }
}

impl PartialOrd for Position {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The part of a list that a screen holds: from its first row to the last row
/// loaded, and whether that is the whole list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stretch {
    last: Option<Position>,
    whole: bool,
}

impl Stretch {
    /// Nothing loaded yet: no row falls in it, since the first page will bring
    /// every row there is.
    pub fn nothing() -> Self {
        Self::default()
    }

    /// What `page` loaded, as the first page of a list.
    pub fn first(page: &Page) -> Self {
        let mut stretch = Self::nothing();
        stretch.extend(page);
        stretch
    }

    /// Adds the page that came after the stretch (the `next` of the last one).
    /// A page with no `next` ends the list: the stretch is the whole of it.
    pub fn extend(&mut self, page: &Page) {
        if let Some(row) = page.rows.last() {
            self.last = Some(Position::of(&row.item));
        }
        self.whole = page.next.is_none();
    }

    /// Where the next page begins, or `None` when the list is whole.
    pub fn next(&self) -> Option<Cursor> {
        if self.whole {
            None
        } else {
            self.last.map(Position::cursor)
        }
    }

    /// Whether the stretch is the whole list.
    pub fn is_whole(&self) -> bool {
        self.whole
    }

    /// Whether a row at `position` is in the part loaded: not after the last
    /// row, unless the list is whole.
    pub fn covers(&self, position: Position) -> bool {
        self.whole || self.last.is_some_and(|last| position <= last)
    }

    /// Whether a screen that shows `view` and holds this stretch shows `row`:
    /// it belongs to the list ([`Row::belongs_to`]) and falls in the part
    /// loaded. A row for which this is false and that the screen holds is
    /// removed; one that it does not hold is not inserted (the next page
    /// brings it, if it belongs).
    pub fn shows(&self, view: View, row: &Row) -> bool {
        row.belongs_to(view) && self.covers(row.position())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facade::row::{Row, TextState};
    use crate::library::connection::Library;
    use crate::library::items::{self, NewItem};
    use crate::library::types::{Origin, Residence};

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).expect("a time")
    }

    fn item(id: i64, saved: i64) -> Item {
        Item {
            id: ItemId(id),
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
            saved_at: at(saved),
            published_at: None,
        }
    }

    fn row(id: i64, saved: i64) -> Row {
        Row {
            item: item(id, saved),
            tags: Vec::new(),
            text: TextState::NotDownloaded,
            folder: None,
        }
    }

    fn page(rows: &[(i64, i64)], more: bool) -> Page {
        let rows: Vec<Row> = rows.iter().map(|&(id, saved)| row(id, saved)).collect();
        let next = more
            .then(|| rows.last().map(|row| Position::of(&row.item).cursor()))
            .flatten();
        Page { rows, next }
    }

    #[test]
    fn positions_are_in_the_order_of_a_list_newest_first_and_the_greater_id_first() {
        let newest = Position::of(&item(1, 30));
        let later_id = Position::of(&item(9, 20));
        let same_second = Position::of(&item(3, 20));
        let oldest = Position::of(&item(99, 10));
        let mut positions = [oldest, same_second, newest, later_id];
        positions.sort();
        assert_eq!(positions, [newest, later_id, same_second, oldest]);
    }

    #[tokio::test]
    async fn the_order_is_the_one_the_library_lists_in() {
        let library = Library::open_in_memory().await.expect("a library");
        let listed = library
            .call(|connection| {
                // Saved in the same second, and out of order.
                for (second, url) in [(20, "a"), (10, "b"), (20, "c"), (30, "d"), (20, "e")] {
                    let mut new = NewItem::new(Origin::Url, Residence::Local, at(second));
                    new.url = Some(format!("https://example.org/{url}"));
                    items::upsert(connection, &new)?;
                }
                items::list(connection, View::ToRead, None, 100)
            })
            .await
            .expect("a list");
        let mut sorted: Vec<Position> = listed.iter().map(Position::of).collect();
        let before = sorted.clone();
        sorted.sort();
        assert_eq!(
            sorted, before,
            "the library's order is the order of Position"
        );
        // And a cursor of the library is a position of the same place.
        let cursor = Cursor::from(&listed[1]);
        assert_eq!(Position::from(cursor), Position::of(&listed[1]));
        assert_eq!(Position::of(&listed[1]).cursor(), cursor);
    }

    #[test]
    fn nothing_is_loaded_and_nothing_falls_in_it() {
        let stretch = Stretch::nothing();
        assert!(!stretch.covers(Position::of(&item(1, 10))));
        assert!(!stretch.is_whole());
        assert_eq!(stretch.next(), None);
    }

    #[test]
    fn a_row_falls_in_the_stretch_up_to_the_last_row_loaded() {
        let stretch = Stretch::first(&page(&[(5, 50), (4, 40), (3, 30)], true));
        assert!(!stretch.is_whole());
        // Newer than the last row: inside, as the screen holds it or should.
        assert!(stretch.covers(Position::of(&item(9, 99))));
        // The last row itself, and a row of the same second with a lesser id
        // that sorts after it: only the first is inside.
        assert!(stretch.covers(Position::of(&item(3, 30))));
        assert!(stretch.covers(Position::of(&item(4, 30))));
        assert!(!stretch.covers(Position::of(&item(2, 30))));
        // Older: the next page brings it.
        assert!(!stretch.covers(Position::of(&item(1, 10))));
        assert_eq!(
            stretch.next().map(Position::from),
            Some(Position::of(&item(3, 30)))
        );
    }

    #[test]
    fn a_whole_list_covers_every_row_even_an_older_one() {
        let mut stretch = Stretch::first(&page(&[(5, 50), (4, 40)], true));
        assert!(!stretch.covers(Position::of(&item(1, 10))));
        stretch.extend(&page(&[(3, 30)], false));
        assert!(stretch.is_whole());
        assert_eq!(stretch.next(), None);
        assert!(stretch.covers(Position::of(&item(1, 10))));
        // An empty list is whole too: a new row is the first one.
        let empty = Stretch::first(&page(&[], false));
        assert!(empty.covers(Position::of(&item(1, 10))));
    }

    #[test]
    fn a_screen_shows_the_rows_that_belong_and_fall_in_what_it_loaded() {
        let stretch = Stretch::first(&page(&[(5, 50), (4, 40)], true));
        let view = View::ToRead;
        // Belongs and is inside.
        assert!(stretch.shows(view, &row(6, 60)));
        // Belongs, but sorts after the last row: not inserted.
        assert!(!stretch.shows(view, &row(1, 10)));
        // Inside, but archived: it left the list.
        let mut archived = row(6, 60);
        archived.item.archived = true;
        assert!(!stretch.shows(view, &archived));
        assert!(stretch.shows(View::Archive, &archived));
    }

    #[test]
    fn extending_with_an_empty_page_keeps_the_last_row() {
        let mut stretch = Stretch::first(&page(&[(5, 50), (4, 40)], true));
        stretch.extend(&Page {
            rows: Vec::new(),
            next: Some(Position::of(&item(4, 40)).cursor()),
        });
        assert!(stretch.covers(Position::of(&item(4, 40))));
        assert!(!stretch.covers(Position::of(&item(1, 10))));
    }
}
