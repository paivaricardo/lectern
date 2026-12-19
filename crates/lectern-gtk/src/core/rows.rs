// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a list holds, and how it keeps it true: [`Held`] and [`Refresh`].
//!
//! Every list of the app (an area's list, the results of a search) copies the
//! example screen (`src/example/mod.rs`) and uses these two, so that the four
//! mistakes that the review of the facade found are made in no screen:
//!
//! 1. **One question at a time about the rows that changed.** Two questions in
//!    a row came back swapped in 1 pair of 100. Each is about *other*
//!    articles, so dropping the whole old answer is wrong, and so is applying
//!    it over a newer one. [`Refresh`] asks again only when the question in
//!    flight is answered, remembers the ids that changed or left meanwhile,
//!    skips them in the answer, and asks for the ones that changed.
//! 2. **After a reload, only the rows that came in the page stay.** A new
//!    article at the top and the last row archived on the phone: the row that
//!    is gone must go, not stay on screen for ever.
//! 3. The toast of an action asks `can_undo` before it shows and again at each
//!    reload: that one is the window's (`window::Window::show_notice`).
//! 4. An error of a reload is shown, with the sentence of [`super::words`]:
//!    the example screen does it.
//! 5. **A page is as old as its question.** What changed or left while a page
//!    was on its way ([`News`]) is newer than what the page says about it: an
//!    article archived meanwhile does not come back with the page.
//!
//! Nothing here names a widget. A screen applies the [`Change`]s that come
//! out to its own widget (a `gio::ListStore`, a factory) in the order given:
//! each index is the one that the list has at that point.

use std::collections::BTreeSet;

use lectern_core::facade::list::Stretch;
use lectern_core::facade::row::{Page, Row};
use lectern_core::library::items::Cursor;
use lectern_core::library::types::{ItemId, View};

/// What changed in the rows that a list holds, to apply in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// A row that was not held, inserted where `Row::position` puts it.
    Insert { at: usize, row: Row },
    /// A row that was held, replaced where it is: the selection and the
    /// scroll position stay.
    Update { at: usize, row: Row },
    /// A row that is no longer here.
    Remove { at: usize, item: ItemId },
}

/// What the core said while a page was on its way: about these articles the
/// page is older than the news.
#[derive(Debug, Default)]
pub struct News {
    changed: BTreeSet<ItemId>,
    gone: BTreeSet<ItemId>,
}

impl News {
    /// These articles changed.
    pub fn changed(&mut self, items: &[ItemId]) {
        self.changed.extend(items);
    }

    /// These articles left.
    pub fn removed(&mut self, items: &[ItemId]) {
        for item in items {
            self.changed.remove(item);
            self.gone.insert(*item);
        }
    }

    /// The articles that changed: to ask for once the page is in its place,
    /// since the list may hold none of them, or hold more now.
    pub fn to_ask(&self) -> Vec<ItemId> {
        self.changed.iter().copied().collect()
    }

    fn knows(&self, item: ItemId) -> bool {
        self.changed.contains(&item) || self.gone.contains(&item)
    }
}

/// The rows of one list, in the order of `Row::position` (newest first), how
/// much of the list they are, and the selection.
#[derive(Debug)]
pub struct Held {
    view: View,
    rows: Vec<Row>,
    stretch: Stretch,
    selected: Option<ItemId>,
}

impl Held {
    /// Nothing held, for `view`.
    pub fn new(view: View) -> Self {
        Self {
            view,
            rows: Vec::new(),
            stretch: Stretch::nothing(),
            selected: None,
        }
    }

    pub fn view(&self) -> View {
        self.view
    }

