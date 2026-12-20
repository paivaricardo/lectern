// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the keys of an article do, and in which order (TAR-069): a state
//! machine with no widget and no core, so that every order of events that
//! can lose an Undo or hit the wrong article is a test that runs in
//! milliseconds. `plans/TAR-069.md` has the states and the orders.
//!
//! The screen gives it what happened (a key, an answer, the open article) and
//! does what it answers ([`Step`]). It never decides anything itself.
//!
//! Three rules hold the whole thing:
//!
//! - A command is for the article it was pressed for. It carries the id of its
//!   article from the moment it starts, and an answer is matched by its turn.
//! - One command at a time. A key pressed meanwhile is held (the same key),
//!   or dropped (any other, and Delete).
//! - An article that left the list is **spent**: nothing acts on it until the
//!   open article is another one, which is how a second `A` falls on the next
//!   article and never on the same one twice.

use lectern_core::facade::input::Destination;
use lectern_core::facade::row::Row;
use lectern_core::facade::FacadeError;
use lectern_core::library::LibraryError;

use super::catalog::Id;
use crate::contract::{ItemId, OpenItem, UndoId, View};

/// How many repeats of a key may wait for the one in the air.
const MAY_WAIT: usize = 3;

/// The keys that change an article.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Archive, or Move to Inbox on an archived article: the same key.
    Archive,
    Favorite,
    Delete,
}

impl Key {
    /// The key of an action of the catalog, if the action changes an article.
    pub fn of(id: Id) -> Option<Self> {
        match id {
            Id::Archive => Some(Self::Archive),
            Id::Favorite => Some(Self::Favorite),
            Id::Delete => Some(Self::Delete),
            _ => None,
        }
    }

    /// Whether a repeat of the key may wait for the first press to end and
    /// then act on the article that is open by then. Delete may not: the
    /// article that would be deleted is one the person has not seen, and a key
    /// that auto-repeats would empty the list (plan, "Decisions", 1).
    fn may_wait(self) -> bool {
        self != Self::Delete
    }
}

/// The number of a question to the core, so that an answer is matched with the
/// question it answers and with nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn(u64);

/// What a key asks of the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Move(Destination),
    Like(bool),
    Delete,
}

/// What is said, with the Undo that takes it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    Archived(UndoId),
    MovedToInbox(UndoId),
    Deleted(UndoId),
}

/// What the screen must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Ask the core. The answer comes back with `turn`.
    Do {
        turn: Turn,
        item: ItemId,
        command: Command,
    },
    /// Read the row of the article again, to know where it is now. The answer
    /// comes back with `turn`.
    Read { turn: Turn, item: ItemId },
    /// Say it, with its Undo.
    Say(Said),
    /// A like (or an unlike) was done, and has this entry on the Undo list.
    /// It is not said, since `shell.md` draws no toast for it, but the window
    /// notes where it happened, so that its Undo goes back there.
    Liked(UndoId),
    /// The core refused: the sentence of the error.
    Fail(FacadeError),
    /// The article left the list that is on screen: the list selects the next
    /// one.
    Left(ItemId),
    /// A key waits. After `HOLD`, tell [`Flow::stale`] with this number.
    Hold(u64),
}

/// A command that is under way.
#[derive(Debug)]
struct Flight {
    turn: Turn,
    item: ItemId,
    key: Key,
    command: Command,
    /// The core has answered, and the row is being read.
    reading: bool,
}

/// An article that left the list, and the key that made it leave.
#[derive(Debug, Clone, Copy)]
struct Spent {
    item: ItemId,
    key: Key,
}

/// The keys of the article that is open.
#[derive(Debug)]
pub struct Flow {
    view: View,
    /// A search is open: its results keep the article, wherever it is.
    searching: bool,
    /// The article that is open, as the list last said.
    item: Option<OpenItem>,
    flight: Option<Flight>,
    spent: Option<Spent>,
    /// The repeats that wait, with the number of the timer of each.
    held: Vec<(u64, Key)>,
    next_turn: u64,
    next_hold: u64,
}

impl Flow {
    pub fn new(view: View) -> Self {
        Self {
            view,
            searching: false,
            item: None,
            flight: None,
            spent: None,
            held: Vec::new(),
            next_turn: 0,
            next_hold: 0,
        }
    }

