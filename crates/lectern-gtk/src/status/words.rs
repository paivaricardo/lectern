// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The two lines of the area status, and the time that one of them tells.
//!
//! `core::words` holds the sentences of errors and notices. These are not
//! errors: they say how the sync stands, row by row of the table in
//! `shell.md`, "The area status". Every function takes the time as an
//! argument, so that a test says "two minutes ago" without waiting for it.
//!
//! The time is told in whole minutes, hours and days since the last sync
//! ended, by the clock and not by the calendar, and it changes only when one
//! of those numbers does: [`Ago::changes_in`] says when, so that the screen
//! wakes for that moment and for no other.

use std::time::Duration;

use gettextrs::{gettext, ngettext};
use jiff::Timestamp;
use lectern_core::facade::state::Standing;
use lectern_core::secrets::SecretError;

/// The two lines. The second is absent when the row has only one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lines {
    pub first: String,
    pub second: Option<String>,
}

/// The lines of `standing`; `waiting` is how many changes wait in the queue
/// and `now` the time that "ago" counts to.
pub fn lines(standing: &Standing, waiting: u64, now: Timestamp) -> Lines {
    let both = |first: String, second: String| Lines {
        first,
        second: Some(second),
    };
    match standing {
        Standing::NoAccount => both(
            gettext("Not connected to Instapaper"),
            gettext("To Read stays in Lectern"),
        ),
        Standing::NotSyncing => both(
            gettext("Not syncing with Instapaper"),
            gettext("To Read stays in Lectern"),
        ),
        Standing::TokenStopped { waiting } => both(
            gettext("Instapaper needs a new token"),
            changes_waiting(*waiting),
        ),
        // The standing has no count for this row, the status does.
        Standing::KeyringUnavailable(error) => both(
            keyring(*error),
            if waiting > 0 {
                changes_waiting(waiting)
            } else {
                gettext("Syncing waits for the keyring")
            },
        ),
        Standing::Syncing { last_sync } => Lines {
            first: gettext("Syncing with Instapaper…"),
            second: last_sync.map(|last| last_synced(Ago::of(last, now))),
        },
        Standing::InSync { last_sync } => both(
            gettext("Synced with Instapaper"),
            since(Ago::of(*last_sync, now)),
        ),
        Standing::NeverSynced | Standing::Offline { last_sync: None } => Lines {
            first: gettext("Not synced with Instapaper yet"),
            second: None,
        },
        Standing::Offline {
            last_sync: Some(last),
        } => both(
            gettext("Synced with Instapaper"),
            since(Ago::of(*last, now)),
        ),
    }
}

/// When the last sync ended, if the row tells it: what the screen counts
/// from, and what it wakes up for.
pub fn last_sync_of(standing: &Standing) -> Option<Timestamp> {
    match standing {
        Standing::InSync { last_sync } => Some(*last_sync),
        Standing::Syncing { last_sync } | Standing::Offline { last_sync } => *last_sync,
        _ => None,
    }
}

fn changes_waiting(count: u64) -> String {
    if count == 0 {
        return gettext("Nothing waits to be sent");
    }
    let plural = u32::try_from(count).unwrap_or(u32::MAX);
    ngettext(
        "{} change waits to be sent",
        "{} changes wait to be sent",
        plural,
    )
    .replace("{}", &count.to_string())
}

/// The first line of a keyring that cannot be read: which of the four it is
/// tells the person what to do (unlock it, allow it, install one).
fn keyring(error: SecretError) -> String {
    match error {
        SecretError::Locked => gettext("The keyring is locked"),
        SecretError::Denied => gettext("Lectern may not use the keyring"),
        SecretError::Unavailable => gettext("There is no keyring to keep the token in"),
        SecretError::Failed => gettext("The keyring did not answer"),
    }
}

// --- The time ----------------------------------------------------------------

/// How long ago, in the units that the screen tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ago {
    /// Under a minute, and also a time that is a little ahead of the clock.
    JustNow,
    Minutes(u64),
    Hours(u64),
    Days(u64),
}

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

impl Ago {
    /// How long ago `last` was, as of `now`.
    pub fn of(last: Timestamp, now: Timestamp) -> Self {
        let seconds = now.as_second().saturating_sub(last.as_second());
        let whole = |unit: i64| u64::try_from(seconds / unit).unwrap_or(0);
        if seconds < MINUTE {
            Self::JustNow
        } else if seconds < HOUR {
            Self::Minutes(whole(MINUTE))
        } else if seconds < DAY {
            Self::Hours(whole(HOUR))
        } else {
            Self::Days(whole(DAY))
        }
    }