    /// The rows, first row first.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn selected(&self) -> Option<ItemId> {
        self.selected
    }

    /// The person chose a row, or a row was chosen for them.
    pub fn select(&mut self, item: Option<ItemId>) {
        self.selected = item;
    }

    /// How many rows to ask for when the list reloads: as many as it holds,
    /// and a page at least, so that the reader does not lose the place.
    pub fn reload_size(&self, page: u32) -> u32 {
        u32::try_from(self.rows.len()).unwrap_or(page).max(page)
    }

    /// Where the next page begins, when the list is not whole yet.
    pub fn next_page(&self) -> Option<Cursor> {
        self.stretch.next()
    }

    /// A section of its own: nothing of the old one stays. The rows go from
    /// the last to the first, so that each index is the one it has when the
    /// change is applied.
    pub fn show(&mut self, view: View) -> Vec<Change> {
        self.view = view;
        self.stretch = Stretch::nothing();
        self.selected = None;
        let mut changes = Vec::with_capacity(self.rows.len());
        while let Some(row) = self.rows.pop() {
            changes.push(Change::Remove {
                at: self.rows.len(),
                item: row.item.id,
            });
        }
        changes
    }

    /// The answer of a reload: the first rows of the list. Each row that is
    /// held is updated where it is, if it is not the same; each that came and
    /// was not held is inserted; **every held row that did not come is
    /// removed**. About the articles of `news` the page says nothing: what is
    /// held of them stays until they are asked for.
    pub fn reloaded(&mut self, page: Page, news: &News) -> Vec<Change> {
        self.stretch = Stretch::first(&page);
        let came: BTreeSet<ItemId> = page.rows.iter().map(|row| row.item.id).collect();
        let mut changes =
            self.remove_where(|row| !came.contains(&row.item.id) && !news.knows(row.item.id));
        changes.extend(self.put(page.rows, news));
        changes
    }

    /// The answer of the next page: the rows that follow. A row that is held
    /// is replaced, not doubled.
    pub fn extended(&mut self, page: Page, news: &News) -> Vec<Change> {
        self.stretch.extend(&page);
        self.put(page.rows, news)
    }

    /// Puts the rows of a page in their places. They come in the order of the
    /// list, so each is looked for right after the one before it: a reload of
    /// twenty thousand rows that did not change is one walk, and no change.
    fn put(&mut self, rows: Vec<Row>, news: &News) -> Vec<Change> {
        let mut changes = Vec::new();
        let mut expected = 0;
        for row in rows {
            let item = row.item.id;
            if news.knows(item) {
                continue;
            }
            let at = match self.rows.get(expected) {
                Some(held) if held.item.id == item => Some(expected),
                _ => self.rows.iter().position(|held| held.item.id == item),
            };
            let (at, change) = self.upsert(row, at);
            expected = at + 1;
            changes.extend(change);
        }
        changes
    }

    /// Rows that were asked for after a change: a row that belongs to this
    /// list and falls in the part that is loaded is put in its place; any
    /// other is taken out. One that sorts after the last row held is brought
    /// by the next page, not inserted here.
    pub fn changed(&mut self, rows: Vec<Row>) -> Vec<Change> {
        let mut changes = Vec::new();
        for row in rows {
            if self.stretch.shows(self.view, &row) {
                let at = self
                    .rows
                    .iter()
                    .position(|held| held.item.id == row.item.id);
                changes.extend(self.upsert(row, at).1);
            } else {
                changes.extend(self.remove(row.item.id));
            }
        }
        changes
    }

    /// Articles that left the library, or that this list does not show.
    pub fn removed(&mut self, items: &[ItemId]) -> Vec<Change> {
        items.iter().filter_map(|id| self.remove(*id)).collect()
    }

    /// Puts `row` where it is held (`at`), or in its place if it is not held, or
    /// if it was saved again and its place is another one: where it is now, and
    /// what changed, which is nothing for the same row. The selection stays.
    fn upsert(&mut self, row: Row, at: Option<usize>) -> (usize, Vec<Change>) {
        let mut changes = Vec::new();
        if let Some(at) = at {
            if self.rows[at] == row {
                return (at, changes);
            }
            if self.rows[at].position() == row.position() {
                self.rows[at] = row.clone();
                changes.push(Change::Update { at, row });
                return (at, changes);
            }
            self.rows.remove(at);
            changes.push(Change::Remove {
                at,
                item: row.item.id,
            });
        }
        let at = self
            .rows
            .partition_point(|held| held.position() < row.position());
        self.rows.insert(at, row.clone());
        changes.push(Change::Insert { at, row });
        (at, changes)
    }

    fn remove(&mut self, item: ItemId) -> Option<Change> {
        let at = self.rows.iter().position(|held| held.item.id == item)?;
        self.rows.remove(at);
        // The selection goes only with its own row.
        if self.selected == Some(item) {
            self.selected = None;
        }
        Some(Change::Remove { at, item })
    }

    fn remove_where(&mut self, gone: impl Fn(&Row) -> bool) -> Vec<Change> {
        let ids: Vec<ItemId> = self
            .rows
            .iter()
            .filter(|row| gone(row))
            .map(|row| row.item.id)
            .collect();
        ids.into_iter().filter_map(|id| self.remove(id)).collect()
    }
}

