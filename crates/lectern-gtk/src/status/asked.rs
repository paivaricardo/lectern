// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which cycle of the sync the person asked for.
//!
//! `Core::sync_now` answers that a cycle was asked for, and its course and
//! end are events. A cycle that nobody asked for (the periodic one) that ends
//! with a problem stays silent: the account is connected and shows no error
//! (`preferences.md`). A cycle that the person asked for, by Sync Now, and that
//! ends with a problem says why, once. This is the memory of that difference,
//! with no widget in it and the time as an argument.
//!
//! The cycle that follows a click is the next one to start, if it starts soon
//! after the core took the click, which may wait for a password. When one was
//! running already it depends on how far it was: one that only sends still has
//! its pull before it, and the core lets it be the answer or runs another after
//! it, so it is the first of the two that fails; one that has pulled is never
//! the answer, and the core always runs another.

use std::time::Duration;

use lectern_core::facade::state::{Activity, Problem};

/// How long after the core took a click a cycle that begins is still its answer.
pub const STARTS_WITHIN: Duration = Duration::from_secs(5);

#[derive(Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Nothing,
    /// A click that the core has not answered: it may be waiting for the
    /// password of the keyring, for as long as the person takes.
    Asking,
    /// The core took the click, and the cycle that it asked for is not running
    /// yet.
    Waiting { since: Duration },
    /// A click while a cycle ran: the core lets that one be the answer, or runs
    /// another after it.
    Joined,
    /// A click while a cycle that has pulled already ran: the core always runs
    /// another after it, and what this one found is not the answer.
    Behind,
    /// The cycle that the person asked for runs.
    Following,
}

/// The memory of the click.
#[derive(Debug, Default)]
pub struct Asked {
    state: State,
    /// Whether the core took the click. Until then a cycle that ends well may
    /// be another, which ran while the password was asked for.
    taken: bool,
}

impl Asked {
    /// The person pressed Sync Now while the core did `activity`.
    pub fn click(&mut self, activity: Activity) {
        self.taken = false;
        self.state = match activity {
            Activity::Idle => State::Asking,
            Activity::Sending => State::Joined,
            Activity::Receiving { .. } | Activity::Downloading => State::Behind,
        };
    }

    /// The core refused the click: no cycle comes of it.
    pub fn refused(&mut self) {
        self.state = State::Nothing;
    }

    /// The core took the click: its cycle begins soon, or did already.
    pub fn accepted(&mut self, now: Duration) {
        self.taken = true;
        if self.state == State::Asking {
            self.state = State::Waiting { since: now };
        }
    }

    /// Events were missed. When no cycle runs, the end of the one that was
    /// followed is among them, and the next one to fail is not its answer.
    pub fn missed(&mut self, running: bool) {
        if !running && matches!(self.state, State::Joined | State::Behind | State::Following) {
            self.state = State::Nothing;
        }
    }

    /// A cycle began.
    pub fn started(&mut self, now: Duration) {
        match self.state {
            State::Asking => self.state = State::Following,
            State::Waiting { since } => {
                self.state = if now.saturating_sub(since) <= STARTS_WITHIN {
                    State::Following
                } else {
                    State::Nothing
                };
            }
            State::Nothing | State::Joined | State::Behind | State::Following => {}
        }
    }

    /// A cycle ended at `now`, with `problem` if something spoiled it. Returns the
    /// problem to tell the person: the one of the cycle that they asked for,
    /// said once.
    pub fn ended(&mut self, now: Duration, problem: Option<Problem>) -> Option<Problem> {
        match self.state {
            State::Behind => {
                self.wait(now);
                None
            }
            State::Joined if problem.is_none() => {
                self.wait(now);
                None
            }
            State::Following if problem.is_none() && !self.taken => {
                self.state = State::Asking;
                None
            }
            State::Joined | State::Following => {
                self.state = State::Nothing;
                problem
            }
            State::Nothing | State::Asking | State::Waiting { .. } => None,
        }
    }

