// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A list that keeps itself true: what every list and every page of results
//! of the app uses (the list, the results of a search, the articles of a tag).
//!
//! [`Listing`] puts [`Held`], [`Refresh`] and [`Latest`] together as a plain
//! struct with no widget and no core in it: each method takes what happened
//! (an event, an answer) and says what to do ([`Outcome`]): the changes to
//! apply to the widget, in order, the questions to ask the core, and the error
//! to show. The screen is only the glue (`src/example/mod.rs` is the model),
//! and the rules are tested here with no display and no timing: a test hands
//! over the answers in the order it wants, as a slow network would.
//!
//! The rules, each with a test below:
//!
//! 1. One question at a time about the rows that changed. An old answer about
//!    some articles is applied minus what changed or left since, and those are
//!    asked again. It is never dropped whole (the rows it brings that did not
//!    change are true) and never applied over a newer one.
//! 2. A reload removes every held row that did not come in the page.
//! 3. An error of a reload is told, not swallowed. A question about some rows
//!    that fails is followed by a reload, which covers it, and which tells the
//!    error if it fails too: one failure is told once.
//! 4. Only the last reload counts, and a reload takes the page that was on its
//!    way with it.
//! 5. What changed or left while a page was on its way is newer than the page:
//!    the page does not touch it, and what changed is asked for once more when
//!    the page is in its place.

use lectern_core::facade::events::{Articles, Came};
use lectern_core::facade::row::{Page, Row};
use lectern_core::facade::{Event, FacadeError};
use lectern_core::library::items::Cursor;
use lectern_core::library::types::{ItemId, View};

use super::latest::{Latest, Ticket};
use super::rows::{Change, Held, News, Question, Refresh};

/// What to ask the core. The screen asks, awaits on the GTK thread and hands
/// the answer back with the same ticket.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// `core.list(view, None, size)`: the first rows of the section.
    Reload {
        ticket: Ticket,
        view: View,
        size: u32,
    },
    /// `core.list(view, Some(after), size)`: the next page.
    Page {
        ticket: Ticket,
        view: View,
        after: Cursor,
        size: u32,
    },
    /// `core.rows(question.items)`: the articles that changed.
    Rows(Question),
}

/// What the screen does after each call, in this order: apply the changes,
/// ask the questions, show the error.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub changes: Vec<Change>,
    pub asks: Vec<Ask>,
    /// The sentence to show comes from `words::sentence(&error)`.
    pub error: Option<FacadeError>,
}

/// The rows of a section, kept true.
#[derive(Debug)]
pub struct Listing {
    held: Held,
    refresh: Refresh,
    /// The reloads: only the last counts.
    reloads: Latest,
    /// The pages: a reload makes the page on its way old.
    pages: Latest,
    reloading: bool,
    paging: bool,
    /// What the core said since the reload, or the page, that is on its way
    /// was asked for.
    news: News,
    page: u32,
}

impl Listing {
    /// A list of `view` that asks for `page` rows at a time. It holds nothing
    /// until the first `Event::Reload`, which the subscription sends first.
    pub fn new(view: View, page: u32) -> Self {
        Self {
            held: Held::new(view),
            refresh: Refresh::default(),
            reloads: Latest::default(),
            pages: Latest::default(),
            reloading: false,
            paging: false,
            news: News::default(),
            page,
        }
    }

    pub fn held(&self) -> &Held {
        &self.held
    }

    /// The person chose a row.
    pub fn select(&mut self, item: Option<ItemId>) {
        self.held.select(item);
    }

    /// Whether a reload is on its way: the screen may show a spinner.
    pub fn is_loading(&self) -> bool {
        self.reloading
    }

    /// Another section: the rows of the old one go, and the new one loads.
    pub fn show(&mut self, view: View) -> Outcome {
        let changes = self.held.show(view);
        let mut outcome = self.reload();
        outcome.changes = changes;
        outcome
    }

