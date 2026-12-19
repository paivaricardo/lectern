// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! "Only the last answer counts": for a search, which the person changes as
//! they type, and for anything that is asked again before the answer comes.
//!
//! The core's `search` has the same rule on its side: a search that was
//! replaced answers `Ok(None)` **without having searched**. That is not "no
//! results", and it must never be shown as such: the screen asks `is_current`
//! before it uses any answer, and the answer of a replaced question is dropped
//! whatever it says.

use std::cell::Cell;

use lectern_core::facade::FacadeError;

/// Which question an answer belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket(u64);

/// The last question asked. Lives on the GTK thread, with the screen.
#[derive(Debug, Default)]
pub struct Latest {
    last: Cell<u64>,
}

impl Latest {
    /// A new question: every ticket given before is old from now on.
    pub fn ask(&self) -> Ticket {
        self.last.set(self.last.get() + 1);
        Ticket(self.last.get())
    }

    /// Whether `ticket` is the last question asked, and nothing was asked or
    /// cancelled since.
    pub fn is_current(&self, ticket: Ticket) -> bool {
        self.last.get() == ticket.0
    }

    /// What to do with the answer of a search: `None` to drop it, `Some` to
    /// use it. Dropped are the answer of a question that was replaced since
    /// (its ticket is old) and `Ok(None)`, which is how the core says that
    /// this search was replaced by a newer one and **did not run**: it is not
    /// "no results", and showing it so would blank a list that has results.
    pub fn accept<T>(
        &self,
        ticket: Ticket,
        answer: Result<Option<T>, FacadeError>,
    ) -> Option<Result<T, FacadeError>> {
        if !self.is_current(ticket) {
            return None;
        }
        match answer {
            Ok(Some(found)) => Some(Ok(found)),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        }
    }

    /// Makes every question asked so far old, without asking a new one: the
    /// search was closed, the section changed.
    pub fn cancel(&self) {
        self.last.set(self.last.get() + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_question_is_current() {
        let latest = Latest::default();
        let first = latest.ask();
        assert!(latest.is_current(first));

        let second = latest.ask();
        assert!(!latest.is_current(first), "the first was replaced");
        assert!(latest.is_current(second));
    }

    #[test]
    fn a_search_that_was_replaced_is_dropped_and_is_not_no_results() {
        let latest = Latest::default();
        let first = latest.ask();
        let second = latest.ask();

        // The answer of the first, which came late.
        assert_eq!(latest.accept(first, Ok(Some("old results"))), None);
        // The core's way to say "replaced, did not run": for the current
        // ticket too, since another screen may have asked the core meanwhile.
        assert_eq!(latest.accept::<&str>(second, Ok(None)), None);
        // The one that counts.
        assert_eq!(
            latest.accept(second, Ok(Some("results"))),
            Some(Ok("results"))
        );
        // An error of the current question is shown, an old one is not.
        assert_eq!(
            latest.accept::<&str>(second, Err(FacadeError::Offline)),
            Some(Err(FacadeError::Offline))
        );
        assert_eq!(
            latest.accept::<&str>(first, Err(FacadeError::Offline)),
            None
        );
    }

    #[test]
    fn a_cancelled_question_is_old_and_so_is_everything_before_it() {
        let latest = Latest::default();
        let asked = latest.ask();
        latest.cancel();
        assert!(!latest.is_current(asked));

        let again = latest.ask();
        assert!(latest.is_current(again));
        assert!(!latest.is_current(asked), "a ticket never comes back");
    }
}
