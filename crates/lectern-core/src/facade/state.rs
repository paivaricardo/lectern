// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! How the sync stands: the account, the network, what is running and what is
//! wrong, in values that a screen turns into its own words.
//!
//! [`Status`] is the whole of it, sent in [`Event::Status`](super::Event)
//! whenever any part changes, and read with `Core::status()`. The area status
//! of the sidebar does not read its fields one by one: [`Status::standing`]
//! gives the row of the table in `design/spec/shell.md`.
//!
//! The types of the sync engine ([`pull::Report`](crate::sync::pull::Report),
//! [`Stopped`], [`ParseStop`]) are not in the interface: they are unfinished
//! while TAR-057, TAR-058 and TAR-059 are corrected, and the interface would
//! have to follow each change. The conversions are in this file alone.

use std::io;

use jiff::{SignedDuration, Timestamp};

use crate::content::ContentError;
use crate::instapaper::ApiError;
use crate::library::settings::SyncInterval;
use crate::library::LibraryError;
use crate::secrets::SecretError;
use crate::sync::account;
use crate::sync::outbox::Stopped;
use crate::sync::prefetch::{ParseStop, Stop};
use crate::sync::pull::{self, Changes, End};
use crate::sync::SyncError;

// --- The network ------------------------------------------------------------

/// Whether the machine can reach the network, as the interface says (the
/// core does not ask the system: `NetworkManager` and the portal are the
/// interface's, TAR-045).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Network {
    /// The default, until the interface says otherwise: a request that fails
    /// then is a [`Problem::Offline`].
    #[default]
    Online,
    /// Nothing leaves: the cycle that runs is stopped, none starts, and a
    /// command that needs the network answers
    /// [`FacadeError::Offline`](super::FacadeError::Offline).
    Offline,
}

// --- The account ------------------------------------------------------------

/// Whether the token of the connected account works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    /// The core has just opened: the keyring is being asked, and the library
    /// is already there to read.
    Checking,
    /// Nothing says otherwise.
    Working,
    /// Instapaper answered 401, or the token is not in the keyring any more:
    /// the user connects again. Reading goes on and nothing is lost.
    Refused,
    /// The keyring could not be read (locked, denied, unavailable). Not the
    /// fault of the token: it may work when the keyring does.
    Unreadable(SecretError),
}

/// The account, for the screens: the one of the library, with what only the
/// running core knows.
#[derive(Clone, PartialEq, Eq)]
pub enum Account {
    /// No account was ever connected.
    None,
    Connected {
        /// The name to show, when it is known.
        username: Option<String>,
        /// The switch "Sync with Instapaper".
        sync: bool,
        /// When the last whole pull ended.
        last_sync: Option<Timestamp>,
        token: Token,
    },
    /// No account is connected, and the articles of the last one are local
    /// copies.
    Disconnected {
        username: Option<String>,
        /// How many changes wait in the queue for the same account.
        waiting: u64,
    },
}

/// Without the user name.
impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Connected {
                sync,
                last_sync,
                token,
                ..
            } => f
                .debug_struct("Connected")
                .field("sync", sync)
                .field("last_sync", last_sync)
                .field("token", token)
                .finish_non_exhaustive(),
            Self::Disconnected { waiting, .. } => f
                .debug_struct("Disconnected")
                .field("waiting", waiting)
                .finish_non_exhaustive(),
        }
    }
}

impl Account {
    /// The account as the library has it, at the start: a connected account
    /// has a token that nobody has asked the keyring about yet
    /// ([`Token::Checking`]).
    pub fn from_library(status: account::Status) -> Self {
        match status {
            account::Status::NoAccount => Self::None,
            account::Status::Connected {
                username,
                sync,
                last_sync,
            } => Self::Connected {
                username,
                sync,
                last_sync,
                token: Token::Checking,
            },
            account::Status::Disconnected { username, waiting } => {
                Self::Disconnected { username, waiting }
            }
        }
    }
}

// --- What is running and what is wrong --------------------------------------