    /// How long until the words of `of(last, now)` are not true any more: the
    /// moment the count of minutes, hours or days goes up by one, which is
    /// always at least a second away, so that a timer for it never spins.
    pub fn changes_in(last: Timestamp, now: Timestamp) -> Duration {
        let seconds = now.as_second().saturating_sub(last.as_second());
        let next = if seconds < MINUTE {
            MINUTE
        } else if seconds < HOUR {
            (seconds / MINUTE + 1) * MINUTE
        } else if seconds < DAY {
            (seconds / HOUR + 1) * HOUR
        } else {
            (seconds / DAY + 1) * DAY
        };
        Duration::from_secs(u64::try_from(next - seconds).unwrap_or(1))
    }
}

/// "2 minutes ago", the second line of a row that is in sync.
fn since(ago: Ago) -> String {
    match ago {
        Ago::JustNow => gettext("Just now"),
        Ago::Minutes(count) => counted(
            &ngettext("{} minute ago", "{} minutes ago", plural(count)),
            count,
        ),
        Ago::Hours(count) => counted(
            &ngettext("{} hour ago", "{} hours ago", plural(count)),
            count,
        ),
        Ago::Days(count) => counted(&ngettext("{} day ago", "{} days ago", plural(count)), count),
    }
}

/// "Last synced 30 minutes ago", the second line of a row that is syncing.
fn last_synced(ago: Ago) -> String {
    match ago {
        Ago::JustNow => gettext("Last synced just now"),
        Ago::Minutes(count) => counted(
            &ngettext(
                "Last synced {} minute ago",
                "Last synced {} minutes ago",
                plural(count),
            ),
            count,
        ),
        Ago::Hours(count) => counted(
            &ngettext(
                "Last synced {} hour ago",
                "Last synced {} hours ago",
                plural(count),
            ),
            count,
        ),
        Ago::Days(count) => counted(
            &ngettext(
                "Last synced {} day ago",
                "Last synced {} days ago",
                plural(count),
            ),
            count,
        ),
    }
}