    /// The article that is open, as the buttons show it.
    pub fn item(&self) -> Option<OpenItem> {
        self.item
    }

    /// How many repeats of a key wait, for the tests of the screen.
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.held.len()
    }

    /// The section on screen, and whether a search is open in it. Another
    /// section is another list: nothing that waited for this one is left.
    pub fn showing(&mut self, view: View, searching: bool) {
        if view != self.view {
            self.spent = None;
            self.held.clear();
        }
        self.view = view;
        self.searching = searching;
    }

    /// The article that is open now: the person chose another, the list did,
    /// or the open one changed under the reader.
    pub fn open(&mut self, item: Option<OpenItem>) -> Vec<Step> {
        self.item = item;
        if self
            .spent
            .is_some_and(|spent| Some(spent.item) != item.map(|it| it.id))
        {
            self.spent = None;
        }
        self.advance()
    }

    /// The article that was said to leave is not of the section on screen: a
    /// result that stayed open after its search. No row leaves, nothing else is
    /// chosen, and the keys go on. One that was deleted takes no more keys.
    pub fn stayed(&mut self, item: ItemId) -> Vec<Step> {
        if self
            .spent
            .is_some_and(|spent| spent.item == item && spent.key != Key::Delete)
        {
            self.spent = None;
        }
        self.advance()
    }

    /// The person chose an article by hand (a click, J, K): the keys that
    /// waited were for the one that left, and must not fall on this one.
    pub fn picked(&mut self) {
        self.held.clear();
    }

    /// A key was pressed.
    pub fn press(&mut self, key: Key) -> Vec<Step> {
        if self.item.is_none() {
            return Vec::new();
        }
        let Some(busy) = self.busy_with() else {
            return self.start(key);
        };
        if key != busy || !key.may_wait() || self.held.len() >= MAY_WAIT {
            return Vec::new();
        }
        self.next_hold += 1;
        self.held.push((self.next_hold, key));
        vec![Step::Hold(self.next_hold)]
    }

    /// The core answered a command: its `UndoId`, `None` when nothing changed
    /// (the article was there already), or why it refused.
    pub fn answered(
        &mut self,
        turn: Turn,
        answer: Result<Option<UndoId>, FacadeError>,
    ) -> Vec<Step> {
        let Some(flight) = self
            .flight
            .as_mut()
            .filter(|it| it.turn == turn && !it.reading)
        else {
            return Vec::new();
        };
        let (item, key, command) = (flight.item, flight.key, flight.command);
        let mut steps = match answer {
            Err(error) => {
                self.flight = None;
                vec![Step::Fail(error)]
            }
            // Nothing changed: nothing to say, and nothing to undo.
            Ok(None) => {
                self.flight = None;
                Vec::new()
            }
            Ok(Some(undo)) => match command {
                Command::Move(to) => {
                    flight.reading = true;
                    vec![
                        Step::Say(match to {
                            Destination::Inbox => Said::MovedToInbox(undo),
                            _ => Said::Archived(undo),
                        }),
                        Step::Read { turn, item },
                    ]
                }
                Command::Like(_) => {
                    flight.reading = true;
                    vec![Step::Liked(undo), Step::Read { turn, item }]
                }
                Command::Delete => {
                    self.flight = None;
                    let mut steps = vec![Step::Say(Said::Deleted(undo))];
                    steps.extend(self.leave(item, key));
                    steps
                }
            },
        };
        steps.extend(self.advance());
        steps
    }

    /// The core answered the question of where the article is now.
    pub fn read(&mut self, turn: Turn, row: &Result<Row, FacadeError>) -> Vec<Step> {
        let Some(flight) = self
            .flight
            .as_ref()
            .filter(|it| it.turn == turn && it.reading)
        else {
            return Vec::new();
        };
        let (item, key) = (flight.item, flight.key);
        self.flight = None;
        let mut steps = Vec::new();
        let leaves = match row {
            Ok(row) => {
                // The truth of the core replaces what the buttons showed, if
                // the article is still the one that is open.
                if let Some(open) = self.item.as_mut().filter(|open| open.id == item) {
                    open.archived = row.item.archived;
                    open.liked = row.item.liked;
                }
                !self.searching && !row.belongs_to(self.view)
            }
            // Gone since: deleted here or on another device.
            Err(FacadeError::Library(LibraryError::NotFound)) => true,
            // The command worked. A toast for this one would take the Undo
            // away from the toast of the command, and the core's event tells
            // the list all the same.
            Err(_) => false,
        };
        if leaves {
            steps.extend(self.leave(item, key));
        }
        steps.extend(self.advance());
        steps
    }

    /// A held key waited for too long: it is dropped, and so is what made it
    /// wait. The person has gone elsewhere, and a key must never fall on an
    /// article chosen long after it was pressed.
    pub fn stale(&mut self, hold: u64) {
        let before = self.held.len();
        self.held.retain(|(number, _)| *number != hold);
        if self.held.len() < before && self.flight.is_none() {
            // Nobody moved the selection off the article that left: it is
            // free again, and the keys that came after this one go too, or
            // they would fall on it.
            self.held.clear();
            self.spent = None;
        }
    }

    /// The key that keeps `item` busy, if one does: the one in the air, or the
    /// one that made it leave the list.
    fn busy_with(&self) -> Option<Key> {
        if let Some(flight) = &self.flight {
            return Some(flight.key);
        }
        let open = self.item?.id;
        self.spent
            .filter(|spent| spent.item == open)
            .map(|spent| spent.key)
    }

    /// Starts the command of a key on the article that is open.
    fn start(&mut self, key: Key) -> Vec<Step> {
        let Some(item) = self.item else {
            return Vec::new();
        };
        let command = match key {
            Key::Archive if item.archived => Command::Move(Destination::Inbox),
            Key::Archive => Command::Move(Destination::Archive),
            Key::Favorite => Command::Like(!item.liked),
            Key::Delete => Command::Delete,
        };
        self.next_turn += 1;
        let turn = Turn(self.next_turn);
        self.flight = Some(Flight {
            turn,
            item: item.id,
            key,
            command,
            reading: false,
        });
        vec![Step::Do {
            turn,
            item: item.id,
            command,
        }]
    }

    /// The article left the list: tell it, if it is still the open one.
    fn leave(&mut self, item: ItemId, key: Key) -> Vec<Step> {
        if self.item.is_some_and(|open| open.id == item) {
            self.spent = Some(Spent { item, key });
            vec![Step::Left(item)]
        } else {
            Vec::new()
        }
    }

    /// Starts the first key that waits, if the way is clear.
    fn advance(&mut self) -> Vec<Step> {
        if self.flight.is_some() || self.held.is_empty() {
            return Vec::new();
        }
        // Nothing is open: what waited was for an article that is gone.
        let Some(open) = self.item else {
            self.held.clear();
            return Vec::new();
        };
        if self.spent.is_some_and(|spent| spent.item == open.id) {
            return Vec::new();
        }
        let (_, key) = self.held.remove(0);
        self.start(key)
    }
}