    /// What the core said.
    pub fn on_event(&mut self, event: &Event) -> Outcome {
        match event {
            // The first event of a subscription, and what a lag turns into.
            Event::Reload | Event::Articles(Articles::Unknown) => self.reload(),
            Event::Articles(Articles::Changed { items }) => {
                self.news.changed(items);
                self.ask_for(items.clone())
            }
            // The row says "Not downloaded" until its text comes, and its
            // reading time after that.
            Event::Downloaded {
                item,
                came: Came::Text,
            } => {
                self.news.changed(&[*item]);
                self.ask_for(vec![*item])
            }
            Event::Articles(Articles::Removed { items }) => {
                self.news.removed(items);
                self.refresh.removed(items);
                Outcome {
                    changes: self.held.removed(items),
                    ..Outcome::default()
                }
            }
            _ => Outcome::default(),
        }
    }

    /// The answer of an `Ask::Reload`.
    pub fn reloaded(&mut self, ticket: Ticket, answer: Result<Page, FacadeError>) -> Outcome {
        if !self.reloads.is_current(ticket) {
            return Outcome::default();
        }
        self.reloading = false;
        match answer {
            Ok(page) => {
                let changes = self.held.reloaded(page, &self.news);
                self.after_a_page(changes)
            }
            Err(error) => Outcome {
                error: Some(error),
                ..Outcome::default()
            },
        }
    }

    /// The person reached the end of the rows: ask for the next page, unless
    /// the list is whole, or a reload or a page is on its way.
    pub fn more(&mut self) -> Option<Ask> {
        if self.reloading || self.paging {
            return None;
        }
        let after = self.held.next_page()?;
        self.paging = true;
        self.news = News::default();
        Some(Ask::Page {
            ticket: self.pages.ask(),
            view: self.held.view(),
            after,
            size: self.page,
        })
    }

    /// The answer of an `Ask::Page`.
    pub fn paged(&mut self, ticket: Ticket, answer: Result<Page, FacadeError>) -> Outcome {
        if !self.pages.is_current(ticket) {
            return Outcome::default();
        }
        self.paging = false;
        match answer {
            Ok(page) => {
                let changes = self.held.extended(page, &self.news);
                self.after_a_page(changes)
            }
            Err(error) => Outcome {
                error: Some(error),
                ..Outcome::default()
            },
        }
    }

    /// The answer of an `Ask::Rows`.
    pub fn rows_answered(
        &mut self,
        question: &Question,
        answer: Result<Vec<Row>, FacadeError>,
    ) -> Outcome {
        match answer {
            Ok(rows) => {
                let answer = self.refresh.answered(question.ticket, rows);
                Outcome {
                    changes: self.held.changed(answer.apply),
                    asks: answer.next.map(Ask::Rows).into_iter().collect(),
                    error: None,
                }
            }
            // What the question was about is not known now: a reload asks for
            // everything, and tells the error if it fails too. The error of a
            // question that a reload covered already is not news.
            Err(_) if self.refresh.is_current(question.ticket) => self.reload(),
            Err(_) => Outcome::default(),
        }
    }

    /// One question about these articles, now or when the one that is out is
    /// answered.
    fn ask_for(&mut self, items: Vec<ItemId>) -> Outcome {
        Outcome {
            asks: self
                .refresh
                .changed(items)
                .map(Ask::Rows)
                .into_iter()
                .collect(),
            ..Outcome::default()
        }
    }

    /// A page is in its place: what changed while it was on its way is asked
    /// for, since the answers that came meanwhile were judged by the rows that
    /// the list had before it.
    fn after_a_page(&mut self, changes: Vec<Change>) -> Outcome {
        let items = std::mem::take(&mut self.news).to_ask();
        let mut outcome = if items.is_empty() {
            Outcome::default()
        } else {
            self.ask_for(items)
        };
        outcome.changes = changes;
        outcome
    }