/// What the core is doing now for the sync.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Activity {
    #[default]
    Idle,
    /// The queue of changes goes to Instapaper.
    Sending,
    /// The changes of Instapaper come: how many of the `total` were read.
    Receiving { read: u64, total: u64 },
    /// The texts and the images of the articles come.
    Downloading,
}

/// Why a cycle did not do all it could. Not an error of a command: the
/// command that failed answers with [`FacadeError`](super::FacadeError); this
/// is what the cycle, which nobody asked for, found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Instapaper cannot be reached: it is not a fault, and never red.
    Offline,
    /// 401: the token no longer works.
    TokenRefused,
    /// 403: Instapaper does not let Lectern in.
    Suspended,
    /// 429: too many requests; `until` when the server said when to return.
    RateLimited { until: Option<Timestamp> },
    /// Instapaper is failing: the cycle tries again later.
    ServerFailing,
    /// The quota of Instapaper's text parser is used up: the articles keep
    /// their place and wait for a text.
    ParseQuota,
    /// The library failed (the disk is full, the file is damaged).
    Storage(LibraryError),
    /// The cache of images could not be written.
    Cache(io::ErrorKind),
    /// A bug: a task of the cycle panicked. It is logged, and the next cycle
    /// tries again. Only `Sync::Failed` says it.
    Internal,
}

impl Problem {
    /// Why a push stopped. `None` when it was not a trouble: the switch is off.
    pub fn of_push(stopped: Stopped) -> Option<Self> {
        match stopped {
            Stopped::NotSyncing => None,
            Stopped::Offline => Some(Self::Offline),
            Stopped::TokenRefused => Some(Self::TokenRefused),
            Stopped::Suspended => Some(Self::Suspended),
            Stopped::RateLimited => Some(Self::RateLimited { until: None }),
            Stopped::Failing => Some(Self::ServerFailing),
        }
    }

    /// Why the text parser was left alone. `None` when the account changed:
    /// it is what the user did.
    pub fn of_parse(stop: ParseStop) -> Option<Self> {
        match stop {
            ParseStop::Unauthorized => Some(Self::TokenRefused),
            ParseStop::QuotaExhausted => Some(Self::ParseQuota),
            ParseStop::Refused => Some(Self::Suspended),
            ParseStop::Unreachable => Some(Self::Offline),
            ParseStop::RateLimited { until } => Some(Self::RateLimited { until: Some(until) }),
            ParseStop::AccountChanged => None,
        }
    }

    /// Why a call of the cycle to Instapaper failed. `now` is the time of the
    /// answer, to say until when a 429 asked to wait.
    pub fn of_api(error: &ApiError, now: Timestamp) -> Self {
        match error {
            ApiError::Network(_) => Self::Offline,
            ApiError::Unauthorized => Self::TokenRefused,
            ApiError::QuotaExhausted => Self::ParseQuota,
            ApiError::Forbidden { .. } | ApiError::NotFound => Self::Suspended,
            ApiError::RateLimited { retry_after } => Self::RateLimited {
                until: retry_after
                    .and_then(|wait| SignedDuration::try_from(wait).ok())
                    .and_then(|wait| now.checked_add(wait).ok()),
            },
            _ => Self::ServerFailing,
        }
    }

    /// Why a step of a cycle failed with an error instead of a stop: what the
    /// push, the pull and the account's calls say. `None` when it is no
    /// trouble of the cycle: no account is connected any more, which is what
    /// the user did, and the keyring, which a cycle does not use.
    pub fn of_error(error: &SyncError, now: Timestamp) -> Option<Self> {
        match error {
            SyncError::NotConnected | SyncError::Secret(_) => None,
            SyncError::InvalidToken => Some(Self::TokenRefused),
            SyncError::Api(error) => Some(Self::of_api(error, now)),
            SyncError::Library(error) => Some(Self::Storage(*error)),
            SyncError::Content(ContentError::Io(kind)) => Some(Self::Cache(*kind)),
            SyncError::Content(_) => Some(Self::ServerFailing),
        }
    }

