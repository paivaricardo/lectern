// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the group of Instapaper shows, as plain values with no widget: the
//! table of states of `preferences.md` ("Accounts") written as one function.
//!
//! [`Shape::of`] takes how the sync stands (the core's `Status`) and what only
//! the screen knows ([`Facts`]), and says which rows are there, what each
//! says and which can be pressed. The component only copies it to its widgets,
//! so every state is tested here with no display.
//!
//! "The token stopped working" and "the keyring cannot be read" are the
//! core's own [`Standing`]: the sidebar reads the same, so the two never
//! disagree.

use std::time::Duration;

use gettextrs::{gettext, ngettext};
use jiff::Timestamp;
use lectern_core::facade::state::{Account, Activity, Network, Problem, Standing, Status};

use crate::core::words;
use crate::status::words as status_words;

/// What the screen knows beyond the core's `Status`.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a separate fact that only the screen knows"
)]
pub struct Facts<'a> {
    pub status: &'a Status,
    /// The time to count "minutes ago" from.
    pub now: Timestamp,
    /// The token field has something in it.
    pub filled: bool,
    /// An attempt to connect is under way, or the question of another account
    /// is open: the group reads "Connecting…".
    pub busy: bool,
    /// The last attempt was refused, and the token has not been touched since.
    pub refused: bool,
    /// Disconnect was pressed and its answer has not come.
    pub disconnecting: bool,
    /// The switch was flipped and the core has not answered: it shows the new
    /// position, insensitive, until it does.
    pub switching: Option<bool>,
}

/// Which of the three kinds of group it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// No account, or one that was disconnected: Get a Token, the token and
    /// Connect.
    Disconnected,
    /// Connected: the account, the switch and Disconnect.
    Connected,
    /// Connected, but Instapaper no longer accepts the token: the account with
    /// a warning, the rows for a new token, and Disconnect.
    Stopped,
}

/// The row of the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub title: String,
    pub subtitle: String,
    /// The warning icon of a token that stopped working.
    pub warning: bool,
    /// Sync Now: there is none while the token is stopped.
    pub sync_now: Option<bool>,
}

/// The switch "Sync To Read with Instapaper".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchRow {
    pub on: bool,
    pub subtitle: String,
    pub sensitive: bool,
}

/// What the group shows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a separate widget's state"
)]
pub struct Shape {
    pub mode: Mode,
    pub description: String,
    pub account: Option<AccountRow>,
    pub switch: Option<SwitchRow>,
    /// Get a Token, the token and Connect: the three rows for a token.
    pub token_rows: bool,
    /// The token's field takes text.
    pub token_sensitive: bool,
    /// The spinner in the token's row.
    pub spinner: bool,
    /// Only a refusal turns the token red.
    pub error: bool,
    pub connect_label: String,
    pub connect_sensitive: bool,
    /// `Some(sensitive)` when Disconnect is there.
    pub disconnect: Option<bool>,
}

impl Shape {
    /// The group for this status and these facts.
    pub fn of(facts: &Facts) -> Self {
        let status = facts.status;
        let mode = match &status.account {
            Account::None | Account::Disconnected { .. } => Mode::Disconnected,
            Account::Connected { .. } => match status.standing() {
                Standing::TokenStopped { .. } => Mode::Stopped,
                _ => Mode::Connected,
            },
        };
        let token_rows = mode != Mode::Connected;
        let connect_label = if facts.busy {
            gettext("Connecting…")
        } else if mode == Mode::Stopped {
            gettext("Connect Again")
        } else {
            gettext("Connect")
        };
        Self {
            mode,
            description: description(mode, status),
            account: (mode != Mode::Disconnected).then(|| account_row(mode, facts)),
            switch: (mode == Mode::Connected).then(|| switch_row(facts)),
            token_rows,
            token_sensitive: !facts.busy,
            spinner: facts.busy,
            error: facts.refused && !facts.busy,
            connect_label,
            connect_sensitive: token_rows && facts.filled && !facts.busy,
            disconnect: (mode != Mode::Disconnected).then_some(!facts.disconnecting),
        }
    }
}