    fn reload(&mut self) -> Outcome {
        // What was asked about some articles is covered by the reload; what
        // comes of it is dropped when it arrives.
        self.refresh.reset();
        self.pages.cancel();
        self.paging = false;
        self.reloading = true;
        self.news = News::default();
        Outcome {
            asks: vec![Ask::Reload {
                ticket: self.reloads.ask(),
                view: self.held.view(),
                size: self.held.reload_size(self.page),
            }],
            ..Outcome::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use lectern_core::facade::row::Row;

    use super::*;
    use crate::contract::INBOX;
    use crate::testing::fixture::Fixture;

    const PAGE: u32 = 4;

    /// Ten articles, newest first: ids 10, 9 ... 1.
    fn ten() -> (Fixture, Vec<Row>) {
        let fixture = Fixture::with_articles(10);
        let rows = fixture.rows();
        (fixture, rows)
    }

    fn row(rows: &[Row], id: i64) -> Row {
        rows.iter()
            .find(|row| row.item.id.0 == id)
            .expect("that row")
            .clone()
    }

    fn page(rows: &[Row], ids: &[i64], whole: bool) -> Page {
        let rows: Vec<Row> = ids.iter().map(|id| row(rows, *id)).collect();
        Page {
            next: rows
                .last()
                .filter(|_| !whole)
                .map(|row| Cursor::from(&row.item)),
            rows,
        }
    }

    fn ids(listing: &Listing) -> Vec<i64> {
        listing
            .held()
            .rows()
            .iter()
            .map(|row| row.item.id.0)
            .collect()
    }

    fn ticket_of(outcome: &Outcome) -> Ticket {
        match outcome.asks.as_slice() {
            [Ask::Reload { ticket, .. } | Ask::Page { ticket, .. }] => *ticket,
            other => panic!("one question of a page was expected: {other:?}"),
        }
    }

    fn question_of(outcome: &Outcome) -> Question {
        match outcome.asks.as_slice() {
            [Ask::Rows(question)] => question.clone(),
            other => panic!("one question about rows was expected: {other:?}"),
        }
    }

    /// A listing that has loaded 10, 9, 8, 7.
    fn loaded(rows: &[Row]) -> Listing {
        let mut listing = Listing::new(INBOX, PAGE);
        let outcome = listing.on_event(&Event::Reload);
        let ticket = ticket_of(&outcome);
        assert_eq!(
            outcome.asks,
            [Ask::Reload {
                ticket,
                view: INBOX,
                size: PAGE
            }]
        );
        listing.reloaded(ticket, Ok(page(rows, &[10, 9, 8, 7], false)));
        assert_eq!(ids(&listing), [10, 9, 8, 7]);
        listing
    }

    #[test]
    fn the_first_event_loads_the_first_page() {
        let (_fixture, rows) = ten();
        let mut listing = Listing::new(INBOX, PAGE);
        assert!(listing.held().is_empty());

        let outcome = listing.on_event(&Event::Reload);
        assert!(listing.is_loading());
        let ticket = ticket_of(&outcome);
        let outcome = listing.reloaded(ticket, Ok(page(&rows, &[10, 9, 8, 7], false)));

        assert!(!listing.is_loading());
        assert_eq!(ids(&listing), [10, 9, 8, 7]);
        assert_eq!(outcome.changes.len(), 4);
        assert!(listing.held().next_page().is_some(), "there is a page 2");
    }

    #[test]
    fn the_second_page_follows_the_first_and_one_at_a_time() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);

        let Some(Ask::Page {
            ticket,
            after,
            size,
            ..
        }) = listing.more()
        else {
            panic!("a page was expected");
        };
        assert_eq!(after.id, ItemId(7), "it begins where the first ends");
        assert_eq!(size, PAGE);
        assert_eq!(listing.more(), None, "one page on its way is enough");

        listing.paged(ticket, Ok(page(&rows, &[7, 6, 5, 4], false)));
        assert_eq!(ids(&listing), [10, 9, 8, 7, 6, 5, 4]);

        let Some(Ask::Page { ticket, .. }) = listing.more() else {
            panic!("a third page was expected");
        };
        listing.paged(ticket, Ok(page(&rows, &[4, 3, 2, 1], true)));
        assert_eq!(ids(&listing), [10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
        assert_eq!(listing.more(), None, "the list is whole");
    }

    #[test]
    fn a_reload_takes_the_page_that_was_on_its_way_with_it() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);
        let Some(Ask::Page {
            ticket: page_ticket,
            ..
        }) = listing.more()
        else {
            panic!("a page was expected");
        };

        let reload = listing.on_event(&Event::Reload);
        assert_eq!(listing.more(), None, "no page while a reload is on its way");
        let outcome = listing.paged(page_ticket, Ok(page(&rows, &[7, 6, 5, 4], false)));

        assert_eq!(outcome, Outcome::default(), "the old page is dropped");
        assert_eq!(ids(&listing), [10, 9, 8, 7]);
        // The reload asks for as many rows as the list held, not the first page.
        assert!(matches!(
            reload.asks.as_slice(),
            [Ask::Reload { size: 4, .. }]
        ));
    }