    /// Why a cycle of downloads ended early. A task of the cycle that panicked
    /// is not a stop: the prefetch counts it in `Report::tasks_lost`, puts its
    /// article off, and goes on.
    pub fn of_downloads(stop: Stop) -> Self {
        match stop {
            Stop::Library(error) => Self::Storage(error),
            Stop::Cache(kind) => Self::Cache(kind),
        }
    }
}

/// How the sync stands, all of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub account: Account,
    pub activity: Activity,
    pub network: Network,
    /// How many changes wait in the queue of the connected account.
    pub waiting: u64,
    /// What the last cycle found wrong, until the next one runs clean.
    pub problem: Option<Problem>,
}

impl Status {
    /// Before the core has read anything: no account, nothing running.
    pub fn nothing() -> Self {
        Self {
            account: Account::None,
            activity: Activity::Idle,
            network: Network::Online,
            waiting: 0,
            problem: None,
        }
    }

    /// The row of the area status that this is (`design/spec/shell.md`).
    ///
    /// A problem that has no row of its own (a 403, a quota, a server that is
    /// failing, a full disk) leaves the standing as it is and stays in
    /// [`problem`](Self::problem): the sidebar says nothing more, and
    /// Preferences does.
    pub fn standing(&self) -> Standing {
        let Account::Connected {
            sync,
            last_sync,
            token,
            ..
        } = &self.account
        else {
            return Standing::NoAccount;
        };
        let last_sync = *last_sync;
        if !sync {
            return Standing::NotSyncing;
        }
        match token {
            Token::Refused => {
                return Standing::TokenStopped {
                    waiting: self.waiting,
                }
            }
            Token::Unreadable(error) => return Standing::KeyringUnavailable(*error),
            Token::Checking | Token::Working => {}
        }
        if self.problem == Some(Problem::TokenRefused) {
            return Standing::TokenStopped {
                waiting: self.waiting,
            };
        }
        if self.network == Network::Offline {
            return Standing::Offline { last_sync };
        }
        match (self.activity, last_sync) {
            (Activity::Idle, Some(last_sync)) => Standing::InSync { last_sync },
            (Activity::Idle, None) => Standing::NeverSynced,
            (_, last_sync) => Standing::Syncing { last_sync },
        }
    }
}

/// The area status of the sidebar: the rows of its table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// "Not connected to Instapaper": no account, or the last was
    /// disconnected.
    NoAccount,
    /// "Not syncing with Instapaper": connected, with the switch off.
    NotSyncing,
    /// "Instapaper needs a new token", with how many changes wait.
    TokenStopped { waiting: u64 },
    /// The same row, for a keyring that cannot be read. The spec has no row
    /// of its own for it (decision for the manager: see the plan).
    KeyringUnavailable(SecretError),
    /// "Syncing with Instapaper…", with when the last sync ended.
    Syncing { last_sync: Option<Timestamp> },
    /// "Synced with Instapaper", with when. Never says it with no time:
    /// [`NeverSynced`](Self::NeverSynced) is the row for that.
    InSync { last_sync: Timestamp },
    /// Connected, with the switch on, and no cycle has ended yet: the first one
    /// is on its way. The screen must not say "Synced"; it has no time to show.
    NeverSynced,
    /// The two lines it had, with Sync Now insensitive; when nothing was ever
    /// synced, the screen has only the first.
    Offline { last_sync: Option<Timestamp> },
}

// --- The settings -----------------------------------------------------------

/// The settings that live in the core (DEC-041); the window state is the
/// interface's, in `GSettings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// "Check for New Items".
    pub sync_interval: SyncInterval,
}

// --- What a cycle did -------------------------------------------------------

/// How many things a cycle added, changed and removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub added: u64,
    pub changed: u64,
    pub removed: u64,
}

impl Counts {
    /// Whether anything is not as it was.
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

impl From<Changes> for Counts {
    fn from(changes: Changes) -> Self {
        let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
        Self {
            added: count(changes.added),
            changed: count(changes.changed),
            removed: count(changes.removed),
        }
    }
}

/// How a pull ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullEnd {
    /// Everything was read.
    Whole,
    /// Instapaper had less than it counted: the next cycle reads again.
    Cut,
    /// The switch was turned off, or the account changed, while it ran.
    Stopped,
}