fn plural(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn counted(text: &str, count: u64) -> String {
    text.replace("{}", &count.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(seconds: i64) -> Timestamp {
        Timestamp::from_second(seconds).expect("a time")
    }

    const NOW: i64 = 1_000_000;

    fn lines_of(standing: &Standing) -> (String, Option<String>) {
        let lines = lines(standing, 0, time(NOW));
        (lines.first, lines.second)
    }

    fn said(first: &str, second: Option<&str>) -> (String, Option<String>) {
        (first.to_owned(), second.map(str::to_owned))
    }

    #[test]
    fn each_row_of_the_table_has_its_two_lines() {
        let two_minutes = time(NOW - 120);
        let half_hour = time(NOW - 30 * 60);
        assert_eq!(
            lines_of(&Standing::InSync {
                last_sync: two_minutes
            }),
            said("Synced with Instapaper", Some("2 minutes ago"))
        );
        assert_eq!(
            lines_of(&Standing::Syncing {
                last_sync: Some(half_hour)
            }),
            said(
                "Syncing with Instapaper…",
                Some("Last synced 30 minutes ago")
            )
        );
        // Offline keeps the two lines it had.
        assert_eq!(
            lines_of(&Standing::Offline {
                last_sync: Some(two_minutes)
            }),
            lines_of(&Standing::InSync {
                last_sync: two_minutes
            })
        );
        assert_eq!(
            lines_of(&Standing::NotSyncing),
            said(
                "Not syncing with Instapaper",
                Some("To Read stays in Lectern")
            )
        );
        assert_eq!(
            lines_of(&Standing::NoAccount),
            said(
                "Not connected to Instapaper",
                Some("To Read stays in Lectern")
            )
        );
    }

    #[test]
    fn a_stopped_token_tells_how_many_changes_wait_and_says_it_in_the_plural() {
        let stopped = |waiting| lines_of(&Standing::TokenStopped { waiting }).1;
        assert_eq!(stopped(5).as_deref(), Some("5 changes wait to be sent"));
        assert_eq!(stopped(1).as_deref(), Some("1 change waits to be sent"));
        assert_eq!(stopped(0).as_deref(), Some("Nothing waits to be sent"));
        assert_eq!(
            lines_of(&Standing::TokenStopped { waiting: 5 }).0,
            "Instapaper needs a new token"
        );
    }

    #[test]
    fn a_sync_that_never_ended_does_not_say_synced_nor_invent_a_time() {
        let never = said("Not synced with Instapaper yet", None);
        assert_eq!(lines_of(&Standing::NeverSynced), never);
        assert_eq!(lines_of(&Standing::Offline { last_sync: None }), never);
        // The first cycle runs: it says so, with no "last synced".
        assert_eq!(
            lines_of(&Standing::Syncing { last_sync: None }),
            said("Syncing with Instapaper…", None)
        );
    }

    #[test]
    fn each_cause_of_a_keyring_that_cannot_be_read_has_its_own_first_line() {
        let first = |error| lines_of(&Standing::KeyringUnavailable(error)).0;
        let all = [
            first(SecretError::Locked),
            first(SecretError::Denied),
            first(SecretError::Unavailable),
            first(SecretError::Failed),
        ];
        for (at, one) in all.iter().enumerate() {
            for other in &all[at + 1..] {
                assert_ne!(one, other);
            }
            assert!(!one.ends_with('.'), "a line of the bar is not a sentence");
        }
        // With changes waiting it says how many; with none, why it waits.
        let standing = Standing::KeyringUnavailable(SecretError::Locked);
        assert_eq!(
            lines(&standing, 0, time(NOW)).second.as_deref(),
            Some("Syncing waits for the keyring")
        );
        assert_eq!(
            lines(&standing, 3, time(NOW)).second.as_deref(),
            Some("3 changes wait to be sent")
        );
        // The count of the status does not reach rows that carry their own.
        assert_eq!(
            lines(&Standing::NotSyncing, 9, time(NOW)).second.as_deref(),
            Some("To Read stays in Lectern")
        );
    }

    #[test]
    fn the_time_is_told_in_whole_units_of_the_clock() {
        let ago = |seconds| Ago::of(time(NOW - seconds), time(NOW));
        assert_eq!(ago(0), Ago::JustNow);
        assert_eq!(ago(59), Ago::JustNow);
        assert_eq!(ago(60), Ago::Minutes(1));
        assert_eq!(ago(119), Ago::Minutes(1));
        assert_eq!(ago(120), Ago::Minutes(2));
        assert_eq!(ago(3_599), Ago::Minutes(59));
        assert_eq!(ago(3_600), Ago::Hours(1));
        assert_eq!(ago(86_399), Ago::Hours(23));
        assert_eq!(ago(86_400), Ago::Days(1));
        assert_eq!(ago(40 * 86_400 + 5), Ago::Days(40));
        // A clock a little behind the one that wrote the time.
        assert_eq!(ago(-300), Ago::JustNow);
        assert_eq!(since(Ago::Minutes(1)), "1 minute ago");
        assert_eq!(since(Ago::Hours(1)), "1 hour ago");
        assert_eq!(since(Ago::Days(2)), "2 days ago");
        assert_eq!(since(Ago::JustNow), "Just now");
        assert_eq!(last_synced(Ago::Days(1)), "Last synced 1 day ago");
        assert_eq!(last_synced(Ago::JustNow), "Last synced just now");
    }

    #[test]
    fn the_wake_up_is_the_moment_the_words_change_and_not_before() {
        // For every moment of three days, at the instant it says that the words
        // change, they do, and one second earlier they do not.
        let last = time(NOW);
        let mut seconds = 0_i64;
        let mut wakes = 0_u32;
        while seconds < 3 * 86_400 {
            let now = time(NOW + seconds);
            let wait = i64::try_from(Ago::changes_in(last, now).as_secs()).expect("small");
            assert!(wait >= 1);
            let before = Ago::of(last, now);
            assert_eq!(Ago::of(last, time(NOW + seconds + wait - 1)), before);
            assert_ne!(Ago::of(last, time(NOW + seconds + wait)), before);
            seconds += wait;
            wakes += 1;
        }
        // One wake for each change of the words, which is all it needs: the
        // first minute, 59 more minutes, 23 hours, then a day at a time.
        assert_eq!(wakes, 1 + 59 + 23 + 2);
    }

    #[test]
    fn a_time_in_the_future_is_just_now_until_the_clock_passes_it_by_a_minute() {
        let last = time(NOW + 300);
        // Five minutes ahead, and then a whole minute of "just now" more.
        let wait = Ago::changes_in(last, time(NOW));
        assert_eq!(wait, Duration::from_secs(360));
        assert_eq!(Ago::of(last, time(NOW)), Ago::JustNow);
    }
}