#[cfg(test)]
mod tests {
    use lectern_core::facade::row::TextState;
    use lectern_core::library::types::{FolderId, Item, Origin, Residence, Tag, TagId};

    use super::*;

    const INBOX: View = View::Inbox;

    fn open(id: i64, archived: bool, liked: bool) -> OpenItem {
        OpenItem {
            id: ItemId(id),
            archived,
            liked,
        }
    }

    fn row(id: i64, archived: bool, liked: bool, folder: Option<i64>) -> Row {
        Row {
            item: Item {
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
                folder_id: folder.map(FolderId),
                archived,
                liked,
                progress: None,
                seen: None,
                saved_at: jiff::Timestamp::from_second(1_000).expect("a time"),
                published_at: None,
            },
            tags: vec![Tag {
                id: TagId(5),
                remote_id: None,
                name: "rust".to_owned(),
            }],
            text: TextState::NotDownloaded,
            folder: None,
        }
    }

    /// A flow on `view` with `item` open.
    fn flow(view: View, item: OpenItem) -> Flow {
        let mut flow = Flow::new(view);
        flow.open(Some(item));
        flow
    }

    fn undo(n: usize) -> UndoId {
        // The ids of the core are made by its list; this is the only way out.
        let mut list = lectern_core::facade::undo::UndoList::new();
        let mut id = None;
        for _ in 0..n {
            id = Some(
                list.push(
                    lectern_core::facade::undo::UndoKind::Delete,
                    lectern_core::facade::undo::Step::Disconnect,
                )
                .id,
            );
        }
        id.expect("at least one")
    }