/// The sentence under the title of the group.
fn description(mode: Mode, status: &Status) -> String {
    let intro = gettext("Sync To Read with Instapaper’s apps on your phone and on the web.");
    match (mode, &status.account) {
        (Mode::Connected, _) => intro,
        (Mode::Stopped, _) => {
            let first = gettext(
                "The token was replaced or revoked on Instapaper’s site. Connect with a new one to sync again.",
            );
            let second = if status.waiting == 0 {
                gettext("Nothing is lost.")
            } else {
                ngettext(
                    "Nothing is lost: {} change waits to be sent.",
                    "Nothing is lost: {} changes wait to be sent.",
                    count(status.waiting),
                )
                .replace("{}", &status.waiting.to_string())
            };
            format!("{first} {second}")
        }
        (Mode::Disconnected, Account::Disconnected { username, waiting }) => {
            let first = match username {
                Some(name) => gettext("The articles from {} stay in Lectern as local copies.")
                    .replace("{}", name),
                None => gettext("Your articles stay in Lectern as local copies."),
            };
            let second = if *waiting == 0 {
                gettext("Connect the same account to sync them again.")
            } else {
                ngettext(
                    "Connect the same account to sync them again: {} change waits to be sent.",
                    "Connect the same account to sync them again: {} changes wait to be sent.",
                    count(*waiting),
                )
                .replace("{}", &waiting.to_string())
            };
            format!("{first} {second}")
        }
        (Mode::Disconnected, _) => format!(
            "{intro} {}",
            gettext("Lectern keeps the token in your keyring.")
        ),
    }
}

fn account_row(mode: Mode, facts: &Facts) -> AccountRow {
    let status = facts.status;
    let Account::Connected { username, sync, .. } = &status.account else {
        // Only a connected account has a row: `Shape::of` asks no other.
        return AccountRow {
            title: String::new(),
            subtitle: String::new(),
            warning: false,
            sync_now: None,
        };
    };
    let title = username
        .clone()
        .unwrap_or_else(|| gettext("Instapaper Account"));
    let stopped = mode == Mode::Stopped;
    let subtitle = subtitle(status, facts.now);
    let can_sync = *sync
        && status.network == Network::Online
        && status.activity == Activity::Idle
        && !facts.disconnecting;
    AccountRow {
        title,
        subtitle,
        warning: stopped,
        sync_now: (!stopped).then_some(can_sync),
    }
}

fn switch_row(facts: &Facts) -> SwitchRow {
    let on = match &facts.status.account {
        Account::Connected { sync, .. } => *sync,
        _ => false,
    };
    let on = facts.switching.unwrap_or(on);
    let subtitle = if on {
        gettext(
            "Articles you save also go to Instapaper. Progress, favorites, archive, tags and highlights sync both ways.",
        )
    } else {
        gettext(
            "Nothing goes to Instapaper. What you change in its articles waits until you turn this on again.",
        )
    };
    SwitchRow {
        on,
        subtitle,
        sensitive: facts.switching.is_none() && !facts.disconnecting,
    }
}

/// The second line of the account row, in the order of the sidebar's own
/// (`Status::standing`): a switch that is off says so before anything else,
/// and a keyring that cannot be read comes before the time. The words of the
/// keyring and of the time are the sidebar's (`status::words`), so that the
/// two say the same thing.
fn subtitle(status: &Status, now: Timestamp) -> String {
    let standing = status.standing();
    match &standing {
        Standing::TokenStopped { .. } => gettext("Instapaper no longer accepts the token"),
        Standing::NotSyncing => gettext("Not syncing"),
        Standing::KeyringUnavailable(_) => {
            status_words::lines(&standing, status.waiting, now).first
        }
        Standing::Syncing { .. } => gettext("Syncing…"),
        Standing::InSync { last_sync } => {
            problem_words(status).unwrap_or_else(|| last_synced(Some(*last_sync), now))
        }
        Standing::NeverSynced => problem_words(status).unwrap_or_else(|| last_synced(None, now)),
        Standing::Offline { last_sync } => last_synced(*last_sync, now),
        Standing::NoAccount => String::new(),
    }
}