    /// The cycle that was asked for is the next one.
    fn wait(&mut self, now: Duration) {
        self.state = if self.taken {
            State::Waiting { since: now }
        } else {
            State::Asking
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: Duration = Duration::from_secs(100);
    const FAILING: Option<Problem> = Some(Problem::ServerFailing);

    fn after(seconds: u64) -> Duration {
        AT + Duration::from_secs(seconds)
    }

    #[test]
    fn a_cycle_that_nobody_asked_for_tells_nothing() {
        let mut asked = Asked::default();
        asked.started(AT);
        assert_eq!(asked.ended(AT, FAILING), None);
    }

    #[test]
    fn the_cycle_that_follows_a_click_tells_its_problem_once() {
        let mut asked = Asked::default();
        asked.click(Activity::Idle);
        asked.started(after(1));
        assert_eq!(asked.ended(AT, FAILING), FAILING);
        // The next one, periodic, is silent again.
        asked.started(after(900));
        assert_eq!(asked.ended(AT, FAILING), None);
    }

    #[test]
    fn a_click_while_a_cycle_runs_is_about_that_cycle_or_the_one_after_it() {
        let mut asked = Asked::default();
        asked.click(Activity::Sending);
        assert_eq!(asked.ended(AT, FAILING), FAILING);
        asked.started(after(1));
        assert_eq!(asked.ended(AT, FAILING), None, "said once, for the two");

        // The one that ran ends clean, and the core runs the one it was asked.
        asked.click(Activity::Sending);
        asked.accepted(AT);
        assert_eq!(asked.ended(after(60), None), None);
        asked.started(after(61));
        assert_eq!(asked.ended(after(62), FAILING), FAILING);

        // It ends clean, and the core let it be the answer.
        asked.click(Activity::Sending);
        asked.accepted(AT);
        assert_eq!(asked.ended(after(60), None), None);
        asked.started(after(900));
        assert_eq!(asked.ended(after(901), FAILING), None);
    }

    #[test]
    fn the_time_that_a_password_takes_is_not_counted() {
        let mut asked = Asked::default();
        asked.click(Activity::Idle);
        asked.accepted(after(90));
        asked.started(after(91));
        assert_eq!(asked.ended(after(92), FAILING), FAILING);

        // The cycle may begin before the answer of the core is read.
        asked.click(Activity::Idle);
        asked.started(after(90));
        asked.accepted(after(90));
        assert_eq!(asked.ended(after(92), FAILING), FAILING);
    }

    #[test]
    fn an_end_that_was_missed_is_not_waited_for() {
        let mut asked = Asked::default();
        for running in [Activity::Idle, Activity::Sending, Activity::Downloading] {
            asked.click(running);
            asked.started(after(1));
            asked.missed(false);
            asked.started(after(900));
            assert_eq!(asked.ended(after(901), FAILING), None, "{running:?}");
        }

        // It runs still, or has not begun: nothing was missed of it.
        asked.click(Activity::Idle);
        asked.missed(false);
        asked.accepted(AT);
        asked.missed(false);
        asked.started(after(1));
        asked.missed(true);
        assert_eq!(asked.ended(after(2), FAILING), FAILING);
    }

    #[test]
    fn a_click_that_comes_to_nothing_does_not_claim_a_later_cycle() {
        let mut asked = Asked::default();
        asked.click(Activity::Idle);
        asked.accepted(after(1));
        // Nothing started in a few seconds (no cycle runs while a disconnect
        // can be undone): the periodic one an hour later is not its answer.
        asked.started(after(3_600));
        assert_eq!(asked.ended(AT, FAILING), None);

        // And one that the core refused.
        asked.click(Activity::Idle);
        asked.refused();
        asked.started(after(1));
        assert_eq!(asked.ended(AT, FAILING), None);
    }

    #[test]
    fn the_cycle_of_a_click_that_ends_clean_tells_nothing_and_is_forgotten() {
        let mut asked = Asked::default();
        asked.click(Activity::Idle);
        asked.accepted(AT);
        asked.started(after(1));
        assert_eq!(asked.ended(AT, None), None);
        asked.started(after(2));
        assert_eq!(asked.ended(AT, FAILING), None);
    }

    #[test]
    fn events_in_odd_orders_never_tell_what_was_not_asked() {
        let mut asked = Asked::default();
        // An end with no start, two starts, a click between them, an end twice.
        assert_eq!(asked.ended(AT, FAILING), None);
        asked.started(AT);
        asked.started(AT);
        asked.click(Activity::Idle);
        assert_eq!(
            asked.ended(AT, FAILING),
            None,
            "an end before the start of it"
        );
        asked.started(after(2));
        assert_eq!(asked.ended(AT, FAILING), FAILING);
        assert_eq!(asked.ended(AT, FAILING), None, "said once");
    }

    #[test]
    fn what_a_cycle_that_pulled_already_found_is_not_the_answer() {
        // A periodic pull failed and its downloads went on; Sync Now cuts them,
        // and the cycle that it asked for goes well.
        let mut asked = Asked::default();
        asked.started(AT);
        asked.click(Activity::Downloading);
        asked.accepted(after(60));
        assert_eq!(asked.ended(after(60), FAILING), None);
        asked.started(after(60));
        assert_eq!(asked.ended(after(62), None), None);

        // Or fails, and is told.
        asked.click(Activity::Downloading);
        asked.accepted(after(90));
        assert_eq!(asked.ended(after(90), FAILING), None);
        asked.started(after(90));
        assert_eq!(asked.ended(after(92), FAILING), FAILING);
    }

    #[test]
    fn a_cycle_that_ends_while_the_password_is_typed_is_not_the_answer() {
        for activity in [Activity::Idle, Activity::Sending, Activity::Downloading] {
            let mut asked = Asked::default();
            asked.click(activity);
            asked.started(after(1));
            assert_eq!(asked.ended(after(2), None), None);
            asked.accepted(after(20));
            asked.started(after(20));
            assert_eq!(asked.ended(after(22), FAILING), FAILING, "{activity:?}");
        }
    }
}
