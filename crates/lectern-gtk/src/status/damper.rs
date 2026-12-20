// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the screen shows, kept calm: a state that comes and goes in an instant
//! is not drawn, and one that was drawn stays long enough to be read.
//!
//! The core says the truth as it changes, many times a second while a cycle
//! runs. A [`Damper`] sits between that and the widgets. It holds two values:
//! `wanted`, the last thing the core said, and `shown`, what the widgets draw.
//! `shown` follows `wanted` after the time that the pair asks for
//! ([`Smooth::wait`]):
//!
//! - a **delay**: the new state must have been wanted for this long before it
//!   shows (a sync that ends in 100 ms never draws its spinner);
//! - a **hold**: the state that is shown must have been shown for this long
//!   before another takes its place (a spinner that came up stays long enough
//!   to be seen).
//!
//! The time is an argument, never read here: the tests run a whole afternoon
//! of events in a blink and in any order. The caller asks [`Damper::settle`]
//! when something changes and when the timer it armed fires; `settle` answers
//! how long until the next change, if one is pending, so that nothing wakes
//! the machine for a state that is not coming.

use std::time::Duration;

/// How long a change waits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wait {
    /// The new state must have been wanted this long, without a change of
    /// kind, before it shows.
    pub delay: Duration,
    /// The state on screen must have been there this long before it leaves.
    pub hold: Duration,
}

/// A value that the screen shows and that knows how to be shown calmly.
pub trait Smooth: Clone + PartialEq {
    /// What matters to the timing: two values of one kind (a spinner and the
    /// same spinner with another time under it) follow each other at once and
    /// do not start the delay again.
    type Kind: Copy + PartialEq;

    fn kind(&self) -> Self::Kind;

    /// How long the screen waits to go from one kind to another.
    fn wait(from: Self::Kind, to: Self::Kind) -> Wait;
}

/// `wanted` and `shown`, and the rules between them. See the [module](self).
#[derive(Debug)]
pub struct Damper<T: Smooth> {
    shown: T,
    shown_at: Duration,
    wanted: T,
    /// When `wanted` took its present kind.
    wanted_since: Duration,
    /// A change that the person asked for shows at once, until this time.
    rushed_until: Duration,
}

impl<T: Smooth> Damper<T> {
    /// A screen that opens shows what is true at once: there is nothing to
    /// calm yet.
    pub fn new(first: T, now: Duration) -> Self {
        Self {
            shown: first.clone(),
            shown_at: now,
            wanted: first,
            wanted_since: now,
            rushed_until: Duration::ZERO,
        }
    }

    /// What the widgets draw.
    pub fn shown(&self) -> &T {
        &self.shown
    }

    /// The last thing the core said.
    pub fn wanted(&self) -> &T {
        &self.wanted
    }

    /// The core says what is true now. Says the same twice, nothing happens.
    pub fn want(&mut self, now: Duration, value: T) {
        if value == self.wanted {
            return;
        }
        if value.kind() != self.wanted.kind() {
            self.wanted_since = now;
        }
        self.wanted = value;
    }

    /// The person asked for this change (a click on Sync Now): what comes in
    /// the next `window` shows with no delay, because the answer to a click
    /// that takes a third of a second to appear feels like a click that did
    /// nothing. The hold still applies, so a short cycle is seen to end.
    pub fn rush(&mut self, now: Duration, window: Duration) {
        self.rushed_until = now + window;
    }

