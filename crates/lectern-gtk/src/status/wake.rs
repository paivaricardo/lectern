// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The one timer of a screen of this folder: armed for the next moment that
//! something on screen must change, and for no other.
//!
//! The screen works out, after each message, when it next needs to be woken
//! (the damper's change that is pending, the minute that turns), and tells
//! [`Wake::arm`]. A timer that is armed already for about that moment stays;
//! one armed for another moment is replaced; `None` cancels it, so a screen
//! that has nothing to wait for has no timer at all.

use std::time::Duration;

use jiff::Timestamp;
use relm4::gtk::glib;

/// How far from the wanted moment an armed timer may be and stay.
const SLACK: Duration = Duration::from_millis(50);
/// A timer that is early by more than this is replaced, so that a long wait
/// that was cut short is not left to wake the machine for nothing.
const TOO_EARLY: Duration = Duration::from_secs(1);

/// The timer that is armed, if one is.
#[derive(Default)]
pub struct Wake {
    armed: Option<Armed>,
    /// The number of the next timer: a message that says "it fired" carries
    /// the number of the timer that did, so that a late one cannot be taken
    /// for the timer that is armed now.
    next: u64,
}

struct Armed {
    token: u64,
    exact: bool,
    source: glib::SourceId,
    /// On the monotonic clock of GLib.
    due: Duration,
}

/// The monotonic clock of GLib, as a length of time.
pub fn clock() -> Duration {
    Duration::from_micros(u64::try_from(glib::monotonic_time()).unwrap_or(0))
}

/// The time of day. A test moves it ([`sleep`]), as a machine that slept does,
/// while the monotonic clock stays.
pub fn wall() -> Timestamp {
    #[cfg(test)]
    return HELD.get().unwrap_or_else(Timestamp::now) + SLEPT.get();
    #[cfg(not(test))]
    Timestamp::now()
}

#[cfg(test)]
thread_local! {
    static SLEPT: std::cell::Cell<jiff::SignedDuration> = const {
        std::cell::Cell::new(jiff::SignedDuration::ZERO)
    };
    static HELD: std::cell::Cell<Option<Timestamp>> = const { std::cell::Cell::new(None) };
}

/// The time of day stops, for a test, at the moment of the call: it moves only
/// when the test says so ([`sleep`]). A test that counts the seconds that an
/// age has left would otherwise lose them to a machine that is slow to open
/// its window.
#[cfg(test)]
pub fn hold_the_clock() {
    HELD.set(Some(Timestamp::now()));
}

/// The machine slept for `time`, for a test.
#[cfg(test)]
pub fn sleep(time: jiff::SignedDuration) {
    SLEPT.set(SLEPT.get() + time);
}

impl Wake {
    /// The timer `token` fired: its source is gone already, so there is none
    /// to remove. A message of a timer that was replaced since, which comes
    /// late, finds another one armed and leaves it be.
    pub fn fired(&mut self, token: u64) {
        if self
            .armed
            .as_ref()
            .is_some_and(|armed| armed.token == token)
        {
            self.armed = None;
        }
    }

    /// Arms a timer to call `wake` with its token in `next`, or cancels it for
    /// `None`.
    /// `exact` is for a change that the person sees as it comes; a timer that
    /// only keeps a time true is a seconds timer, which the system gathers
    /// with the others.
    pub fn arm(&mut self, next: Option<Duration>, exact: bool, wake: impl FnOnce(u64) + 'static) {
        let Some(next) = next else {
            self.disarm();
            return;
        };
        let due = clock() + next;
        if let Some(armed) = &self.armed {
            // A seconds timer may be a second late: it does not stand in for an
            // exact one.
            let keeps_time = armed.exact || !exact;
            if keeps_time && armed.due <= due + SLACK && due.saturating_sub(armed.due) < TOO_EARLY {
                return;
            }
        }
        self.disarm();
        self.next += 1;
        let token = self.next;
        let wake = move || wake(token);
        let source = if exact {
            glib::timeout_add_local_once(next, wake)
        } else {
            let seconds = u32::try_from(next.as_secs().max(1)).unwrap_or(u32::MAX);
            glib::timeout_add_seconds_local_once(seconds, wake)
        };
        self.armed = Some(Armed {
            token,
            exact,
            source,
            due,
        });
    }

