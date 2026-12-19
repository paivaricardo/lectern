// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the commands about the Instapaper account answer.
//!
//! The commands themselves are `connect`, `replace_account`, `disconnect`,
//! `finish_disconnect`, `set_sync` and `answer_unsynced` of
//! [`Door`](super::door::Door); the
//! state of the account is [`Account`](super::state::Account), in
//! [`Status`](super::state::Status).

use super::undo::UndoId;
use crate::library::types::ItemId;
use crate::sync::account::OtherAccount;

/// A question that the user must answer before the account changes: the token
/// they gave is of another account than the one whose articles are in the
/// library, and replacing it would take those articles, and the changes not
/// sent yet, out of the library (DEC-053).
///
/// It is the only confirmation of the whole core, and the type makes it hard
/// to skip: `connect` does not replace anything and answers with a
/// `Question`; only `replace_account(question)` does, and it consumes it.
/// Dropping the question is Cancel: nothing was changed, and the token the
/// user gave is forgotten.
#[must_use = "a Question is Cancel unless it is answered with `replace_account`"]
pub struct Question {
    other: OtherAccount,
}

impl Question {
    /// The name of the account whose articles would leave, when it is known.
    pub fn username(&self) -> Option<&str> {
        self.other.username()
    }

    /// How many articles would leave the library.
    pub fn articles(&self) -> u64 {
        self.other.articles()
    }

    /// How many changes, not sent yet, would be lost.
    pub fn changes(&self) -> u64 {
        self.other.changes()
    }

    /// What the sync engine keeps for the answer.
    pub fn into_account(self) -> OtherAccount {
        self.other
    }
}

impl From<OtherAccount> for Question {
    fn from(other: OtherAccount) -> Self {
        Self { other }
    }
}

/// Without the token and the name: the two numbers.
impl std::fmt::Debug for Question {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Question")
            .field("articles", &self.articles())
            .field("changes", &self.changes())
            .finish_non_exhaustive()
    }
}

/// What `connect` and `replace_account` came to, when nothing failed.
#[derive(Debug)]
pub enum Connection {
    /// The account is connected, the switch is on, and a cycle is on its way.
    /// `unsynced` is the question of what to do with the articles that live
    /// only in Lectern: `None` when there is none to ask about.
    Connected { unsynced: Option<Unsynced> },
    /// The token is of another account than the one whose articles are in the
    /// library: see [`Question`]. After `replace_account(question)` the answer
    /// may be this again, if the library changed since the question was asked:
    /// the new [`Question`] says how it stands now, and the old one is gone.
    OtherAccount(Question),
}

/// The articles that turning the sync on could send to Instapaper, which the
/// user decides about once: "Send them, or keep them in Lectern?"
/// (`preferences.md`, "Decided with the owner", 1).
///
/// It comes with `Connection::Connected` and as the answer of `set_sync(true)`,
/// and is answered with `answer_unsynced`. The cycle does not wait for the
/// answer: it sends what the user already chose to send. Dropping it marks
/// nothing: the question comes again the next time the switch is turned on.
///
/// What it counts is only what can be sent: an article that lives only in
/// Lectern, from a URL or a file, that the user did not choose to keep there
/// (not saved with "Save Only in Lectern", not answered "Keep in Lectern"
/// before), that is in no folder, or in a folder that lives on Instapaper, and
/// that has a URL or a text to upload. An article in a folder only in Lectern
/// stays, since the folder is a choice too, and so does one that has nothing
/// to send. Its fields are private: only the core makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsynced {
    items: Vec<ItemId>,
}

impl Unsynced {
    /// The question for these articles, newest first. `None` for none.
    #[cfg_attr(
        not(any(test, feature = "testing")),
        expect(dead_code, reason = "`set_sync` and `connect` of part B make it")
    )]
    pub(super) fn of(items: Vec<ItemId>) -> Option<Self> {
        (!items.is_empty()).then_some(Self { items })
    }

    /// How many articles the question is about.
    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// The articles the question is about, newest first.
    pub fn items(&self) -> &[ItemId] {
        &self.items
    }
}

/// What `disconnect` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disconnected {
    /// Brings the account back, while the token is in the keyring: until
    /// `finish_disconnect` (the toast closed), the app closes, or another
    /// connection begins.
    pub undo: UndoId,
    /// How many changes did not go up before the account left: they wait in
    /// the queue for the same account, and a screen may say so.
    pub waiting: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_article_to_ask_about_is_no_question() {
        assert_eq!(Unsynced::of(Vec::new()), None);
        let question = Unsynced::of(vec![ItemId(3), ItemId(1)]).expect("a question");
        assert_eq!(question.count(), 2);
        assert_eq!(question.items(), [ItemId(3), ItemId(1)]);
    }

    #[test]
    fn the_debug_of_a_question_has_the_two_numbers_and_neither_the_name_nor_the_token() {
        let question = Question::from(OtherAccount::made_for_a_test(
            "a-secret-token",
            "ana.souza",
            12,
            3,
        ));
        // What the screen asks is there for it to word...
        assert_eq!(question.username(), Some("ana.souza"));
        assert_eq!((question.articles(), question.changes()), (12, 3));
        // ...and what a log or a test failure prints is not.
        let printed = format!("{question:?}");
        assert!(printed.contains("12") && printed.contains('3'), "{printed}");
        for private in ["ana", "souza", "secret"] {
            assert!(!printed.contains(private), "{printed}");
        }
        let connection = Connection::OtherAccount(question);
        let printed = format!("{connection:?}");
        assert!(printed.contains("OtherAccount") && printed.contains("12"));
        for private in ["ana", "souza", "secret"] {
            assert!(!printed.contains(private), "{printed}");
        }
    }

    #[test]
    fn the_debug_of_a_connection_says_which_it_is() {
        let connected = Connection::Connected {
            unsynced: Unsynced::of(vec![ItemId(1)]),
        };
        assert!(format!("{connected:?}").contains("Connected"));
    }
}