    #[test]
    fn only_the_last_reload_counts() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);
        let first = ticket_of(&listing.on_event(&Event::Reload));
        let second = ticket_of(&listing.on_event(&Event::Articles(Articles::Unknown)));

        // The second answers first with the truth, the first comes late with
        // what was true before.
        listing.reloaded(second, Ok(page(&rows, &[10, 9, 8], false)));
        let late = listing.reloaded(first, Ok(page(&rows, &[10, 9, 8, 7], false)));

        assert_eq!(late, Outcome::default());
        assert_eq!(ids(&listing), [10, 9, 8]);
    }

    #[test]
    fn an_old_answer_about_some_rows_is_applied_minus_what_changed_since() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);

        // 9 and 8 changed: one question flies.
        let question = question_of(&listing.on_event(&Event::Articles(Articles::Changed {
            items: vec![ItemId(9), ItemId(8)],
        })));
        // While it flies, 8 changes again, and 7 is new in the news.
        let waiting = listing.on_event(&Event::Articles(Articles::Changed {
            items: vec![ItemId(8), ItemId(7)],
        }));
        assert_eq!(waiting.asks, [], "no second question while one flies");

        let mut nine = row(&rows, 9);
        nine.item.title = Some("Nine, renamed".to_owned());
        let mut eight_old = row(&rows, 8);
        eight_old.item.title = Some("Eight, what the old answer says".to_owned());
        let outcome = listing.rows_answered(&question, Ok(vec![nine.clone(), eight_old]));

        // 9 is applied: the old answer was not dropped whole.
        assert_eq!(
            listing.held().rows()[1].item.title.as_deref(),
            Some("Nine, renamed")
        );
        // 8 is not: it changed after the question left, and it is asked again
        // with 7.
        assert_eq!(
            listing.held().rows()[2].item.title.as_deref(),
            Some("Article 8")
        );
        assert_eq!(outcome.changes.len(), 1);
        let next = question_of(&outcome);
        assert_eq!(
            next.items,
            [ItemId(7), ItemId(8)],
            "what waited is asked, in one question"
        );
    }

    #[test]
    fn an_old_answer_does_not_put_back_a_row_that_left_or_that_a_reload_replaced() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);

        // 9 changed, and while the answer is on its way 9 was archived on the
        // phone: the core says it is gone.
        let question = question_of(&listing.on_event(&Event::Articles(Articles::Changed {
            items: vec![ItemId(9)],
        })));
        listing.on_event(&Event::Articles(Articles::Removed {
            items: vec![ItemId(9)],
        }));
        assert_eq!(ids(&listing), [10, 8, 7]);
        let outcome = listing.rows_answered(&question, Ok(vec![row(&rows, 9)]));
        assert_eq!(ids(&listing), [10, 8, 7], "a row that left stays out");
        assert_eq!(outcome, Outcome::default());

        // A reload covers everything: the answer that was on its way is
        // dropped when it comes, with its error if it fails, and it does not
        // touch the question that was asked after the reload.
        let old = question_of(&listing.on_event(&Event::Articles(Articles::Changed {
            items: vec![ItemId(8)],
        })));
        let reload = listing.on_event(&Event::Reload);
        let ticket = ticket_of(&reload);
        listing.reloaded(ticket, Ok(page(&rows, &[10, 8, 7], false)));
        let new = question_of(&listing.on_event(&Event::Articles(Articles::Changed {
            items: vec![ItemId(7)],
        })));

        let mut eight = row(&rows, 8);
        eight.item.title = Some("Eight, from the question before the reload".to_owned());
        assert_eq!(
            listing.rows_answered(&old, Ok(vec![eight])),
            Outcome::default()
        );
        assert_eq!(
            listing.rows_answered(&old, Err(FacadeError::Closed)).error,
            None,
            "the error of an old question is not news"
        );
        // The question that was asked after the reload is still the one in
        // flight, and its answer is applied.
        let mut seven = row(&rows, 7);
        seven.item.title = Some("Seven, renamed".to_owned());
        listing.rows_answered(&new, Ok(vec![seven]));
        assert_eq!(
            listing.held().rows()[2].item.title.as_deref(),
            Some("Seven, renamed")
        );
        assert_eq!(ids(&listing), [10, 8, 7]);
    }

    #[test]
    fn a_reload_removes_what_did_not_come_in_the_page() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);

        // A new article at the top, and the last row archived on the phone: the
        // page that comes is 11, 10, 9, 8, and 7 is not in it.
        let mut eleven = row(&rows, 10);
        eleven.item.id = ItemId(11);
        eleven.item.saved_at = jiff::Timestamp::from_second(11).expect("a time");
        let mut all = rows.clone();
        all.push(eleven);
        let ticket = ticket_of(&listing.on_event(&Event::Reload));

        let outcome = listing.reloaded(ticket, Ok(page(&all, &[11, 10, 9, 8], false)));

        assert_eq!(
            ids(&listing),
            [11, 10, 9, 8],
            "7 is gone, not left on screen"
        );
        assert!(outcome.changes.contains(&Change::Remove {
            at: 3,
            item: ItemId(7)
        }));
    }

    #[test]
    fn the_error_of_a_reload_is_told_and_what_was_held_stays() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);
        let ticket = ticket_of(&listing.on_event(&Event::Reload));

        let outcome = listing.reloaded(ticket, Err(FacadeError::Closed));

        assert_eq!(outcome.error, Some(FacadeError::Closed));
        assert_eq!(
            ids(&listing),
            [10, 9, 8, 7],
            "a failure does not empty the list"
        );
        assert!(!listing.is_loading());
    }

    #[test]
    fn a_question_about_rows_that_fails_is_followed_by_a_reload_that_tells_the_error() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);
        let question = question_of(&listing.on_event(&Event::Articles(Articles::Changed {
            items: vec![ItemId(9)],
        })));

        let outcome = listing.rows_answered(&question, Err(FacadeError::Closed));

        assert_eq!(outcome.error, None, "one failure is told once");
        let ticket = ticket_of(&outcome);
        assert!(listing.is_loading());
        assert_eq!(
            listing.reloaded(ticket, Err(FacadeError::Closed)).error,
            Some(FacadeError::Closed)
        );
        // A question that fails twice is not the one in flight any more.
        assert_eq!(
            listing.rows_answered(&question, Err(FacadeError::Closed)),
            Outcome::default()
        );
    }

    #[test]
    fn the_text_of_an_article_that_comes_makes_its_row_ask_again_and_its_images_do_not() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);
        let downloaded = |came| Event::Downloaded {
            item: ItemId(9),
            came,
        };

        assert_eq!(
            listing.on_event(&downloaded(Came::Images)),
            Outcome::default()
        );
        let question = question_of(&listing.on_event(&downloaded(Came::Text)));
        assert_eq!(question.items, [ItemId(9)]);
    }

    #[test]
    fn a_reload_read_before_a_change_brings_back_nothing_and_what_changed_is_asked_again() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);
        let reload = ticket_of(&listing.on_event(&Event::Reload));

        // The core read the page, and then 10 was archived, 9 was deleted and
        // 6 was renamed. The row of 10 is answered before the page arrives.
        let question = question_of(&listing.on_event(&Event::Articles(Articles::Changed {
            items: vec![ItemId(10), ItemId(6)],
        })));
        listing.on_event(&Event::Articles(Articles::Removed {
            items: vec![ItemId(9)],
        }));
        let mut ten = row(&rows, 10);
        ten.item.archived = true;
        let mut six = row(&rows, 6);
        six.item.title = Some("Six, renamed".to_owned());
        listing.rows_answered(&question, Ok(vec![ten.clone(), six.clone()]));
        assert_eq!(ids(&listing), [8, 7], "6 is after the rows of the list");

        let outcome = listing.reloaded(reload, Ok(page(&rows, &[10, 9, 8, 7, 6], false)));

        assert_eq!(ids(&listing), [8, 7], "neither 10 nor 9 comes back");
        // The list now goes down to 6, and the answer about it came too early.
        let question = question_of(&outcome);
        assert_eq!(question.items, [ItemId(6), ItemId(10)]);
        listing.rows_answered(&question, Ok(vec![ten, six.clone()]));
        assert_eq!(ids(&listing), [8, 7, 6]);
        assert_eq!(listing.held().rows()[2], six);
    }

    #[test]
    fn the_next_page_read_before_a_change_brings_back_nothing_either() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);
        // What changed before the page was asked for is in it: not news.
        let before = question_of(&listing.on_event(&Event::Articles(Articles::Changed {
            items: vec![ItemId(4)],
        })));
        listing.rows_answered(&before, Ok(vec![row(&rows, 4)]));
        let Some(Ask::Page { ticket, .. }) = listing.more() else {
            panic!("a page was expected");
        };
        listing.on_event(&Event::Articles(Articles::Removed {
            items: vec![ItemId(6)],
        }));

        let outcome = listing.paged(ticket, Ok(page(&rows, &[6, 5, 4], false)));

        assert_eq!(ids(&listing), [10, 9, 8, 7, 5, 4]);
        assert_eq!(outcome.asks, [], "4 was read after it changed");
    }

    #[test]
    fn a_new_section_empties_the_old_and_loads_the_new() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);

        let outcome = listing.show(View::Archive);

        assert_eq!(
            outcome.changes.len(),
            4,
            "the four rows of the old section go"
        );
        assert!(listing.held().is_empty());
        assert!(matches!(
            outcome.asks.as_slice(),
            [Ask::Reload { view: View::Archive, size, .. }] if *size == PAGE
        ));
    }

    #[test]
    fn a_row_that_stops_belonging_leaves_and_one_that_starts_enters() {
        let (_fixture, rows) = ten();
        let mut listing = loaded(&rows);

        let question = question_of(&listing.on_event(&Event::Articles(Articles::Changed {
            items: vec![ItemId(9), ItemId(3)],
        })));
        let mut nine = row(&rows, 9);
        nine.item.archived = true;
        // 3 came in the list of another section, and is not in the loaded part.
        let outcome = listing.rows_answered(&question, Ok(vec![nine, row(&rows, 3)]));

        assert_eq!(ids(&listing), [10, 8, 7]);
        assert_eq!(
            outcome.changes,
            [Change::Remove {
                at: 1,
                item: ItemId(9)
            }]
        );
    }
}