    /// Cancels the timer.
    pub fn disarm(&mut self) {
        if let Some(armed) = self.armed.take() {
            // It may have fired and be waiting in the queue of the loop.
            if let Some(source) = glib::MainContext::default().find_source_by_id(&armed.source) {
                source.destroy();
            }
        }
    }

    /// Whether the timer that is armed is an exact one.
    #[cfg(test)]
    pub fn is_exact(&self) -> bool {
        self.armed.as_ref().is_some_and(|armed| armed.exact)
    }

    /// In how long it fires, when one is armed.
    pub fn due_in(&self) -> Option<Duration> {
        self.armed
            .as_ref()
            .map(|armed| armed.due.saturating_sub(clock()))
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        self.disarm();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use relm4::gtk;

    use super::*;
    use crate::testing::display::{run_for, start_application};

    fn counting(count: &Rc<Cell<u32>>) -> impl FnOnce(u64) + 'static {
        let count = Rc::clone(count);
        move |_| count.set(count.get() + 1)
    }

    #[gtk::test]
    fn a_timer_that_is_taken_away_never_fires() {
        start_application();
        let count = Rc::new(Cell::new(0));
        let mut wake = Wake::default();
        wake.arm(Some(Duration::from_millis(30)), true, counting(&count));
        wake.disarm();
        run_for(Duration::from_millis(120));
        assert_eq!(count.get(), 0);
        assert_eq!(wake.due_in(), None);
    }

    #[gtk::test]
    fn a_late_message_of_a_replaced_timer_does_not_forget_the_new_one() {
        start_application();
        let count = Rc::new(Cell::new(0));
        let tokens = Rc::new(Cell::new(Vec::<u64>::new()));
        let mut wake = Wake::default();
        let first = Rc::clone(&tokens);
        wake.arm(Some(Duration::from_millis(10)), true, move |token| {
            let mut seen = first.take();
            seen.push(token);
            first.set(seen);
        });
        run_for(Duration::from_millis(60));
        // The first fired, and its message waits. Another message arms again.
        wake.arm(Some(Duration::from_secs(60)), true, counting(&count));
        let late = tokens.take()[0];
        wake.fired(late);
        assert!(wake.due_in().is_some(), "the new timer is still known");
        // And the one that ended is forgotten when its own message comes.
        wake.disarm();
        assert_eq!(wake.due_in(), None);
    }

    #[gtk::test]
    fn the_one_that_ended_is_forgotten() {
        start_application();
        let tokens = Rc::new(Cell::new(Vec::<u64>::new()));
        let mut wake = Wake::default();
        let seen = Rc::clone(&tokens);
        wake.arm(Some(Duration::from_millis(10)), true, move |token| {
            seen.set(vec![token]);
        });
        run_for(Duration::from_millis(60));
        wake.fired(tokens.take()[0]);
        assert_eq!(wake.due_in(), None);
    }

    #[gtk::test]
    fn an_exact_timer_takes_the_place_of_a_seconds_timer_for_the_same_moment() {
        start_application();
        let count = Rc::new(Cell::new(0));
        let mut wake = Wake::default();
        let moment = Some(Duration::from_secs(30));
        wake.arm(moment, false, counting(&count));
        assert!(!wake.is_exact());
        wake.arm(moment, true, counting(&count));
        assert!(wake.is_exact());
        // And an exact one is good for both.
        wake.arm(moment, false, counting(&count));
        assert!(wake.is_exact());
        wake.disarm();
    }

    #[gtk::test]
    fn a_timer_for_the_clock_alone_is_not_exact_and_one_for_a_change_is() {
        start_application();
        let count = Rc::new(Cell::new(0));
        let mut wake = Wake::default();
        wake.arm(Some(Duration::from_millis(300)), true, counting(&count));
        run_for(Duration::from_millis(450));
        assert_eq!(count.get(), 1, "a change of the screen is on time");

        // Under a second, a seconds timer would be a second late.
        wake.disarm();
        wake.arm(Some(Duration::from_millis(300)), false, counting(&count));
        run_for(Duration::from_millis(450));
        assert_eq!(count.get(), 1, "the clock's timer waits for its second");
        wake.disarm();
    }
}