/// A question to the core about some articles: `Door::rows`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// Brings the answer back to the question that was asked: an answer whose
    /// ticket is not the current one is dropped.
    pub ticket: u64,
    pub items: Vec<ItemId>,
}

/// What to do with an answer.
#[derive(Debug, Default, PartialEq)]
pub struct Answer {
    /// The rows to put in the list: those that changed or left while the
    /// question was on its way are not here.
    pub apply: Vec<Row>,
    /// The next question, when something changed meanwhile.
    pub next: Option<Question>,
}

/// One question at a time about the rows that changed.
///
/// `changed` says what to ask now, or nothing if a question is out: the ids
/// wait. `removed` says what left. `answered` says which rows of the answer
/// are still true and what to ask next. `reset` is for a reload, which covers
/// everything: the answer that was on its way is dropped when it arrives.
#[derive(Debug, Default)]
pub struct Refresh {
    ticket: u64,
    asked: Option<BTreeSet<ItemId>>,
    /// Asked, and changed or gone since: its answer is older than the news.
    stale: BTreeSet<ItemId>,
    /// Changed while a question was out: to ask next.
    again: BTreeSet<ItemId>,
}

impl Refresh {
    /// Some articles changed.
    pub fn changed(&mut self, items: Vec<ItemId>) -> Option<Question> {
        if self.asked.is_none() {
            return Some(self.ask(items.into_iter().collect()));
        }
        for item in items {
            if self
                .asked
                .as_ref()
                .is_some_and(|asked| asked.contains(&item))
            {
                self.stale.insert(item);
            }
            self.again.insert(item);
        }
        None
    }

    /// Some articles left: no answer about them is true any more, and none is
    /// worth asking for.
    pub fn removed(&mut self, items: &[ItemId]) {
        for item in items {
            self.again.remove(item);
            if self
                .asked
                .as_ref()
                .is_some_and(|asked| asked.contains(item))
            {
                self.stale.insert(*item);
            }
        }
    }

    /// The answer to the question with `ticket`.
    pub fn answered(&mut self, ticket: u64, rows: Vec<Row>) -> Answer {
        if ticket != self.ticket || self.asked.is_none() {
            return Answer::default();
        }
        let stale = std::mem::take(&mut self.stale);
        self.asked = None;
        let apply = rows
            .into_iter()
            .filter(|row| !stale.contains(&row.item.id))
            .collect();
        let again = std::mem::take(&mut self.again);
        let next = (!again.is_empty()).then(|| self.ask(again));
        Answer { apply, next }
    }

    /// Whether `ticket` is the question in flight: the answer of any other
    /// is old, and so is its error.
    pub fn is_current(&self, ticket: u64) -> bool {
        self.asked.is_some() && self.ticket == ticket
    }

    /// A reload covers everything: forget what was asked, and drop the answer
    /// that is on its way when it comes.
    pub fn reset(&mut self) {
        self.ticket += 1;
        self.asked = None;
        self.stale.clear();
        self.again.clear();
    }

    fn ask(&mut self, items: BTreeSet<ItemId>) -> Question {
        self.ticket += 1;
        let question = Question {
            ticket: self.ticket,
            items: items.iter().copied().collect(),
        };
        self.asked = Some(items);
        question
    }
}