/// What a problem that lasts says, or `None` when the row shows none: being
/// offline is not an error, a server that is failing is tried again by the
/// next cycle, and a token that was refused is its own state.
///
/// The words are `core::words::problem`'s. That function says nothing of the
/// quota of the text parser, because the sidebar leaves it to Preferences:
/// these are the words for it.
fn problem_words(status: &Status) -> Option<String> {
    match status.problem.as_ref()? {
        Problem::Offline | Problem::ServerFailing => None,
        Problem::ParseQuota => Some(gettext("Instapaper’s text quota is used up.")),
        other => words::problem(other),
    }
}

/// How long until the time that the row tells is not true any more, or `None`
/// when it tells none.
pub fn changes_in(status: &Status, now: Timestamp) -> Option<Duration> {
    let last = match status.standing() {
        Standing::InSync { last_sync } if problem_words(status).is_none() => last_sync,
        Standing::Offline {
            last_sync: Some(last_sync),
        } => last_sync,
        _ => return None,
    };
    Some(status_words::Ago::changes_in(last, now))
}

/// "Last synced 2 minutes ago", or that it never did. The sidebar's second
/// line of a cycle that runs says it with the very same words.
fn last_synced(last_sync: Option<Timestamp>, now: Timestamp) -> String {
    let Some(last) = last_sync else {
        return gettext("Not synced yet");
    };
    let standing = Standing::Syncing {
        last_sync: Some(last),
    };
    status_words::lines(&standing, 0, now)
        .second
        .unwrap_or_default()
}