    fn turn_of(steps: &[Step]) -> Turn {
        match steps.first() {
            Some(Step::Do { turn, .. } | Step::Read { turn, .. }) => *turn,
            other => panic!("a question was expected, got {other:?}"),
        }
    }

    // --- What a key means ---------------------------------------------------

    #[test]
    fn archive_moves_an_open_article_to_the_archive_and_an_archived_one_to_inbox() {
        let mut flow = flow(INBOX, open(1, false, false));
        assert_eq!(
            flow.press(Key::Archive),
            [Step::Do {
                turn: Turn(1),
                item: ItemId(1),
                command: Command::Move(Destination::Archive)
            }]
        );

        let mut flow = self::flow(View::Archive, open(2, true, false));
        assert!(matches!(
            flow.press(Key::Archive).as_slice(),
            [Step::Do {
                item: ItemId(2),
                command: Command::Move(Destination::Inbox),
                ..
            }]
        ));
    }

    #[test]
    fn favorite_asks_for_the_opposite_of_what_the_button_shows() {
        let mut flow = flow(INBOX, open(1, false, false));
        assert!(matches!(
            flow.press(Key::Favorite).as_slice(),
            [Step::Do {
                command: Command::Like(true),
                ..
            }]
        ));
        let mut flow = self::flow(INBOX, open(1, false, true));
        assert!(matches!(
            flow.press(Key::Favorite).as_slice(),
            [Step::Do {
                command: Command::Like(false),
                ..
            }]
        ));
    }

    #[test]
    fn a_key_with_nothing_open_does_nothing() {
        let mut flow = Flow::new(INBOX);
        assert_eq!(flow.press(Key::Archive), []);
        assert_eq!(flow.press(Key::Delete), []);
    }

    // --- The words and the list ---------------------------------------------