#[cfg(test)]
mod tests {
    use lectern_core::facade::row::TextState;
    use lectern_core::library::connection::Library;
    use lectern_core::library::items::{self, NewItem};
    use lectern_core::library::types::{Origin, Residence};
    use relm4::tokio::runtime::Builder;

    use super::*;

    /// Ten articles, saved at second 1 to 10, the id of each the same as the
    /// second it was saved at: the list shows 10 first.
    fn ten() -> Vec<Row> {
        let runtime = Builder::new_current_thread().build().expect("a runtime");
        runtime.block_on(async {
            let library = Library::open_in_memory().await.expect("a library");
            library
                .call(|connection| {
                    let mut rows = Vec::new();
                    for second in 1..=10_i64 {
                        let saved = jiff::Timestamp::from_second(second).expect("a time");
                        let mut new = NewItem::new(Origin::Url, Residence::Local, saved);
                        new.url = Some(format!("https://example.org/{second}"));
                        let (id, _) = items::upsert(connection, &new)?;
                        rows.push(Row {
                            item: items::get(connection, id)?,
                            tags: Vec::new(),
                            text: TextState::NotDownloaded,
                            folder: None,
                        });
                    }
                    Ok(rows)
                })
                .await
                .expect("the articles")
        })
    }

    fn id(row: &Row) -> i64 {
        row.item.id.0
    }

    /// A page of `rows`, which are in the order of the list, newest first.
    fn page(rows: &[&Row], whole: bool) -> Page {
        Page {
            rows: rows.iter().map(|row| (*row).clone()).collect(),
            next: rows
                .last()
                .filter(|_| !whole)
                .map(|row| Cursor::from(&row.item)),
        }
    }

    /// The row saved at second `n` (the ids are the same numbers).
    fn at(rows: &[Row], n: i64) -> &Row {
        rows.iter().find(|row| id(row) == n).expect("that row")
    }

    fn held_ids(held: &Held) -> Vec<i64> {
        held.rows().iter().map(id).collect()
    }

    #[test]
    fn a_reload_takes_out_every_row_that_did_not_come_in_the_page() {
        let all = ten();
        let mut held = Held::new(View::Inbox);
        held.reloaded(
            page(
                &[at(&all, 10), at(&all, 9), at(&all, 8), at(&all, 7)],
                false,
            ),
            &News::default(),
        );
        assert_eq!(held_ids(&held), [10, 9, 8, 7]);

        // A new article at the top, and the last row archived on the phone:
        // the page that comes is 11, 10, 9, 8, and 7 is not in it.
        let mut eleven = at(&all, 10).clone();
        eleven.item.id = ItemId(11);
        eleven.item.saved_at = jiff::Timestamp::from_second(11).expect("a time");
        let changes = held.reloaded(
            page(&[&eleven, at(&all, 10), at(&all, 9), at(&all, 8)], false),
            &News::default(),
        );

        assert_eq!(
            held_ids(&held),
            [11, 10, 9, 8],
            "the row of the phone is gone"
        );
        assert!(changes.contains(&Change::Remove {
            at: 3,
            item: ItemId(7)
        }));
        assert!(changes.iter().any(|change| matches!(
            change,
            Change::Insert { at: 0, row } if id(row) == 11
        )));
    }

    #[test]
    fn a_reload_updates_the_rows_that_stay_where_they_are_and_keeps_the_selection() {
        let all = ten();
        let mut held = Held::new(View::Inbox);
        let first = [at(&all, 10), at(&all, 9), at(&all, 8)];
        held.reloaded(page(&first, false), &News::default());
        held.select(Some(ItemId(9)));

        // 9 was renamed, and the other two are what they were: only 9 is news.
        let mut nine = at(&all, 9).clone();
        nine.item.title = Some("Nine, renamed".to_owned());
        let changes = held.reloaded(
            page(&[at(&all, 10), &nine, at(&all, 8)], false),
            &News::default(),
        );

        assert_eq!(changes, [Change::Update { at: 1, row: nine }]);
        assert_eq!(held.selected(), Some(ItemId(9)));

        // The selection goes only with its own row.
        held.reloaded(page(&[at(&all, 10), at(&all, 8)], false), &News::default());
        assert_eq!(held.selected(), None);
    }