    /// Shows what is due. Returns how long until the next change, when one is
    /// pending, and `None` when the screen is as the core says: then nothing
    /// needs to be woken for.
    pub fn settle(&mut self, now: Duration) -> Option<Duration> {
        if self.shown == self.wanted {
            return None;
        }
        let wait = T::wait(self.shown.kind(), self.wanted.kind());
        let delay = if now <= self.rushed_until {
            Duration::ZERO
        } else {
            wait.delay
        };
        let due = (self.wanted_since + delay).max(self.shown_at + wait.hold);
        if now >= due {
            self.shown = self.wanted.clone();
            self.shown_at = now;
            None
        } else {
            Some(due.saturating_sub(now))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A spinner that waits 300 ms to come and stays 600 ms; a banner that
    /// waits a second either way.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Light {
        Off,
        Busy(u8),
        Warn,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Off,
        Busy,
        Warn,
    }

    const COME: Duration = Duration::from_millis(300);
    const STAY: Duration = Duration::from_millis(600);

    impl Smooth for Light {
        type Kind = Kind;

        fn kind(&self) -> Kind {
            match self {
                Self::Off => Kind::Off,
                Self::Busy(_) => Kind::Busy,
                Self::Warn => Kind::Warn,
            }
        }

        fn wait(from: Kind, to: Kind) -> Wait {
            match (from, to) {
                (Kind::Off, Kind::Busy) => Wait {
                    delay: COME,
                    hold: Duration::ZERO,
                },
                (Kind::Busy, Kind::Off) => Wait {
                    delay: Duration::ZERO,
                    hold: STAY,
                },
                _ => Wait::default(),
            }
        }
    }

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn damper() -> Damper<Light> {
        Damper::new(Light::Off, at(0))
    }

    #[test]
    fn a_state_that_comes_and_goes_inside_its_delay_is_never_shown() {
        let mut damper = damper();
        damper.want(at(10), Light::Busy(1));
        assert_eq!(damper.settle(at(10)), Some(at(300)));
        assert_eq!(damper.shown(), &Light::Off);
        damper.want(at(120), Light::Off);
        // As the core says, so nothing is pending and nothing is woken.
        assert_eq!(damper.settle(at(120)), None);
        assert_eq!(damper.shown(), &Light::Off);
        // And a late timer from the first want finds nothing to do.
        assert_eq!(damper.settle(at(310)), None);
        assert_eq!(damper.shown(), &Light::Off);
    }

    #[test]
    fn a_state_that_lasts_past_its_delay_is_shown_and_then_held() {
        let mut damper = damper();
        damper.want(at(0), Light::Busy(1));
        assert_eq!(damper.settle(at(299)), Some(at(1)));
        assert_eq!(damper.settle(at(300)), None);
        assert_eq!(damper.shown(), &Light::Busy(1));

        // It ends at once, but was shown only at 300: it leaves at 900.
        damper.want(at(350), Light::Off);
        assert_eq!(damper.settle(at(350)), Some(at(550)));
        assert_eq!(damper.shown(), &Light::Busy(1));
        assert_eq!(damper.settle(at(899)), Some(at(1)));
        assert_eq!(damper.settle(at(900)), None);
        assert_eq!(damper.shown(), &Light::Off);
    }

    #[test]
    fn a_change_inside_one_kind_does_not_start_the_delay_again() {
        let mut damper = damper();
        damper.want(at(0), Light::Busy(1));
        // Progress while it waits: the clock of the delay is the first's.
        damper.want(at(200), Light::Busy(2));
        damper.want(at(250), Light::Busy(3));
        assert_eq!(damper.settle(at(250)), Some(at(50)));
        assert_eq!(damper.settle(at(300)), None);
        assert_eq!(damper.shown(), &Light::Busy(3));
        // Shown, it follows at once.
        damper.want(at(310), Light::Busy(4));
        assert_eq!(damper.settle(at(310)), None);
        assert_eq!(damper.shown(), &Light::Busy(4));
    }

    #[test]
    fn a_state_that_returns_inside_the_delay_starts_the_delay_again() {
        let mut damper = damper();
        damper.want(at(0), Light::Busy(1));
        damper.want(at(100), Light::Off);
        damper.want(at(250), Light::Busy(1));
        // Not at 300: the busy of 250 has been wanted for 50 ms.
        assert_eq!(damper.settle(at(300)), Some(at(250)));
        assert_eq!(damper.settle(at(550)), None);
        assert_eq!(damper.shown(), &Light::Busy(1));
    }

    #[test]
    fn what_has_no_rule_shows_at_once_also_over_a_state_that_is_held() {
        let mut damper = damper();
        damper.want(at(0), Light::Busy(1));
        assert_eq!(damper.settle(at(300)), None);
        // A warning is not the spinner going away: it is not made to wait.
        damper.want(at(310), Light::Warn);
        assert_eq!(damper.settle(at(310)), None);
        assert_eq!(damper.shown(), &Light::Warn);
    }

    #[test]
    fn the_same_thing_said_again_changes_nothing() {
        let mut damper = damper();
        damper.want(at(0), Light::Busy(1));
        for ms in [10, 20, 30, 40, 50] {
            damper.want(at(ms), Light::Busy(1));
        }
        // The first want's clock still runs.
        assert_eq!(damper.settle(at(50)), Some(at(250)));
    }

    #[test]
    fn a_change_that_the_person_asked_for_shows_without_the_delay_but_with_the_hold() {
        let mut damper = damper();
        damper.rush(at(0), at(2_000));
        damper.want(at(5), Light::Busy(1));
        assert_eq!(damper.settle(at(5)), None);
        assert_eq!(damper.shown(), &Light::Busy(1));
        damper.want(at(50), Light::Off);
        assert_eq!(damper.settle(at(50)), Some(at(555)));
        assert_eq!(damper.settle(at(605)), None);
        assert_eq!(damper.shown(), &Light::Off);

        // After the window the rush is over.
        damper.want(at(2_500), Light::Busy(1));
        assert_eq!(damper.settle(at(2_500)), Some(at(300)));
    }

    #[test]
    fn a_long_odd_sequence_ends_as_the_core_says_and_never_shows_what_was_not_held() {
        // A deterministic scramble: states in odd orders, repeated, with the
        // time moving by steps that are not round.
        let states = [
            Light::Off,
            Light::Busy(1),
            Light::Busy(2),
            Light::Warn,
            Light::Off,
            Light::Busy(1),
            Light::Busy(1),
            Light::Off,
            Light::Off,
            Light::Warn,
            Light::Busy(2),
        ];
        let mut damper = damper();
        let mut now = 0_u64;
        let mut seed = 7_u64;
        let mut seen_busy_at: Option<u64> = None;
        for _ in 0..4_000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let state = states[usize::try_from(seed >> 33).unwrap_or(0) % states.len()];
            now += (seed >> 20) % 140;
            damper.want(at(now), state);
            let before = *damper.shown();
            damper.settle(at(now));
            let after = *damper.shown();
            if before != after {
                if matches!(after, Light::Busy(_)) && !matches!(before, Light::Busy(_)) {
                    seen_busy_at = Some(now);
                }
                if matches!(before, Light::Busy(_)) && after == Light::Off {
                    let came = seen_busy_at.expect("it was shown before it left");
                    assert!(now - came >= 600, "left after {} ms", now - came);
                }
            }
            if let Light::Busy(_) = after {
                assert!(seen_busy_at.is_some());
            }
        }
        // Left alone, it settles on what the core last said.
        let last = *damper.wanted();
        for step in 1..=4 {
            damper.settle(at(now + step * 1_000));
        }
        assert_eq!(*damper.shown(), last);
        assert_eq!(damper.settle(at(now + 10_000)), None);
    }
}