/// The number that `ngettext` chooses the form by.
fn count(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use lectern_core::facade::state::{Problem, Token};
    use lectern_core::secrets::SecretError;

    use super::*;

    const NOW: Timestamp = Timestamp::constant(10_000_000, 0);

    fn minutes_ago(minutes: i64) -> Timestamp {
        Timestamp::from_second(NOW.as_second() - minutes * 60).expect("a time")
    }

    fn connected(sync: bool, token: Token) -> Status {
        Status {
            account: Account::Connected {
                username: Some("helena.varga@example.org".to_owned()),
                sync,
                last_sync: Some(minutes_ago(2)),
                token,
            },
            ..Status::nothing()
        }
    }

    fn facts(status: &Status) -> Facts<'_> {
        Facts {
            status,
            now: NOW,
            filled: false,
            busy: false,
            refused: false,
            disconnecting: false,
            switching: None,
        }
    }

    fn disconnected(username: Option<&str>, waiting: u64) -> Status {
        Status {
            account: Account::Disconnected {
                username: username.map(str::to_owned),
                waiting,
            },
            ..Status::nothing()
        }
    }

    // --- The table of states, one row of the spec each ---------------------

    #[test]
    fn disconnected_shows_get_a_token_the_token_and_connect_which_waits_for_the_field() {
        let status = Status::nothing();
        let empty = Shape::of(&facts(&status));
        assert_eq!(empty.mode, Mode::Disconnected);
        assert!(empty.token_rows && empty.account.is_none() && empty.switch.is_none());
        assert_eq!(empty.disconnect, None);
        assert_eq!(empty.connect_label, "Connect");
        assert!(
            !empty.connect_sensitive,
            "insensitive while the field is empty"
        );
        assert!(empty.token_sensitive && !empty.spinner && !empty.error);
        assert_eq!(
            empty.description,
            "Sync To Read with Instapaper’s apps on your phone and on the web. Lectern keeps the token in your keyring."
        );

        let filled = Shape::of(&Facts {
            filled: true,
            ..facts(&status)
        });
        assert!(filled.connect_sensitive);
    }

    #[test]
    fn connecting_locks_the_field_and_the_button_and_shows_the_spinner() {
        let status = Status::nothing();
        let shape = Shape::of(&Facts {
            filled: true,
            busy: true,
            ..facts(&status)
        });
        assert_eq!(shape.connect_label, "Connecting…");
        assert!(shape.spinner && !shape.token_sensitive && !shape.connect_sensitive);
        assert!(shape.token_rows, "the group still shows the token");
    }

    #[test]
    fn a_refusal_is_the_only_thing_that_paints_the_token_red_and_typing_clears_it() {
        let status = Status::nothing();
        let refused = Shape::of(&Facts {
            filled: true,
            refused: true,
            ..facts(&status)
        });
        assert!(refused.error);
        assert!(refused.connect_sensitive, "the text is kept for correction");
        // Nothing else that the screen knows reddens it: not the network, not
        // a problem of the sync, not a stopped token.
        let mut offline = Status::nothing();
        offline.network = Network::Offline;
        offline.problem = Some(Problem::Offline);
        let others = [&offline, &connected(true, Token::Refused)];
        for status in others {
            assert!(!Shape::of(&facts(status)).error);
        }
        // While it connects again, it is not red.
        let again = Shape::of(&Facts {
            refused: true,
            busy: true,
            ..facts(&Status::nothing())
        });
        assert!(!again.error);
    }

    #[test]
    fn connected_shows_the_account_the_switch_and_disconnect_and_no_token() {
        let status = connected(true, Token::Working);
        let shape = Shape::of(&facts(&status));
        assert_eq!(shape.mode, Mode::Connected);
        assert!(!shape.token_rows && !shape.connect_sensitive);
        let account = shape.account.expect("the account");
        assert_eq!(account.title, "helena.varga@example.org");
        assert_eq!(account.subtitle, "Last synced 2 minutes ago");
        assert!(!account.warning);
        assert_eq!(account.sync_now, Some(true));
        let switch = shape.switch.expect("the switch");
        assert!(switch.on && switch.sensitive);
        assert_eq!(
            switch.subtitle,
            "Articles you save also go to Instapaper. Progress, favorites, archive, tags and highlights sync both ways."
        );
        assert_eq!(shape.disconnect, Some(true));
        assert_eq!(
            shape.description,
            "Sync To Read with Instapaper’s apps on your phone and on the web."
        );
    }

    #[test]
    fn a_connected_account_that_cannot_reach_instapaper_stays_connected_with_no_error() {
        let mut status = connected(true, Token::Working);
        status.network = Network::Offline;
        status.problem = Some(Problem::Offline);
        let shape = Shape::of(&facts(&status));
        assert_eq!(shape.mode, Mode::Connected);
        assert!(!shape.error);
        let account = shape.account.expect("the account");
        assert_eq!(account.subtitle, "Last synced 2 minutes ago");
        assert_eq!(account.sync_now, Some(false), "nowhere to send it");
    }

    #[test]
    fn with_the_switch_off_sync_now_waits_and_the_subtitles_say_so() {
        let status = connected(false, Token::Working);
        let shape = Shape::of(&facts(&status));
        let account = shape.account.expect("the account");
        assert_eq!(account.subtitle, "Not syncing");
        assert_eq!(account.sync_now, Some(false));
        let switch = shape.switch.expect("the switch");
        assert!(!switch.on);
        assert_eq!(
            switch.subtitle,
            "Nothing goes to Instapaper. What you change in its articles waits until you turn this on again."
        );
    }

    #[test]
    fn the_switch_shows_the_position_that_was_asked_and_waits_for_the_answer() {
        let status = connected(false, Token::Working);
        let shape = Shape::of(&Facts {
            switching: Some(true),
            ..facts(&status)
        });
        let switch = shape.switch.expect("the switch");
        assert!(switch.on && !switch.sensitive);
    }

    #[test]
    fn a_running_cycle_says_so_and_sync_now_does_not_ask_for_another() {
        let mut status = connected(true, Token::Working);
        status.activity = Activity::Sending;
        let account = Shape::of(&facts(&status)).account.expect("the account");
        assert_eq!(account.subtitle, "Syncing…");
        assert_eq!(account.sync_now, Some(false));
    }

    #[test]
    fn a_token_that_stopped_working_has_the_warning_the_rows_for_a_new_token_and_disconnect() {
        let mut status = connected(true, Token::Refused);
        status.waiting = 5;
        let shape = Shape::of(&Facts {
            filled: true,
            ..facts(&status)
        });
        assert_eq!(shape.mode, Mode::Stopped);
        let account = shape.account.expect("the account");
        assert!(account.warning);
        assert_eq!(account.subtitle, "Instapaper no longer accepts the token");
        assert_eq!(account.sync_now, None);
        assert!(
            shape.switch.is_none(),
            "no switch while the token is stopped"
        );
        assert!(shape.token_rows && shape.connect_sensitive);
        assert_eq!(shape.connect_label, "Connect Again");
        assert_eq!(shape.disconnect, Some(true));
        assert!(!shape.error, "the new token is not red: nobody refused it");
        assert_eq!(
            shape.description,
            "The token was replaced or revoked on Instapaper’s site. Connect with a new one to sync again. Nothing is lost: 5 changes wait to be sent."
        );
    }

    #[test]
    fn a_401_that_a_cycle_found_is_the_same_state_as_a_token_marked_refused() {
        let mut status = connected(true, Token::Working);
        status.problem = Some(Problem::TokenRefused);
        assert_eq!(Shape::of(&facts(&status)).mode, Mode::Stopped);
    }

    #[test]
    fn what_waits_is_counted_with_the_right_plural_or_not_said_at_all() {
        let mut one = connected(true, Token::Refused);
        one.waiting = 1;
        assert!(Shape::of(&facts(&one))
            .description
            .ends_with("Nothing is lost: 1 change waits to be sent."));
        let none = connected(true, Token::Refused);
        assert!(Shape::of(&facts(&none))
            .description
            .ends_with("Nothing is lost."));
    }

    #[test]
    fn a_disconnected_account_names_itself_says_its_articles_stay_and_how_many_changes_wait() {
        let status = disconnected(Some("helena.varga@example.org"), 5);
        let shape = Shape::of(&facts(&status));
        assert_eq!(shape.mode, Mode::Disconnected);
        assert!(shape.token_rows && shape.account.is_none());
        assert_eq!(
            shape.description,
            "The articles from helena.varga@example.org stay in Lectern as local copies. Connect the same account to sync them again: 5 changes wait to be sent."
        );
        let one = Shape::of(&facts(&disconnected(Some("ana"), 1))).description;
        assert!(one.ends_with("1 change waits to be sent."), "{one}");
        let none = Shape::of(&facts(&disconnected(Some("ana"), 0))).description;
        assert_eq!(
            none,
            "The articles from ana stay in Lectern as local copies. Connect the same account to sync them again."
        );
        let nameless = Shape::of(&facts(&disconnected(None, 0))).description;
        assert!(nameless.starts_with("Your articles stay in Lectern as local copies."));
    }

    #[test]
    fn a_keyring_that_cannot_be_read_is_said_in_the_sidebars_words_and_is_not_a_stopped_token() {
        for (error, sentence) in [
            (SecretError::Locked, "The keyring is locked"),
            (SecretError::Denied, "Lectern may not use the keyring"),
            (
                SecretError::Unavailable,
                "There is no keyring to keep the token in",
            ),
            (SecretError::Failed, "The keyring did not answer"),
        ] {
            let status = connected(true, Token::Unreadable(error));
            let shape = Shape::of(&facts(&status));
            assert_eq!(shape.mode, Mode::Connected);
            assert_eq!(shape.account.expect("the account").subtitle, sentence);
            assert!(!shape.error && !shape.token_rows);
        }
    }

    #[test]
    fn a_switch_that_is_off_says_so_before_the_keyring_or_a_stopped_token() {
        for token in [Token::Unreadable(SecretError::Locked), Token::Refused] {
            let status = connected(false, token);
            let shape = Shape::of(&facts(&status));
            assert_eq!(shape.mode, Mode::Connected);
            assert_eq!(shape.account.expect("the account").subtitle, "Not syncing");
        }
    }

    #[test]
    fn a_problem_that_lasts_is_said_in_the_account_row_and_the_others_are_not() {
        let said = |problem: Problem| {
            let mut status = connected(true, Token::Working);
            status.problem = Some(problem);
            Shape::of(&facts(&status)).account.expect("the account")
        };
        for problem in [
            Problem::Suspended,
            Problem::RateLimited { until: None },
            Problem::ParseQuota,
            Problem::Storage(lectern_core::library::LibraryError::NotFound),
            Problem::Cache(std::io::ErrorKind::StorageFull),
            Problem::Internal,
        ] {
            let row = said(problem.clone());
            assert!(
                !row.subtitle.starts_with("Last synced"),
                "{problem:?}: {}",
                row.subtitle
            );
            assert!(row.subtitle.ends_with('.'), "{problem:?}: {}", row.subtitle);
            assert!(!row.warning, "a problem is no stopped token");
        }
        assert_eq!(
            said(Problem::ParseQuota).subtitle,
            "Instapaper’s text quota is used up."
        );
        // Offline and a server that fails are no error: the time stays.
        for problem in [Problem::Offline, Problem::ServerFailing] {
            assert_eq!(
                said(problem).subtitle,
                "Last synced 2 minutes ago",
                "no error"
            );
        }
    }

    #[test]
    fn a_problem_gives_way_to_the_cycle_that_runs_and_to_a_network_that_is_gone() {
        let mut status = connected(true, Token::Working);
        status.problem = Some(Problem::Suspended);
        status.activity = Activity::Sending;
        let running = Shape::of(&facts(&status)).account.expect("the account");
        assert_eq!(running.subtitle, "Syncing…");

        status.activity = Activity::Idle;
        status.network = Network::Offline;
        let offline = Shape::of(&facts(&status)).account.expect("the account");
        assert_eq!(offline.subtitle, "Last synced 2 minutes ago");
    }

    #[test]
    fn disconnect_waits_for_its_answer_so_that_it_is_not_pressed_twice() {
        let status = connected(true, Token::Working);
        let shape = Shape::of(&Facts {
            disconnecting: true,
            ..facts(&status)
        });
        assert_eq!(shape.disconnect, Some(false));
    }

    #[test]
    fn an_account_with_no_name_is_still_a_row() {
        let status = Status {
            account: Account::Connected {
                username: None,
                sync: true,
                last_sync: None,
                token: Token::Working,
            },
            ..Status::nothing()
        };
        let account = Shape::of(&facts(&status)).account.expect("the account");
        assert_eq!(account.title, "Instapaper Account");
        assert_eq!(account.subtitle, "Not synced yet");
    }

    #[test]
    fn the_time_of_the_last_sync_is_said_in_the_unit_that_fits_and_as_the_sidebar_says_it() {
        let ago = |seconds: i64| {
            last_synced(
                Some(Timestamp::from_second(NOW.as_second() - seconds).expect("a time")),
                NOW,
            )
        };
        assert_eq!(ago(0), "Last synced just now");
        assert_eq!(ago(59), "Last synced just now");
        assert_eq!(ago(60), "Last synced 1 minute ago");
        assert_eq!(ago(59 * 60), "Last synced 59 minutes ago");
        assert_eq!(ago(3_600), "Last synced 1 hour ago");
        assert_eq!(ago(5 * 3_600), "Last synced 5 hours ago");
        // The bar says "1 day ago" from 24 to 48 hours, and so does this.
        assert_eq!(ago(24 * 3_600), "Last synced 1 day ago");
        assert_eq!(ago(47 * 3_600), "Last synced 1 day ago");
        assert_eq!(ago(3 * 24 * 3_600), "Last synced 3 days ago");
        // A clock that is behind the account's is not a time in the future.
        assert_eq!(ago(-120), "Last synced just now");
        assert_eq!(last_synced(None, NOW), "Not synced yet");
    }

    #[test]
    fn the_time_changes_when_the_count_does_and_only_while_the_row_tells_a_time() {
        let status = connected(true, Token::Working);
        // Two minutes ago exactly: the next minute turns in sixty seconds.
        assert_eq!(changes_in(&status, NOW), Some(Duration::from_secs(60)));

        let off = connected(false, Token::Working);
        assert_eq!(changes_in(&off, NOW), None);
        let mut running = connected(true, Token::Working);
        running.activity = Activity::Sending;
        assert_eq!(changes_in(&running, NOW), None);
        let mut troubled = connected(true, Token::Working);
        troubled.problem = Some(Problem::Suspended);
        assert_eq!(changes_in(&troubled, NOW), None);
        let mut offline = connected(true, Token::Working);
        offline.network = Network::Offline;
        assert_eq!(changes_in(&offline, NOW), Some(Duration::from_secs(60)));
        assert_eq!(changes_in(&Status::nothing(), NOW), None);
    }

    #[test]
    fn nothing_that_can_be_pressed_stays_on_while_disconnect_waits() {
        let status = connected(true, Token::Working);
        let shape = Shape::of(&Facts {
            disconnecting: true,
            ..facts(&status)
        });
        assert_eq!(shape.account.expect("the account").sync_now, Some(false));
        assert!(!shape.switch.expect("the switch").sensitive);
        assert_eq!(shape.disconnect, Some(false));
    }
}