    #[test]
    fn an_archive_says_so_with_its_undo_reads_the_row_and_tells_the_list_that_it_left() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));

        let steps = flow.answered(turn, Ok(Some(undo(1))));
        assert_eq!(
            steps,
            [
                Step::Say(Said::Archived(undo(1))),
                Step::Read {
                    turn,
                    item: ItemId(1)
                }
            ]
        );

        let steps = flow.read(turn, &Ok(row(1, true, false, None)));
        assert_eq!(steps, [Step::Left(ItemId(1))]);
        assert_eq!(flow.item(), Some(open(1, true, false)), "the core's truth");
    }

    #[test]
    fn a_move_to_inbox_says_its_own_words() {
        let mut flow = flow(View::Archive, open(1, true, false));
        let turn = turn_of(&flow.press(Key::Archive));

        let steps = flow.answered(turn, Ok(Some(undo(1))));

        assert_eq!(steps[0], Step::Say(Said::MovedToInbox(undo(1))));
    }

    #[test]
    fn a_favorite_says_nothing_with_words_but_tells_its_undo_and_stays_in_the_inbox() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Favorite));

        let steps = flow.answered(turn, Ok(Some(undo(1))));
        assert_eq!(
            steps,
            [
                Step::Liked(undo(1)),
                Step::Read {
                    turn,
                    item: ItemId(1)
                }
            ]
        );
        assert_eq!(flow.read(turn, &Ok(row(1, false, true, None))), []);
        assert_eq!(flow.item(), Some(open(1, false, true)));
    }

    #[test]
    fn a_command_that_changed_nothing_says_nothing() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));

        assert_eq!(flow.answered(turn, Ok(None)), []);
        // And the way is clear for the next key.
        assert!(matches!(
            flow.press(Key::Archive).as_slice(),
            [Step::Do { .. }]
        ));
    }

    #[test]
    fn a_refusal_is_told_with_the_sentence_of_the_error_and_nothing_leaves() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));

        let steps = flow.answered(turn, Err(FacadeError::Closed));

        assert_eq!(steps, [Step::Fail(FacadeError::Closed)]);
    }

    #[test]
    fn a_delete_says_so_and_the_article_leaves_everywhere_even_in_a_search() {
        for (view, searching) in [
            (INBOX, false),
            (View::Liked, false),
            (View::Tag(TagId(5)), false),
            (INBOX, true),
        ] {
            let mut flow = flow(view, open(1, false, true));
            flow.showing(view, searching);
            let turn = turn_of(&flow.press(Key::Delete));

            let steps = flow.answered(turn, Ok(Some(undo(1))));

            assert_eq!(
                steps,
                [Step::Say(Said::Deleted(undo(1))), Step::Left(ItemId(1))],
                "{view:?}, search {searching}"
            );
        }
    }

    // --- Where the article stays --------------------------------------------

    #[test]
    fn the_core_decides_whether_the_article_left_the_list_that_is_on_screen() {
        // (the section, the row after the command, whether it left)
        let cases = [
            (INBOX, row(1, true, false, None), true),
            (INBOX, row(1, false, false, Some(3)), true),
            (View::Archive, row(1, false, false, None), true),
            (View::Folder(FolderId(3)), row(1, true, false, None), true),
            (
                View::Folder(FolderId(3)),
                row(1, false, false, Some(4)),
                true,
            ),
            (View::Liked, row(1, true, true, None), false),
            (View::Tag(TagId(5)), row(1, true, false, None), false),
            (View::Liked, row(1, true, false, None), true),
        ];
        for (view, after, left) in cases {
            let mut flow = flow(view, open(1, false, true));
            let turn = turn_of(&flow.press(Key::Archive));
            flow.answered(turn, Ok(Some(undo(1))));

            let steps = flow.read(turn, &Ok(after.clone()));

            assert_eq!(
                steps == [Step::Left(ItemId(1))],
                left,
                "{view:?} after {:?}",
                after.item
            );
        }
    }

    #[test]
    fn in_a_search_the_article_stays_whatever_the_core_says() {
        let mut flow = flow(INBOX, open(1, false, false));
        flow.showing(INBOX, true);
        let turn = turn_of(&flow.press(Key::Archive));
        flow.answered(turn, Ok(Some(undo(1))));

        assert_eq!(flow.read(turn, &Ok(row(1, true, false, None))), []);
        // It is still the open article, and the next A moves it to Inbox.
        assert!(matches!(
            flow.press(Key::Archive).as_slice(),
            [Step::Do {
                item: ItemId(1),
                command: Command::Move(Destination::Inbox),
                ..
            }]
        ));
    }

    #[test]
    fn a_row_that_is_gone_when_it_is_read_has_left() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.answered(turn, Ok(Some(undo(1))));

        let gone = Err(FacadeError::Library(LibraryError::NotFound));
        assert_eq!(flow.read(turn, &gone), [Step::Left(ItemId(1))]);
    }

    #[test]
    fn a_row_that_cannot_be_read_says_nothing_and_does_not_take_the_undo_away() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.answered(turn, Ok(Some(undo(1))));

        assert_eq!(flow.read(turn, &Err(FacadeError::Closed)), []);
    }

    // --- A second key before the first answer -------------------------------

    #[test]
    fn a_second_archive_before_the_answer_waits_and_falls_on_the_next_article() {
        let mut flow = flow(INBOX, open(1, false, false));
        let first = turn_of(&flow.press(Key::Archive));

        // Pressed again, before any answer: held, and nothing is sent.
        assert_eq!(flow.press(Key::Archive), [Step::Hold(1)]);

        // The first answers and the list moves on to the next article.
        flow.answered(first, Ok(Some(undo(1))));
        assert_eq!(
            flow.read(first, &Ok(row(1, true, false, None))),
            [Step::Left(ItemId(1))]
        );
        // The held key waits while the article that left is still the open one.
        assert_eq!(flow.open(Some(open(1, true, false))), []);

        let steps = flow.open(Some(open(2, false, false)));
        assert!(
            matches!(
                steps.as_slice(),
                [Step::Do {
                    item: ItemId(2),
                    command: Command::Move(Destination::Archive),
                    ..
                }]
            ),
            "the second key is for the next article: {steps:?}"
        );
    }

    #[test]
    fn two_archives_never_reach_the_same_article_twice() {
        let mut flow = flow(INBOX, open(1, false, false));
        let first = turn_of(&flow.press(Key::Archive));
        flow.press(Key::Archive);
        flow.answered(first, Ok(Some(undo(1))));
        flow.read(first, &Ok(row(1, true, false, None)));

        // However many times the list says that 1 is open, and however many
        // times the key is pressed, nothing is asked about 1 again.
        for _ in 0..3 {
            assert_eq!(flow.open(Some(open(1, true, false))), []);
            let steps = flow.press(Key::Archive);
            assert!(
                steps.iter().all(|step| matches!(step, Step::Hold(_))),
                "{steps:?}"
            );
        }
    }

    #[test]
    fn the_article_that_stays_is_the_one_a_repeated_key_falls_on_with_the_core_truth() {
        // In Favorites the article stays: the second A is Move to Inbox.
        let mut flow = flow(View::Liked, open(1, false, true));
        let first = turn_of(&flow.press(Key::Archive));
        flow.press(Key::Archive);
        flow.answered(first, Ok(Some(undo(1))));

        let steps = flow.read(first, &Ok(row(1, true, true, None)));

        assert!(
            matches!(
                steps.as_slice(),
                [Step::Do {
                    item: ItemId(1),
                    command: Command::Move(Destination::Inbox),
                    ..
                }]
            ),
            "{steps:?}"
        );
    }

    #[test]
    fn a_key_that_is_not_the_one_in_the_air_is_dropped() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));

        assert_eq!(flow.press(Key::Favorite), []);
        assert_eq!(flow.press(Key::Delete), []);

        flow.answered(turn, Ok(Some(undo(1))));
        assert_eq!(flow.read(turn, &Ok(row(1, true, false, None))).len(), 1);
        assert_eq!(flow.open(Some(open(2, false, false))), [], "nothing waited");
    }

    #[test]
    fn a_second_delete_is_dropped_so_that_no_article_is_deleted_unseen() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Delete));

        assert_eq!(flow.press(Key::Delete), []);

        assert_eq!(
            flow.answered(turn, Ok(Some(undo(1)))),
            [Step::Say(Said::Deleted(undo(1))), Step::Left(ItemId(1))]
        );
        assert_eq!(flow.press(Key::Delete), [], "still the spent article");
        assert_eq!(flow.open(Some(open(2, false, false))), []);
    }

    #[test]
    fn at_most_three_repeats_wait() {
        let mut flow = flow(INBOX, open(1, false, false));
        flow.press(Key::Archive);

        let held: Vec<_> = (0..6).map(|_| flow.press(Key::Archive)).collect();

        assert_eq!(held.iter().filter(|steps| !steps.is_empty()).count(), 3);
    }

    // --- An answer that comes after the article changed ---------------------

    #[test]
    fn an_answer_for_an_article_that_is_no_longer_open_is_said_and_touches_nothing_else() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        // The person chose the article 2 before the answer.
        flow.open(Some(open(2, false, false)));

        let steps = flow.answered(turn, Ok(Some(undo(1))));
        assert_eq!(steps[0], Step::Say(Said::Archived(undo(1))));

        // The row of 1 changes nothing of 2, and tells the list nothing.
        assert_eq!(flow.read(turn, &Ok(row(1, true, false, None))), []);
        assert_eq!(flow.item(), Some(open(2, false, false)));
        // 2 is free: nothing marks it as spent.
        assert!(matches!(
            flow.press(Key::Archive).as_slice(),
            [Step::Do {
                item: ItemId(2),
                ..
            }]
        ));
    }

    #[test]
    fn a_delete_answered_after_the_selection_moved_leaves_the_new_selection_alone() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Delete));
        flow.open(Some(open(2, false, false)));

        let steps = flow.answered(turn, Ok(Some(undo(1))));

        assert_eq!(steps, [Step::Say(Said::Deleted(undo(1)))]);
    }

    #[test]
    fn an_answer_that_is_not_for_the_question_in_the_air_is_ignored() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));

        assert_eq!(flow.answered(Turn(turn.0 + 9), Ok(Some(undo(1)))), []);
        assert_eq!(
            flow.read(turn, &Ok(row(1, true, false, None))),
            [],
            "too soon"
        );
        // The right one still counts.
        assert!(!flow.answered(turn, Ok(Some(undo(1)))).is_empty());
        // And an answer twice is not an answer twice.
        assert_eq!(flow.answered(turn, Ok(Some(undo(1)))), []);
    }

    #[test]
    fn the_list_that_moved_on_by_itself_before_the_answer_leaves_nothing_spent() {
        // The core's event reached the list first: it selected the next one.
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.open(Some(open(2, false, false)));
        flow.answered(turn, Ok(Some(undo(1))));
        flow.read(turn, &Ok(row(1, true, false, None)));

        assert!(matches!(
            flow.press(Key::Archive).as_slice(),
            [Step::Do {
                item: ItemId(2),
                ..
            }]
        ));
    }

    // --- A sync that moves the article in between ---------------------------

    #[test]
    fn a_sync_that_moved_the_article_first_makes_the_command_a_no_op_that_says_nothing() {
        // The buttons still show Inbox; the phone had archived it.
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));

        assert_eq!(flow.answered(turn, Ok(None)), []);
        // The list's update arrives: now it is archived and A is Move to Inbox.
        flow.open(Some(open(1, true, false)));
        assert!(matches!(
            flow.press(Key::Archive).as_slice(),
            [Step::Do {
                command: Command::Move(Destination::Inbox),
                ..
            }]
        ));
    }

    #[test]
    fn a_like_is_an_absolute_value_so_two_devices_cannot_flip_it_back() {
        let mut flow = flow(INBOX, open(1, false, false));
        assert!(matches!(
            flow.press(Key::Favorite).as_slice(),
            [Step::Do {
                command: Command::Like(true),
                ..
            }]
        ));
    }

    #[test]
    fn what_the_list_says_of_the_open_article_while_a_command_is_in_the_air_does_not_start_one() {
        let mut flow = flow(INBOX, open(1, false, false));
        flow.press(Key::Archive);

        // A sync event: the same article, another title.
        assert_eq!(flow.open(Some(open(1, false, false))), []);
    }

    // --- The keys that wait, and when they stop waiting ---------------------

    #[test]
    fn a_held_key_that_nobody_released_is_dropped_and_the_article_is_free_again() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.answered(turn, Ok(Some(undo(1))));
        flow.read(turn, &Ok(row(1, true, false, None)));
        let waiting = flow.press(Key::Archive);
        assert!(matches!(waiting.as_slice(), [Step::Hold(_)]));

        let Step::Hold(number) = waiting[0] else {
            unreachable!()
        };
        flow.stale(number);

        // Choosing another article later does not fire the old key.
        assert_eq!(flow.open(Some(open(2, false, false))), []);
        // And the old one, if it is still open, answers to a new key.
        flow.open(Some(open(1, true, false)));
        assert!(matches!(
            flow.press(Key::Archive).as_slice(),
            [Step::Do {
                item: ItemId(1),
                ..
            }]
        ));
    }

    #[test]
    fn a_row_of_another_turn_is_not_the_one_that_was_asked_for() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.answered(turn, Ok(Some(undo(1))));

        // The question about the row is in the air: another one's answer
        // is not its answer.
        assert_eq!(
            flow.read(Turn(turn.0 + 9), &Ok(row(1, true, false, None))),
            []
        );
        assert_eq!(
            flow.item(),
            Some(open(1, false, false)),
            "nothing was learned"
        );

        assert_eq!(
            flow.read(turn, &Ok(row(1, true, false, None))),
            [Step::Left(ItemId(1))]
        );
    }

    #[test]
    fn a_key_that_went_stale_frees_the_article_that_nobody_moved_off() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.answered(turn, Ok(Some(undo(1))));
        flow.read(turn, &Ok(row(1, true, false, None)));
        let Step::Hold(number) = flow.press(Key::Archive)[0] else {
            unreachable!()
        };

        flow.stale(number);

        // The list never moved on: 1 answers to a key again.
        assert!(matches!(
            flow.press(Key::Archive).as_slice(),
            [Step::Do {
                item: ItemId(1),
                ..
            }]
        ));
    }

    #[test]
    fn an_article_that_left_answers_to_a_key_again_when_it_is_opened_again() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.answered(turn, Ok(Some(undo(1))));
        flow.read(turn, &Ok(row(1, true, false, None)));

        // Another article is opened, then the person goes back to the first
        // (an Undo brought it back to the list).
        flow.open(Some(open(2, false, false)));
        flow.open(Some(open(1, false, false)));

        assert!(matches!(
            flow.press(Key::Archive).as_slice(),
            [Step::Do {
                item: ItemId(1),
                ..
            }]
        ));
    }

    #[test]
    fn a_stale_number_that_is_not_held_any_more_changes_nothing() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        let Step::Hold(number) = flow.press(Key::Archive)[0] else {
            unreachable!()
        };
        flow.answered(turn, Ok(Some(undo(1))));
        flow.read(turn, &Ok(row(1, true, false, None)));
        // The held key started on the next article, which is under way.
        let started = flow.open(Some(open(2, false, false)));
        assert!(matches!(started.as_slice(), [Step::Do { .. }]));

        flow.stale(number);
        assert_eq!(flow.press(Key::Archive), [Step::Hold(2)], "2 is still busy");
    }

    #[test]
    fn nothing_open_drops_what_waited() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.press(Key::Archive);
        flow.answered(turn, Ok(Some(undo(1))));
        flow.read(turn, &Ok(row(1, true, false, None)));

        assert_eq!(flow.open(None), []);
        assert_eq!(flow.open(Some(open(2, false, false))), []);
    }

    #[test]
    fn another_section_forgets_what_waited_and_what_left() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.press(Key::Archive);
        flow.answered(turn, Ok(Some(undo(1))));
        flow.read(turn, &Ok(row(1, true, false, None)));

        flow.showing(View::Archive, false);

        // The article 1 is in the Archive now, and the person is there.
        let steps = flow.open(Some(open(1, true, false)));
        assert_eq!(steps, [], "the key that waited is not for this list");
        assert!(matches!(
            flow.press(Key::Archive).as_slice(),
            [Step::Do {
                item: ItemId(1),
                command: Command::Move(Destination::Inbox),
                ..
            }]
        ));
    }

    #[test]
    fn a_key_pressed_on_the_article_chosen_meanwhile_is_for_it() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.open(Some(open(7, false, false)));
        flow.press(Key::Archive);
        // The list says the same article again: another title.
        flow.open(Some(open(7, false, false)));

        flow.answered(turn, Ok(Some(undo(1))));
        let steps = flow.read(turn, &Ok(row(1, true, false, None)));
        assert!(
            matches!(
                steps.as_slice(),
                [Step::Do {
                    item: ItemId(7),
                    ..
                }]
            ),
            "{steps:?}"
        );
    }

    #[test]
    fn a_stale_key_takes_the_ones_after_it_and_none_falls_on_the_article_that_left() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.press(Key::Archive);
        flow.press(Key::Archive);
        flow.answered(turn, Ok(Some(undo(1))));
        flow.read(turn, &Ok(row(1, true, false, None)));

        flow.stale(1);

        assert_eq!(flow.waiting(), 0);
        assert_eq!(flow.open(Some(open(1, true, false))), []);
    }

    #[test]
    fn an_article_that_was_not_of_the_section_goes_on_hearing_the_keys_unless_it_was_deleted() {
        for (key, steps) in [(Key::Archive, 1), (Key::Favorite, 1), (Key::Delete, 0)] {
            let mut flow = Flow::new(INBOX);
            flow.open(Some(open(1, false, false)));
            flow.spent = Some(Spent {
                item: ItemId(1),
                key,
            });

            flow.stayed(ItemId(2));
            assert_eq!(
                flow.press(Key::Favorite).len(),
                usize::from(key == Key::Favorite)
            );
            flow.held.clear();
            flow.stayed(ItemId(1));

            assert_eq!(flow.press(Key::Archive).len(), steps, "{key:?}");
        }
    }

    #[test]
    fn a_choice_by_hand_forgets_the_keys_that_waited_for_the_article_that_left() {
        let mut flow = flow(INBOX, open(1, false, false));
        let turn = turn_of(&flow.press(Key::Archive));
        flow.press(Key::Archive);
        assert_eq!(flow.waiting(), 1);

        flow.picked();
        assert_eq!(flow.waiting(), 0);

        // The answer comes, and the article that was chosen is left alone.
        flow.open(Some(open(5, false, false)));
        flow.answered(turn, Ok(Some(undo(1))));
        let steps = flow.read(turn, &Ok(row(1, true, false, None)));
        assert!(
            steps.iter().all(|step| !matches!(step, Step::Do { .. })),
            "{steps:?}"
        );
    }
}