    #[test]
    fn a_reload_asks_for_as_many_rows_as_are_held_and_a_page_at_least() {
        let all = ten();
        let mut held = Held::new(View::Inbox);
        assert_eq!(held.reload_size(50), 50);
        held.reloaded(
            page(&all.iter().rev().collect::<Vec<_>>(), true),
            &News::default(),
        );
        assert_eq!(held.reload_size(4), 10, "the reader keeps the place");
        assert_eq!(held.reload_size(50), 50);
    }

    #[test]
    fn the_next_page_follows_the_stretch_and_a_row_held_is_replaced_not_doubled() {
        let all = ten();
        let mut held = Held::new(View::Inbox);
        held.reloaded(
            page(&[at(&all, 10), at(&all, 9), at(&all, 8)], false),
            &News::default(),
        );
        assert_eq!(
            held.next_page().map(|cursor| cursor.id),
            Some(ItemId(8)),
            "the next page begins where this one ends"
        );

        // The second page repeats the row that the first ended with.
        held.extended(
            page(&[at(&all, 8), at(&all, 7), at(&all, 6)], true),
            &News::default(),
        );

        assert_eq!(held_ids(&held), [10, 9, 8, 7, 6]);
        assert_eq!(held.next_page(), None, "the list is whole");
    }

    #[test]
    fn a_changed_row_goes_in_only_where_the_list_is_loaded_and_only_if_it_belongs() {
        let all = ten();
        let mut held = Held::new(View::Inbox);
        held.reloaded(
            page(&[at(&all, 10), at(&all, 9), at(&all, 8)], false),
            &News::default(),
        );

        // Newer than everything held: in the loaded part, so it goes in.
        let mut newest = at(&all, 10).clone();
        newest.item.id = ItemId(11);
        newest.item.saved_at = jiff::Timestamp::from_second(11).expect("a time");
        // Older than the last row held: page 2 brings it, not this.
        let older = at(&all, 3).clone();
        // Held, and archived since: it leaves this section.
        let mut archived = at(&all, 9).clone();
        archived.item.archived = true;

        let changes = held.changed(vec![newest, older, archived]);

        assert_eq!(held_ids(&held), [11, 10, 8]);
        assert_eq!(
            changes.len(),
            2,
            "the row after the stretch changes nothing"
        );
    }

    #[test]
    fn a_new_section_empties_the_list_from_the_last_row_to_the_first() {
        let all = ten();
        let mut held = Held::new(View::Inbox);
        held.reloaded(
            page(&[at(&all, 10), at(&all, 9), at(&all, 8)], false),
            &News::default(),
        );
        held.select(Some(ItemId(9)));

        let changes = held.show(View::Liked);

        assert_eq!(
            changes
                .iter()
                .map(|change| match change {
                    Change::Remove { at, .. } => *at,
                    other => panic!("{other:?}"),
                })
                .collect::<Vec<_>>(),
            [2, 1, 0]
        );
        assert!(held.is_empty());
        assert_eq!(held.selected(), None);
        assert_eq!(held.view(), View::Liked);
        assert_eq!(held.next_page(), None, "nothing is loaded");
    }

    fn items_of(question: &Question) -> Vec<i64> {
        question.items.iter().map(|item| item.0).collect()
    }