impl From<End> for PullEnd {
    fn from(end: End) -> Self {
        match end {
            End::Whole => Self::Whole,
            End::Cut => Self::Cut,
            End::Stopped => Self::Stopped,
        }
    }
}

/// What the pull of a cycle brought.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pulled {
    pub items: Counts,
    pub folders: Counts,
    pub tags: Counts,
    /// How many articles of the library the pull could not confirm: they stay.
    pub unconfirmed: u64,
    /// How many changes Instapaper counts that did not come.
    pub missing: u64,
    /// `None` when the pull did not run.
    pub end: Option<PullEnd>,
}

impl From<&pull::Report> for Pulled {
    fn from(report: &pull::Report) -> Self {
        Self {
            items: report.items.into(),
            folders: report.folders.into(),
            tags: report.tags.into(),
            unconfirmed: report.unconfirmed,
            missing: report.missing,
            end: report.end.map(PullEnd::from),
        }
    }
}

/// What a whole cycle (send, receive, download) did, for
/// [`SyncEvent::Ended`](super::events::SyncEvent).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncSummary {
    /// How many changes went to Instapaper.
    pub sent: u64,
    /// How many are still in the queue.
    pub waiting: u64,
    pub pulled: Pulled,
    /// How many texts were stored.
    pub texts: u32,
    /// The cycle was stopped before its end (the network went away, an account
    /// command, closing): what it did before stays, and the rest comes with
    /// the next one. Not a problem of its own, so `problem` is `None` for it.
    pub interrupted: bool,
    /// What stopped it or spoiled a part of it, if anything did. A cycle that
    /// ends with a problem is still an ended cycle: what it did stays.
    pub problem: Option<Problem>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connected(sync: bool, token: Token) -> Account {
        Account::Connected {
            username: Some("ana".to_owned()),
            sync,
            last_sync: Some(Timestamp::from_second(1_000).expect("a time")),
            token,
        }
    }

    fn status(account: Account) -> Status {
        Status {
            account,
            ..Status::nothing()
        }
    }

    const LAST: Option<Timestamp> = Some(Timestamp::constant(1_000, 0));
    const SYNCED: Timestamp = Timestamp::constant(1_000, 0);

    #[test]
    fn the_sidebar_has_one_row_for_each_state_of_the_account() {
        assert_eq!(Status::nothing().standing(), Standing::NoAccount);
        let disconnected = Account::Disconnected {
            username: None,
            waiting: 3,
        };
        assert_eq!(status(disconnected).standing(), Standing::NoAccount);
        assert_eq!(
            status(connected(false, Token::Working)).standing(),
            Standing::NotSyncing
        );
        assert_eq!(
            status(connected(true, Token::Working)).standing(),
            Standing::InSync { last_sync: SYNCED }
        );
        // The first moments, with the keyring still being asked.
        assert_eq!(
            status(connected(true, Token::Checking)).standing(),
            Standing::InSync { last_sync: SYNCED }
        );
    }

    #[test]
    fn an_account_that_never_synced_is_not_in_sync() {
        let never = Account::Connected {
            username: None,
            sync: true,
            last_sync: None,
            token: Token::Working,
        };
        assert_eq!(status(never.clone()).standing(), Standing::NeverSynced);
        // While the first cycle runs it is syncing, with no time to show.
        let mut running = status(never.clone());
        running.activity = Activity::Sending;
        assert_eq!(running.standing(), Standing::Syncing { last_sync: None });
        // Offline, the two lines it had are one.
        let mut offline = status(never);
        offline.network = Network::Offline;
        assert_eq!(offline.standing(), Standing::Offline { last_sync: None });
    }

    #[test]
    fn a_refused_token_says_how_many_changes_wait() {
        let mut stopped = status(connected(true, Token::Refused));
        stopped.waiting = 5;
        assert_eq!(stopped.standing(), Standing::TokenStopped { waiting: 5 });
        // A 401 that the running cycle found, before the token is marked.
        let mut found = status(connected(true, Token::Working));
        found.waiting = 2;
        found.problem = Some(Problem::TokenRefused);
        assert_eq!(found.standing(), Standing::TokenStopped { waiting: 2 });
        // With the switch off, the token is not asked about.
        assert_eq!(
            status(connected(false, Token::Refused)).standing(),
            Standing::NotSyncing
        );
    }

    #[test]
    fn a_locked_keyring_is_not_a_refused_token() {
        let locked = status(connected(true, Token::Unreadable(SecretError::Locked)));
        assert_eq!(
            locked.standing(),
            Standing::KeyringUnavailable(SecretError::Locked)
        );
    }

    #[test]
    fn offline_keeps_the_two_lines_it_had_and_syncing_shows_the_last_sync() {
        let mut offline = status(connected(true, Token::Working));
        offline.network = Network::Offline;
        assert_eq!(offline.standing(), Standing::Offline { last_sync: LAST });

        for activity in [
            Activity::Sending,
            Activity::Receiving { read: 3, total: 10 },
            Activity::Downloading,
        ] {
            let mut running = status(connected(true, Token::Working));
            running.activity = activity;
            assert_eq!(running.standing(), Standing::Syncing { last_sync: LAST });
        }
    }

    #[test]
    fn a_problem_without_a_row_leaves_the_standing_alone() {
        for problem in [
            Problem::Suspended,
            Problem::ParseQuota,
            Problem::ServerFailing,
            Problem::RateLimited { until: None },
            Problem::Offline,
            Problem::Cache(io::ErrorKind::StorageFull),
            Problem::Storage(LibraryError::NotFound),
            Problem::Internal,
        ] {
            let mut troubled = status(connected(true, Token::Working));
            troubled.problem = Some(problem);
            assert_eq!(troubled.standing(), Standing::InSync { last_sync: SYNCED });
        }
    }

    #[test]
    fn a_connected_account_starts_with_a_token_nobody_has_checked() {
        let started = Account::from_library(account::Status::Connected {
            username: Some("ana".to_owned()),
            sync: true,
            last_sync: None,
        });
        assert_eq!(
            started,
            Account::Connected {
                username: Some("ana".to_owned()),
                sync: true,
                last_sync: None,
                token: Token::Checking,
            }
        );
        assert_eq!(
            Account::from_library(account::Status::NoAccount),
            Account::None
        );
        assert_eq!(
            Account::from_library(account::Status::Disconnected {
                username: None,
                waiting: 2
            }),
            Account::Disconnected {
                username: None,
                waiting: 2
            }
        );
    }

    #[test]
    fn the_name_of_the_user_is_not_in_debug() {
        let account = connected(true, Token::Working);
        let Account::Connected { .. } = &account else {
            unreachable!("built as connected");
        };
        assert!(!format!("{account:?}").contains("ana"));
        let gone = Account::Disconnected {
            username: Some("ana".to_owned()),
            waiting: 1,
        };
        assert!(!format!("{gone:?}").contains("ana"));
    }

    #[test]
    fn what_stopped_a_push_is_a_problem_unless_the_user_did_it() {
        assert_eq!(Problem::of_push(Stopped::NotSyncing), None);
        assert_eq!(Problem::of_push(Stopped::Offline), Some(Problem::Offline));
        assert_eq!(
            Problem::of_push(Stopped::TokenRefused),
            Some(Problem::TokenRefused)
        );
        assert_eq!(
            Problem::of_push(Stopped::Suspended),
            Some(Problem::Suspended)
        );
        assert_eq!(
            Problem::of_push(Stopped::RateLimited),
            Some(Problem::RateLimited { until: None })
        );
        assert_eq!(
            Problem::of_push(Stopped::Failing),
            Some(Problem::ServerFailing)
        );
    }

    #[test]
    fn what_stopped_the_downloads_is_a_problem_unless_the_user_did_it() {
        let until = Timestamp::from_second(50).expect("a time");
        assert_eq!(Problem::of_parse(ParseStop::AccountChanged), None);
        assert_eq!(
            Problem::of_parse(ParseStop::RateLimited { until }),
            Some(Problem::RateLimited { until: Some(until) })
        );
        assert_eq!(
            Problem::of_parse(ParseStop::QuotaExhausted),
            Some(Problem::ParseQuota)
        );
        assert_eq!(
            Problem::of_parse(ParseStop::Unauthorized),
            Some(Problem::TokenRefused)
        );
        assert_eq!(
            Problem::of_parse(ParseStop::Unreachable),
            Some(Problem::Offline)
        );
        assert_eq!(
            Problem::of_parse(ParseStop::Refused),
            Some(Problem::Suspended)
        );
        assert_eq!(
            Problem::of_downloads(Stop::Cache(io::ErrorKind::StorageFull)),
            Problem::Cache(io::ErrorKind::StorageFull)
        );
        assert_eq!(
            Problem::of_downloads(Stop::Library(LibraryError::NotFound)),
            Problem::Storage(LibraryError::NotFound)
        );
    }

    #[test]
    fn the_report_of_a_pull_becomes_counts_and_an_end() {
        let report = pull::Report {
            items: Changes {
                added: 2,
                changed: 1,
                removed: 0,
            },
            unconfirmed: 4,
            missing: 1,
            end: Some(End::Cut),
            ..pull::Report::default()
        };
        let pulled = Pulled::from(&report);
        assert_eq!(
            pulled.items,
            Counts {
                added: 2,
                changed: 1,
                removed: 0
            }
        );
        assert!(pulled.folders.is_empty() && pulled.tags.is_empty());
        assert_eq!((pulled.unconfirmed, pulled.missing), (4, 1));
        assert_eq!(pulled.end, Some(PullEnd::Cut));
        assert_eq!(Pulled::from(&pull::Report::default()).end, None);
    }

    #[test]
    fn what_a_step_failed_with_is_the_problem_of_the_cycle() {
        let now = Timestamp::from_second(1_000).expect("a time");
        let of = |error| Problem::of_error(&error, now);
        assert_eq!(of(SyncError::NotConnected), None);
        assert_eq!(of(SyncError::Secret(SecretError::Locked)), None);
        assert_eq!(of(SyncError::InvalidToken), Some(Problem::TokenRefused));
        assert_eq!(
            of(SyncError::Api(ApiError::Unauthorized)),
            Some(Problem::TokenRefused)
        );
        assert_eq!(
            of(SyncError::Library(LibraryError::Closed)),
            Some(Problem::Storage(LibraryError::Closed))
        );
        assert_eq!(
            of(SyncError::Content(ContentError::Io(
                io::ErrorKind::StorageFull
            ))),
            Some(Problem::Cache(io::ErrorKind::StorageFull))
        );
        assert_eq!(
            of(SyncError::Content(ContentError::Empty)),
            Some(Problem::ServerFailing)
        );
    }

    #[test]
    fn what_instapaper_answered_is_the_problem_of_the_cycle() {
        let now = Timestamp::from_second(1_000).expect("a time");
        let later = Timestamp::from_second(1_030).expect("a time");
        let cases = [
            (ApiError::Unauthorized, Problem::TokenRefused),
            (ApiError::QuotaExhausted, Problem::ParseQuota),
            (
                ApiError::Forbidden {
                    message: String::new(),
                },
                Problem::Suspended,
            ),
            (
                ApiError::RateLimited {
                    retry_after: Some(std::time::Duration::from_secs(30)),
                },
                Problem::RateLimited { until: Some(later) },
            ),
            (
                ApiError::RateLimited { retry_after: None },
                Problem::RateLimited { until: None },
            ),
            (
                ApiError::Server {
                    status: 503,
                    retry_after: None,
                },
                Problem::ServerFailing,
            ),
            (ApiError::InvalidResponse, Problem::ServerFailing),
        ];
        for (error, problem) in cases {
            assert_eq!(Problem::of_api(&error, now), problem);
        }
    }
}