    #[test]
    fn one_question_at_a_time_and_what_changed_meanwhile_is_not_taken_from_the_old_answer() {
        let all = ten();
        let mut refresh = Refresh::default();

        let first = refresh
            .changed(vec![ItemId(1), ItemId(2)])
            .expect("a question");
        assert_eq!(items_of(&first), [1, 2]);
        // 2 changes again, and 3 is new, while the question is out: no second
        // question flies, and 2's answer is older than the news.
        assert_eq!(refresh.changed(vec![ItemId(2), ItemId(3)]), None);

        let answer = refresh.answered(first.ticket, vec![at(&all, 1).clone(), at(&all, 2).clone()]);

        assert_eq!(
            answer.apply.iter().map(id).collect::<Vec<_>>(),
            [1],
            "the old answer about 2 is skipped"
        );
        let next = answer.next.expect("2 and 3 are asked now");
        assert_eq!(items_of(&next), [2, 3]);

        let answer = refresh.answered(next.ticket, vec![at(&all, 2).clone(), at(&all, 3).clone()]);
        assert_eq!(answer.apply.iter().map(id).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(answer.next, None);
    }

    #[test]
    fn an_old_answer_does_not_put_back_a_row_that_left() {
        let all = ten();
        let mut refresh = Refresh::default();
        let question = refresh.changed(vec![ItemId(4)]).expect("a question");

        refresh.removed(&[ItemId(4)]);
        let answer = refresh.answered(question.ticket, vec![at(&all, 4).clone()]);

        assert_eq!(answer, Answer::default(), "nothing to put, nothing to ask");
    }

    #[test]
    fn an_answer_after_a_reload_is_dropped_whatever_it_says() {
        let all = ten();
        let mut refresh = Refresh::default();
        let question = refresh.changed(vec![ItemId(5)]).expect("a question");

        refresh.reset();

        let answer = refresh.answered(question.ticket, vec![at(&all, 5).clone()]);
        assert_eq!(answer, Answer::default());
        // And the next change is asked at once: nothing is out.
        assert!(refresh.changed(vec![ItemId(6)]).is_some());
    }

    #[test]
    fn what_a_page_says_of_the_articles_in_the_news_is_not_taken() {
        let all = ten();
        let mut held = Held::new(View::Inbox);
        held.reloaded(
            page(&[at(&all, 10), at(&all, 8), at(&all, 7)], false),
            &News::default(),
        );
        // While a page was on its way 9 left, 8 was renamed and 7 changed.
        let mut eight = at(&all, 8).clone();
        eight.item.title = Some("Eight, renamed".to_owned());
        held.changed(vec![eight.clone()]);
        let mut news = News::default();
        news.removed(&[ItemId(9)]);
        news.changed(&[ItemId(8), ItemId(7)]);

        // The page was read before all that: it still has 9, the old 8, and no
        // 7, which a newer article pushed out of it.
        let changes = held.reloaded(
            page(&[at(&all, 10), at(&all, 9), at(&all, 8)], false),
            &news,
        );

        assert_eq!(held_ids(&held), [10, 8, 7]);
        assert_eq!(held.rows()[1], eight);
        assert_eq!(changes, []);
        assert_eq!(news.to_ask(), [ItemId(7), ItemId(8)]);
    }

    #[test]
    fn the_last_news_of_an_article_is_the_one_that_counts() {
        let mut news = News::default();
        news.removed(&[ItemId(1)]);
        news.changed(&[ItemId(1), ItemId(2)]);
        news.removed(&[ItemId(2)]);

        assert_eq!(news.to_ask(), [ItemId(1)], "1 came back, and 2 left");
        assert!(news.knows(ItemId(2)), "the page does not bring 2 back");
    }

    #[test]
    fn after_a_row_that_stays_or_enters_the_walk_finds_the_next_ones() {
        let all = ten();
        let mut held = Held::new(View::Inbox);
        held.reloaded(
            page(&[at(&all, 9), at(&all, 8), at(&all, 6), at(&all, 5)], false),
            &News::default(),
        );
        let mut news = News::default();
        news.changed(&[ItemId(8)]);

        let changes = held.reloaded(
            page(
                &[
                    at(&all, 10),
                    at(&all, 9),
                    at(&all, 7),
                    at(&all, 6),
                    at(&all, 5),
                ],
                true,
            ),
            &news,
        );

        assert_eq!(held_ids(&held), [10, 9, 8, 7, 6, 5]);
        assert_eq!(changes.len(), 2, "10 and 7 enter, and nothing else moves");
    }
}
