// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Instapaper account as the core sees it: connect with a token checked
//! by `GET /me`, disconnect keeping the items, and the switch. Written by
//! TAR-056.
//!
//! The account is in two places that share no transaction. The library knows
//! whose articles it has, the name, the switch and the link
//! ([`InstapaperLink`]); the keyring has the token, with the id of its
//! account beside it. Either can be newer than the other: the app may be
//! killed between the two writes, or the library may come from a backup. So:
//!
//! - A token is used only when its account is the one of the library. The
//!   queue of an account is never sent to another one.
//! - Whenever the keyring may hold a token that nobody will use, the link
//!   says so first, or the id beside the token does, and [`open`] deletes it.
//! - The token is stored before the library changes: the keyring may refuse
//!   it, and the articles of another account would not come back.
//!
//! `plans/TAR-056.md` has every state a crash can leave, and what becomes of
//! it.
//!
//! A future may be dropped at any time, as when the dialog closes on a
//! connection: that leaves one of those states, and [`open`], called after,
//! clears it at once. A change of the library already on its way still
//! happens, and then [`open`] answers with the token of the new connection.
//!
//! # One at a time
//!
//! [`open`], [`connect`], [`replace_account`], [`disconnect`],
//! [`undo_disconnect`], [`discard_token`] and [`set_sync`] run one at a time,
//! in the order the user asked for them: the caller (the facade, TAR-060)
//! holds one async mutex for all of them, from the call to its answer. A
//! dialog that closes drops its [`connect`] before anything else runs. Those
//! that take a [`SecretStore`] may wait for the user to unlock the keyring,
//! however long that takes; the library goes on meanwhile, and only the
//! account waits.
//!
//! Nothing here detects a caller that breaks this, and it costs more than a
//! new try. A [`disconnect`] that is answered while a connection waits for the
//! keyring is lost: the account ends up connected, with the switch on. A
//! token may stay in the keyring with nothing that says so. Only the worst is
//! kept out even then: [`open`] does not answer with the token of another
//! account than the one the library has.
//!
//! # The sync cycle stops first
//!
//! A sync cycle has the client of the account it began with. If it went on
//! after [`connect`], [`replace_account`] or [`disconnect`], it would put the
//! articles of that account in the library of another one, or send the
//! changes of an account that the user was told is disconnected. So the
//! caller stops it before any of the three. An answer may still be on its
//! way: each transaction of a cycle that writes asks [`connected`] whether the
//! account is still the one the cycle began with, and otherwise writes
//! nothing.

use std::fmt;

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction};

use super::SyncError;
use crate::instapaper::types::{User, UserId};
use crate::instapaper::{AccountApi, ApiConnector, ApiError};
use crate::library::connection::Library;
use crate::library::settings::{
    InstapaperLink, INSTAPAPER_LINK, INSTAPAPER_SYNC, INSTAPAPER_USERNAME,
};
use crate::library::types::Instant;
use crate::library::{folders, items, tags, LibraryError};
use crate::secrets::{Secret, SecretError, SecretKey, SecretStore};

// --- What the account is ----------------------------------------------------

/// The account, for the screens.
#[derive(Clone, PartialEq, Eq)]
pub enum Status {
    /// No account was ever connected.
    NoAccount,
    Connected {
        /// The name to show, when it is known.
        username: Option<String>,
        /// The switch.
        sync: bool,
        /// When the last whole pull ended.
        last_sync: Option<Timestamp>,
    },
    /// No account is connected, and the articles of the last one are local
    /// copies.
    Disconnected {
        username: Option<String>,
        /// How many changes wait in the queue for the same account. It grows
        /// with each change to one of its articles.
        waiting: u64,
    },
}

/// Without the user name.
impl fmt::Debug for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAccount => f.write_str("NoAccount"),
            Self::Connected {
                username: _,
                sync,
                last_sync,
            } => f
                .debug_struct("Connected")
                .field("sync", sync)
                .field("last_sync", last_sync)
                .finish_non_exhaustive(),
            Self::Disconnected {
                username: _,
                waiting,
            } => f
                .debug_struct("Disconnected")
                .field("waiting", waiting)
                .finish_non_exhaustive(),
        }
    }
}

/// The account, as the library has it.
pub fn status(connection: &Connection) -> Result<Status, LibraryError> {
    if account(connection)?.is_none() {
        return Ok(Status::NoAccount);
    }
    let username = INSTAPAPER_USERNAME.read(connection)?;
    if connected(connection)?.is_none() {
        let waiting = count(connection, "SELECT count(*) FROM outbox")?;
        return Ok(Status::Disconnected { username, waiting });
    }
    let last_sync: Option<Instant> = connection.query_row(
        "SELECT pulled_at FROM sync_state WHERE service = 'instapaper'",
        [],
        |row| row.get(0),
    )?;
    Ok(Status::Connected {
        username,
        sync: INSTAPAPER_SYNC.read(connection)?,
        last_sync: last_sync.map(|Instant(pulled_at)| pulled_at),
    })
}

/// Whether To Read goes along with Instapaper: an account is connected and
/// the switch is on. Otherwise nothing goes there: the changes to its articles
/// wait in the queue, and a new article is only in Lectern.
pub fn is_syncing(connection: &Connection) -> Result<bool, LibraryError> {
    Ok(connected(connection)?.is_some() && INSTAPAPER_SYNC.read(connection)?)
}

/// Turns the switch on or off, for the connected account;
/// [`SyncError::NotConnected`] when there is none.
pub async fn set_sync(library: &Library, on: bool) -> Result<(), SyncError> {
    while_connected(library, move |connection| {
        INSTAPAPER_SYNC.write(connection, &on)
    })
    .await
}

/// The account that the synced data of the library belongs to, connected or
/// not. The facade compares it with the one its lists were built for, to know
/// when the articles on the screen are another account's.
pub fn account(connection: &Connection) -> Result<Option<UserId>, LibraryError> {
    let account = connection
        .query_row(
            "SELECT account_id FROM sync_state WHERE service = 'instapaper'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(account.flatten())
}

/// The id of the connected account, or `None` when there is none.
///
/// This is the check of the sync cycle, the pull and the outbox: it keeps the
/// id it began with and asks again in the transaction of each write, which
/// happens only if it is still that account.
pub fn connected(connection: &Connection) -> Result<Option<UserId>, LibraryError> {
    match INSTAPAPER_LINK.read(connection)? {
        InstapaperLink::Connected => account(connection),
        InstapaperLink::Disconnected
        | InstapaperLink::Undoable { .. }
        | InstapaperLink::Leftover => Ok(None),
    }
}

/// Makes a change to the connected account, in one transaction.
async fn while_connected(
    library: &Library,
    change: impl FnOnce(&Transaction<'_>) -> Result<(), LibraryError> + Send + 'static,
) -> Result<(), SyncError> {
    let changed = library
        .call(move |connection| {
            let transaction = connection.transaction()?;
            let connected = connected(&transaction)?.is_some();
            if connected {
                change(&transaction)?;
            }
            transaction.commit()?;
            Ok(connected)
        })
        .await?;
    if changed {
        Ok(())
    } else {
        Err(SyncError::NotConnected)
    }
}

/// How many changes wait in the outbox, whatever they are and whichever
/// account they are for: what the interface says as "N changes waiting".
pub fn waiting(connection: &Connection) -> Result<u64, LibraryError> {
    count(connection, "SELECT count(*) FROM outbox")
}

/// The answer of a `SELECT count(*)`.
fn count(connection: &Connection, query: &str) -> Result<u64, LibraryError> {
    let rows: i64 = connection.query_row(query, [], |row| row.get(0))?;
    // A count is never negative.
    Ok(rows.unsigned_abs())
}

// --- The token --------------------------------------------------------------

const TOKEN: SecretKey = SecretKey::InstapaperToken;

/// What the keyring has for the library's account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// No account is connected.
    NoAccount,
    /// The token of the connected account.
    Token(Secret),
    /// An account is connected, but its token is not in the keyring. As after
    /// a 401, the changes wait until [`connect`] has a new one.
    TokenMissing,
}

/// The token to build the client with: when the app starts, and after a
/// connection that was dropped before its end.
///
/// First it deletes a token that nobody will use, left by a disconnection or
/// by a connection that did not end. With no account connected and nothing
/// left over, it does not touch the keyring, so it shows no prompt.
///
/// When the keyring fails, the account stays as it was, connected or not, and
/// the next call tries again. But a disconnection that could be undone cannot
/// be any more, since that ends before its token is deleted. With no account
/// connected, the failure only means that the old token is still there.
pub async fn open<S>(library: &Library, secrets: &S) -> Result<Access, SyncError>
where
    S: SecretStore,
{
    delete_leftover(library, secrets).await?;
    let mut connected_now = library.call(|connection| connected(connection)).await?;
    loop {
        let Some(account) = connected_now else {
            return Ok(Access::NoAccount);
        };
        let stored = secrets.read(TOKEN).await?;
        // An answer that took long may be of the account of before: if it
        // changed, the keyring is read again.
        connected_now = library.call(|connection| connected(connection)).await?;
        if connected_now != Some(account) {
            continue;
        }
        let Some(stored) = stored else {
            return Ok(Access::TokenMissing);
        };
        if let Some(token) = token_of(account, &stored) {
            return Ok(Access::Token(token));
        }
        secrets.delete(TOKEN).await?;
        tracing::warn!("a token that was not of the connected account was deleted");
        return Ok(Access::TokenMissing);
    }
}

/// Deletes the token from the keyring, unless an account is connected: then
/// it is in use, and nothing happens.
///
/// For when the undo of [`disconnect`] is over: after it, [`undo_disconnect`]
/// does nothing. If the keyring fails, or the app is killed, [`open`] tries
/// again.
pub async fn discard_token<S>(library: &Library, secrets: &S) -> Result<(), SyncError>
where
    S: SecretStore,
{
    let in_use = library
        .call(|connection| {
            let in_use = connected(connection)?.is_some();
            if !in_use {
                INSTAPAPER_LINK.write(connection, &InstapaperLink::Leftover)?;
            }
            Ok(in_use)
        })
        .await?;
    if !in_use {
        secrets.delete(TOKEN).await?;
        library.call(|connection| nothing_left(connection)).await?;
    }
    Ok(())
}

/// Deletes the token that the link says was left in the keyring, if any.
async fn delete_leftover<S>(library: &Library, secrets: &S) -> Result<(), SyncError>
where
    S: SecretStore,
{
    let link = library
        .call(|connection| INSTAPAPER_LINK.read(connection))
        .await?;
    match link {
        InstapaperLink::Undoable { .. } | InstapaperLink::Leftover => {
            discard_token(library, secrets).await
        }
        InstapaperLink::Disconnected | InstapaperLink::Connected => Ok(()),
    }
}

/// Records that the keyring holds no token any more, unless an account was
/// connected meanwhile.
fn nothing_left(connection: &Connection) -> Result<(), LibraryError> {
    if INSTAPAPER_LINK.read(connection)? == InstapaperLink::Leftover {
        INSTAPAPER_LINK.write(connection, &InstapaperLink::Disconnected)?;
    }
    Ok(())
}

/// The token as the keyring keeps it: the id of its account, a colon and the
/// token itself.
fn entry(account: UserId, token: &Secret) -> Secret {
    let account = account.0.to_string();
    let token = token.expose();
    // As long as it needs to be: a text that grows leaves copies behind.
    let mut entry = String::with_capacity(account.len() + 1 + token.len());
    entry.push_str(&account);
    entry.push(':');
    entry.push_str(token);
    Secret::new(entry)
}

/// The token in an [`entry`], if it is of `account`.
fn token_of(account: UserId, entry: &Secret) -> Option<Secret> {
    let (id, token) = entry.expose().split_once(':')?;
    (id == account.0.to_string()).then(|| Secret::new(token))
}

// --- Connecting -------------------------------------------------------------

/// What came of a connection, when nothing failed.
pub enum Outcome<A> {
    /// The account is connected and the switch is on. The client has the
    /// token that was checked.
    Connected(A),
    /// The token is of another account than the one whose articles are in the
    /// library, and they, or changes not sent yet, would be lost. Nothing left
    /// the library. Dropping the question is the
    /// Cancel of the alert.
    ///
    /// The caller runs [`open`] after it. When the library changed while the
    /// keyring had its prompt open, the new token had already taken the place
    /// of the old one: an account that is still connected then has none
    /// ([`Access::TokenMissing`]).
    OtherAccount(OtherAccount),
}

/// Without the client, which has the token.
impl<A> fmt::Debug for Outcome<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connected(_) => f.debug_tuple("Connected").finish_non_exhaustive(),
            Self::OtherAccount(question) => f.debug_tuple("OtherAccount").field(question).finish(),
        }
    }
}

/// The question of a change of account, for [`replace_account`]: what would
/// leave the library. It holds the new token, already checked.
#[derive(Clone, PartialEq, Eq)]
pub struct OtherAccount {
    token: Secret,
    change: Change,
}

impl OtherAccount {
    /// The name of the account whose articles would leave, when it is known.
    pub fn username(&self) -> Option<&str> {
        self.change.username.as_deref()
    }

    /// How many articles would leave the library.
    pub fn articles(&self) -> u64 {
        self.change.articles
    }

    /// How many changes not sent yet would be lost.
    pub fn changes(&self) -> u64 {
        self.change.changes
    }
}

#[cfg(any(test, feature = "testing"))]
impl OtherAccount {
    /// A question made by hand, for the tests of what is said of it (the
    /// facade's `Question` must leave out the name and the token).
    pub(crate) fn made_for_a_test(
        token: &str,
        username: &str,
        articles: u64,
        changes: u64,
    ) -> Self {
        Self {
            token: Secret::new(token),
            change: Change {
                from: UserId(1),
                to: UserId(2),
                username: Some(username.to_owned()),
                articles,
                changes,
            },
        }
    }
}

/// The two numbers, without the token, the name and the ids.
impl fmt::Debug for OtherAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OtherAccount")
            .field("articles", &self.articles())
            .field("changes", &self.changes())
            .finish_non_exhaustive()
    }
}

/// What a change of account does to the library. Two equal ones are the same
/// question.
#[derive(Clone, PartialEq, Eq)]
struct Change {
    from: UserId,
    to: UserId,
    /// The name of `from`.
    username: Option<String>,
    articles: u64,
    changes: u64,
}

impl Change {
    /// Whether the user has to be asked: something would be lost, and it is
    /// not what they agreed to.
    fn is_question(&self, agreed: Option<&Change>) -> bool {
        (self.articles > 0 || self.changes > 0) && Some(self) != agreed
    }
}

/// Connects the account of `token`, which Instapaper checks first.
///
/// The same account as before resumes where it stopped: its articles, its
/// queue and the `since` of the next pull stay. Another one takes its place
/// only with the answer of the user, by [`replace_account`]; but when there is
/// nothing to lose, no article and no change, it does so here, with no
/// question. A disconnection that could still be undone ends here, whatever
/// comes of the connection.
///
/// The sync cycle stops first, as the module says.
///
/// Fails, with no account connected that was not before, with:
///
/// - [`SyncError::InvalidToken`] when Instapaper refuses the token, or when
///   it cannot even be sent, as with a line break in it.
/// - [`SyncError::Api`] when Instapaper does not answer, or fails.
/// - [`SyncError::Secret`] when the keyring does not take the token; or,
///   before anything is sent, when it does not let go of one that was left
///   there.
/// - [`SyncError::Library`] when the database fails.
///
/// After one of the last two the keyring may have the new token: the caller
/// runs [`open`], which deletes it unless the connected account can use it.
pub async fn connect<C, S>(
    library: &Library,
    secrets: &S,
    connector: &C,
    token: Secret,
) -> Result<Outcome<C::Api>, SyncError>
where
    C: ApiConnector,
    C::Api: AccountApi,
    S: SecretStore,
{
    attempt(library, secrets, connector, token, None).await
}

/// Connects the account of `question`, the answer of [`connect`] that the
/// user agreed to, in place of the previous one.
///
/// Everything that is the previous account's leaves the library in one
/// transaction: its articles, with their text and tags, its folders, its tags
/// and the whole queue. What is only in Lectern stays, and so does an article
/// never sent to Instapaper, as a local one.
///
/// The answer holds only for what was asked. Instapaper checks the token
/// again, so that no article leaves for an account that cannot connect; and
/// if the library no longer is as the question says, nothing leaves it and
/// there is a new [`Outcome::OtherAccount`] to ask. It fails as [`connect`]
/// does, and the same question can be used again.
///
/// The previous account, when it was still connected, may have lost its token
/// by then: if the library changed, or failed, while the keyring had its
/// prompt open. So the caller runs [`open`] after a new question and after an
/// error. The sync cycle stops first, as the module says.
pub async fn replace_account<C, S>(
    library: &Library,
    secrets: &S,
    connector: &C,
    question: &OtherAccount,
) -> Result<Outcome<C::Api>, SyncError>
where
    C: ApiConnector,
    C::Api: AccountApi,
    S: SecretStore,
{
    let OtherAccount { token, change } = question.clone();
    attempt(library, secrets, connector, token, Some(change)).await
}

/// Connects the account of `token`, if it is the one of the library or if the
/// user agreed to this very change.
async fn attempt<C, S>(
    library: &Library,
    secrets: &S,
    connector: &C,
    token: Secret,
    agreed: Option<Change>,
) -> Result<Outcome<C::Api>, SyncError>
where
    C: ApiConnector,
    C::Api: AccountApi,
    S: SecretStore,
{
    delete_leftover(library, secrets).await?;
    let api = connector.connect(token.clone()).map_err(refused)?;
    let user = api.me().await.map_err(refused)?;

    let account = user.id;
    let asked = agreed.clone();
    let question = library
        .call(move |connection| prepare(connection, account, asked.as_ref()))
        .await?;
    if let Some(change) = question {
        return Ok(Outcome::OtherAccount(OtherAccount { token, change }));
    }

    if let Err(error) = secrets.store(TOKEN, &entry(account, &token)).await {
        match error {
            // The keyring was not even open: there is nothing to delete.
            SecretError::Locked | SecretError::Denied | SecretError::Unavailable => {
                library.call(|connection| nothing_left(connection)).await?;
            }
            // The token may be there.
            SecretError::Failed => {}
        }
        return Err(error.into());
    }

    let question = library
        .call(move |connection| take(connection, &user, agreed.as_ref()))
        .await?;
    let Some(change) = question else {
        return Ok(Outcome::Connected(api));
    };
    // The library changed while the keyring waited for the user. Its account
    // is the one of before, so this deletes the new token.
    open(library, secrets).await?;
    Ok(Outcome::OtherAccount(OtherAccount { token, change }))
}

/// The error of a connection: whatever is wrong with the token itself is
/// [`SyncError::InvalidToken`].
fn refused(error: ApiError) -> SyncError {
    match error {
        // The connector is already set up by then: what it could not accept
        // is the token.
        ApiError::Unauthorized | ApiError::Setup => SyncError::InvalidToken,
        error => error.into(),
    }
}

/// Before the keyring gets the token of `account`: records that it may hold
/// one, or answers with the question to ask, with nothing written.
///
/// With an account connected there is nothing to record: the keyring is known
/// to hold a token, and its id says whose.
fn prepare(
    connection: &Connection,
    account: UserId,
    agreed: Option<&Change>,
) -> Result<Option<Change>, LibraryError> {
    let question = change_to(connection, account)?.filter(|change| change.is_question(agreed));
    if question.is_none() && connected(connection)?.is_none() {
        INSTAPAPER_LINK.write(connection, &InstapaperLink::Leftover)?;
    }
    Ok(question)
}

/// Once the keyring has the token of `user`: connects the account, in one
/// transaction, or answers with the question to ask, with nothing written.
fn take(
    connection: &mut Connection,
    user: &User,
    agreed: Option<&Change>,
) -> Result<Option<Change>, LibraryError> {
    let transaction = connection.transaction()?;
    if let Some(change) = change_to(&transaction, user.id)? {
        if change.is_question(agreed) {
            return Ok(Some(change));
        }
        remove_account(&transaction)?;
    }
    transaction.execute(
        "INSERT INTO sync_state (service, account_id) VALUES ('instapaper', ?1)
         ON CONFLICT (service) DO UPDATE
         SET account_id = excluded.account_id, paused_until = NULL",
        [user.id],
    )?;
    INSTAPAPER_USERNAME.write(&transaction, &Some(user.username.clone()))?;
    INSTAPAPER_SYNC.write(&transaction, &true)?;
    INSTAPAPER_LINK.write(&transaction, &InstapaperLink::Connected)?;
    transaction.commit()?;
    Ok(None)
}

/// What connecting `account` takes out of the library: `None` when it is the
/// account the library has, or when it has none.
fn change_to(connection: &Connection, to: UserId) -> Result<Option<Change>, LibraryError> {
    let Some(from) = account(connection)?.filter(|from| *from != to) else {
        return Ok(None);
    };
    Ok(Some(Change {
        from,
        to,
        username: INSTAPAPER_USERNAME.read(connection)?,
        articles: items::count_on_instapaper(connection)?,
        // What the old account would have got, but for what stays here: what
        // was done to an article that has no bookmark (it stays as it is), the
        // folders and the tags that were never created there (they stay, only
        // in Lectern), and the save of an article that was deleted after it
        // left, which its delete tells.
        changes: count(
            connection,
            "SELECT count(*) FROM outbox LEFT JOIN items ON items.id = outbox.item_id
             WHERE outbox.action NOT IN ('create_folder', 'create_tag')
               AND (items.remote_id IS NOT NULL
                    OR (items.id IS NULL AND outbox.action NOT IN ('save', 'upload')))",
        )?,
    }))
}

/// Takes the previous account out of the library (DEC-053).
fn remove_account(transaction: &Transaction<'_>) -> Result<(), LibraryError> {
    // All of the queue is that account's, the folders and the tags too: the
    // new one must get none of it.
    transaction.execute("DELETE FROM outbox", [])?;
    // First the items: the tags and the folders that only they used go too.
    items::detach_all(transaction)?;
    tags::detach_all(transaction)?;
    folders::detach_all(transaction)?;
    request_complete_pull(transaction)?;
    transaction.execute(
        "UPDATE sync_state SET pulled_at = NULL, known_at = NULL WHERE service = 'instapaper'",
        [],
    )?;
    Ok(())
}

/// Until when a 429 asked Lectern to leave Instapaper alone, if it still does.
/// A time further ahead than the longest wait is of a clock that was ahead and
/// was corrected, and does not count; the next 429 writes it again.
pub(super) fn paused_until(
    connection: &Connection,
    now: i64,
    longest: i64,
) -> Result<Option<i64>, LibraryError> {
    let until: Option<i64> = connection
        .query_row(
            "SELECT paused_until FROM sync_state WHERE service = 'instapaper'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(until.filter(|until| *until > now && *until <= now.saturating_add(longest)))
}

/// Writes the time that a 429 asks Lectern to wait until. It belongs to the
/// account: connecting or disconnecting clears it.
pub(super) fn pause_until(connection: &Connection, until: i64) -> Result<(), LibraryError> {
    connection.execute(
        "UPDATE sync_state SET paused_until = ?1 WHERE service = 'instapaper'",
        [until],
    )?;
    Ok(())
}

/// How far ahead of now a pause may be, in seconds: a day, as the push has it.
/// A time further ahead is of a clock that was ahead and was corrected.
const LONGEST_PAUSE: i64 = 24 * 60 * 60;

/// Until when a 429 asked Lectern to leave Instapaper alone, if it still does
/// at `now`. The 429 of the push, of the pull and of the prefetch write it, so
/// that a cycle that starts before it is over sends no request to Instapaper at
/// all: the scheduler asks it before it pulls or asks for a text.
pub async fn rate_limited_until(
    library: &Library,
    now: Timestamp,
) -> Result<Option<Timestamp>, LibraryError> {
    library
        .call(move |connection| {
            let until = paused_until(connection, now.as_second(), LONGEST_PAUSE)?;
            Ok(until.and_then(|until| Timestamp::from_second(until).ok()))
        })
        .await
}

/// Leaves Instapaper alone until `until`, because the pull or the prefetch had
/// a 429 (the push writes its own). It never shortens a pause that stands, and
/// never goes further than a day from `now`. The account owns it, as with the
/// push's: connecting, replacing or disconnecting clears it.
pub async fn rate_limit(
    library: &Library,
    until: Timestamp,
    now: Timestamp,
) -> Result<(), LibraryError> {
    library
        .call(move |connection| {
            let now = now.as_second();
            let wanted = until.as_second().min(now.saturating_add(LONGEST_PAUSE));
            let standing = paused_until(connection, now, LONGEST_PAUSE)?;
            if wanted > now && standing.is_none_or(|standing| standing < wanted) {
                pause_until(connection, wanted)?;
            }
            Ok(())
        })
        .await
}

/// Makes the next pull a complete one, in the transaction of whatever asks for
/// it: another account, a list that the server got wrong, or an action that it
/// refused. The time of the last sync stays, and so does the time of the last
/// proof for the undo of a save (`known_at`): what the library had of the
/// account is still there, and the next whole pull that is read to its end
/// writes it again. What was missing from the last pull says nothing of the
/// next one, and goes.
pub fn request_complete_pull(connection: &Connection) -> Result<(), LibraryError> {
    connection.execute(
        "UPDATE sync_state SET since = NULL, missing = NULL, missing_at = NULL
         WHERE service = 'instapaper'",
        [],
    )?;
    Ok(())
}

// --- Disconnecting ----------------------------------------------------------

/// Disconnects the account, at once and without the keyring. The articles and
/// the queue stay, for when the same account comes back, and the switch goes
/// off.
///
/// The token stays in the keyring, so that [`undo_disconnect`] can bring the
/// account back, until [`discard_token`], the next connection or the next
/// [`open`]. The sync cycle stops first, as the module says. Fails with
/// [`SyncError::NotConnected`] when there is no account.
pub async fn disconnect(library: &Library) -> Result<(), SyncError> {
    while_connected(library, |transaction| {
        let sync = INSTAPAPER_SYNC.read(transaction)?;
        transaction.execute(
            "UPDATE sync_state SET paused_until = NULL WHERE service = 'instapaper'",
            [],
        )?;
        INSTAPAPER_LINK.write(transaction, &InstapaperLink::Undoable { sync })?;
        INSTAPAPER_SYNC.write(transaction, &false)
    })
    .await
}

/// Undoes [`disconnect`]: the account is connected again, with the switch
/// where it was. The answer is that of [`open`], to build the client with.
///
/// Nothing changes when an account is connected already, as after a first undo
/// whose keyring failed: the answer is that of [`open`] then too. Fails with
/// [`SyncError::NotConnected`] when no account is connected and there is
/// nothing to undo any more. When the keyring fails, the account is connected
/// all the same.
pub async fn undo_disconnect<S>(library: &Library, secrets: &S) -> Result<Access, SyncError>
where
    S: SecretStore,
{
    let account = library
        .call(|connection| {
            let transaction = connection.transaction()?;
            if let InstapaperLink::Undoable { sync } = INSTAPAPER_LINK.read(&transaction)? {
                INSTAPAPER_LINK.write(&transaction, &InstapaperLink::Connected)?;
                INSTAPAPER_SYNC.write(&transaction, &sync)?;
            }
            let account = connected(&transaction)?;
            transaction.commit()?;
            Ok(account)
        })
        .await?;
    if account.is_none() {
        return Err(SyncError::NotConnected);
    }
    open(library, secrets).await
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::future::{ready, Future};
    use std::io;
    use std::pin::pin;
    use std::sync::Mutex;
    use std::time::Duration;

    use rusqlite::types::Value;
    use tokio::sync::Notify;
    use tokio::time::timeout;

    use super::*;
    use crate::instapaper::fake::{Endpoint, FakeInstapaper};
    use crate::net::RequestFailure;
    use crate::secrets::MemorySecretStore;
    use crate::testing::LogCapture;

    type TestResult<T = ()> = Result<T, Box<dyn Error>>;

    // --- The keyring of the tests --------------------------------------------

    /// What the keyring does with one call.
    #[derive(Debug, Clone, Copy)]
    enum Fault {
        /// Fails, and does nothing.
        Refuse(SecretError),
        /// Does it, and fails.
        Lose(SecretError),
        /// Waits for [`Keyring::go_on`], then does it: the prompt is open.
        WaitBefore,
        /// Does it, then waits.
        WaitAfter,
    }

    /// A [`MemorySecretStore`] that fails or waits when a test says so, and
    /// writes down its calls.
    #[derive(Default)]
    struct Keyring {
        secrets: MemorySecretStore,
        fault: Mutex<Option<(&'static str, Fault)>>,
        calls: Mutex<Vec<&'static str>>,
        waiting: Notify,
        go: Notify,
    }

    impl Keyring {
        /// The next call to `name` has this fault.
        fn fault(&self, name: &'static str, fault: Fault) {
            *self.fault.lock().unwrap() = Some((name, fault));
        }

        /// Waits until a call waits, and fails when none comes.
        async fn asked(&self) {
            let asked = timeout(Duration::from_secs(20), self.waiting.notified());
            asked.await.expect("the keyring was not asked");
        }

        /// Lets a call that waits go on.
        fn go_on(&self) {
            self.go.notify_one();
        }

        /// The calls since the last time.
        fn calls(&self) -> Vec<&'static str> {
            std::mem::take(&mut *self.calls.lock().unwrap())
        }

        /// What it holds, without a call.
        async fn stored(&self) -> Option<String> {
            let stored = self.secrets.read(TOKEN).await.unwrap();
            stored.map(|secret| secret.expose().to_owned())
        }

        /// Puts `value` in it, without a call.
        async fn put(&self, value: &str) {
            self.secrets
                .store(TOKEN, &Secret::new(value))
                .await
                .unwrap();
        }

        async fn run<T, F>(
            &self,
            name: &'static str,
            act: impl FnOnce() -> F,
        ) -> Result<T, SecretError>
        where
            F: Future<Output = Result<T, SecretError>>,
        {
            self.calls.lock().unwrap().push(name);
            let fault = self
                .fault
                .lock()
                .unwrap()
                .take_if(|(call, _)| *call == name);
            match fault.map(|(_, fault)| fault) {
                None => act().await,
                Some(Fault::Refuse(error)) => Err(error),
                Some(Fault::Lose(error)) => act().await.and(Err(error)),
                Some(Fault::WaitBefore) => {
                    self.wait().await;
                    act().await
                }
                Some(Fault::WaitAfter) => {
                    let answer = act().await;
                    self.wait().await;
                    answer
                }
            }
        }

        async fn wait(&self) {
            self.waiting.notify_one();
            self.go.notified().await;
        }
    }

    impl SecretStore for Keyring {
        async fn store(&self, key: SecretKey, secret: &Secret) -> Result<(), SecretError> {
            self.run("store", || self.secrets.store(key, secret)).await
        }

        async fn read(&self, key: SecretKey) -> Result<Option<Secret>, SecretError> {
            self.run("read", || self.secrets.read(key)).await
        }

        async fn delete(&self, key: SecretKey) -> Result<(), SecretError> {
            self.run("delete", || self.secrets.delete(key)).await
        }
    }

    // --- The app of the tests ------------------------------------------------

    /// The token of the first account of the fake, as the keyring keeps it.
    const ENTRY: &str = "42:fake-instapaper-token-0123456789";

    /// Another token of the same account, as if it was generated again.
    const NEW_TOKEN: &str = "fake-new-token";
    const NEW_ENTRY: &str = "42:fake-new-token";

    /// The token of another account, and the account.
    const OTHER_TOKEN: &str = "fake-token-of-the-other";
    const OTHER_ENTRY: &str = "977:fake-token-of-the-other";
    const OTHER_ID: UserId = UserId(977);
    const OTHER_NAME: &str = "helena@example.org";

    /// The library, the keyring and Instapaper.
    struct App {
        library: Library,
        keyring: Keyring,
        server: FakeInstapaper,
        /// A client of the other account.
        other: FakeInstapaper,
    }

    impl App {
        /// With no account, and an empty library.
        async fn new() -> TestResult<Self> {
            let server = FakeInstapaper::new();
            server.accept_token(Secret::new(NEW_TOKEN));
            let other = User {
                id: OTHER_ID,
                username: OTHER_NAME.to_owned(),
                premium: true,
            };
            Ok(Self {
                library: Library::open_in_memory().await?,
                keyring: Keyring::default(),
                other: server.add_account(other, Secret::new(OTHER_TOKEN)),
                server,
            })
        }

        /// With the first account connected, its articles and a queue.
        async fn connected() -> TestResult<Self> {
            let app = Self::new().await?;
            app.connect(FakeInstapaper::TOKEN).await?;
            app.change(LIBRARY).await?;
            app.keyring.calls();
            Ok(app)
        }

        /// The same, with the account disconnected and its token deleted.
        async fn disconnected() -> TestResult<Self> {
            let app = Self::connected().await?;
            disconnect(&app.library).await?;
            discard_token(&app.library, &app.keyring).await?;
            app.keyring.calls();
            Ok(app)
        }

        async fn connect(&self, token: &str) -> Result<Outcome<FakeInstapaper>, SyncError> {
            let connector = self.server.connector();
            connect(&self.library, &self.keyring, &connector, Secret::new(token)).await
        }

        /// The question of the other account.
        async fn ask(&self) -> TestResult<OtherAccount> {
            match self.connect(OTHER_TOKEN).await? {
                Outcome::OtherAccount(question) => Ok(question),
                Outcome::Connected(_) => Err("another account was not asked about".into()),
            }
        }

        /// "Remove and Connect".
        async fn replace(
            &self,
            question: &OtherAccount,
        ) -> Result<Outcome<FakeInstapaper>, SyncError> {
            let connector = self.server.connector();
            replace_account(&self.library, &self.keyring, &connector, question).await
        }

        /// Changes the library with `sql`, as another part of the app does.
        async fn change(&self, sql: &'static str) -> Result<(), LibraryError> {
            self.library
                .call(move |connection| Ok(connection.execute_batch(sql)?))
                .await
        }

        /// The app starts again.
        async fn open(&self) -> Result<Access, SyncError> {
            open(&self.library, &self.keyring).await
        }

        async fn discard_token(&self) -> Result<(), SyncError> {
            discard_token(&self.library, &self.keyring).await
        }

        async fn undo(&self) -> Result<Access, SyncError> {
            undo_disconnect(&self.library, &self.keyring).await
        }

        async fn status(&self) -> Result<Status, LibraryError> {
            self.library.call(|connection| status(connection)).await
        }

        /// The stored position of the switch, whatever the account.
        async fn switch(&self) -> Result<bool, LibraryError> {
            self.library
                .call(|connection| INSTAPAPER_SYNC.read(connection))
                .await
        }

        async fn link(&self) -> Result<InstapaperLink, LibraryError> {
            self.library
                .call(|connection| INSTAPAPER_LINK.read(connection))
                .await
        }

        /// Every row of the library, the settings left out.
        async fn rows(&self) -> Result<Vec<Vec<Vec<Value>>>, LibraryError> {
            self.library
                .call(|connection| {
                    TABLES
                        .iter()
                        .map(|table| {
                            rows(connection, &format!("SELECT * FROM {table} ORDER BY 1, 2"))
                        })
                        .collect()
                })
                .await
        }

        /// Every row of the library, the settings too.
        async fn everything(&self) -> Result<Vec<Vec<Vec<Value>>>, LibraryError> {
            let mut everything = self.rows().await?;
            everything.push(
                self.library
                    .call(|connection| rows(connection, "SELECT * FROM settings ORDER BY key"))
                    .await?,
            );
            Ok(everything)
        }

        /// Runs `work` until the keyring waits, and drops it there, as when
        /// the app is killed.
        async fn cut<T>(&self, work: impl Future<Output = T>) {
            tokio::select! {
                biased;
                _ = work => panic!("it ended before the keyring waited"),
                () = self.keyring.asked() => {}
            }
        }
    }

    const TABLES: [&str; 7] = [
        "folders",
        "tags",
        "items",
        "item_tags",
        "content",
        "outbox",
        "sync_state",
    ];

    /// The library of the first account, and what is only in Lectern.
    ///
    /// Articles 1 and 2 are on Instapaper; 3 and 4 were never sent; 5 and 6
    /// are only in Lectern. Of the seven changes that wait, three are of the
    /// articles never sent, and one only creates a folder: three are lost.
    const LIBRARY: &str = "
        INSERT INTO folders (id, residence, remote_id, title, position) VALUES
            (1, 'instapaper', 71, 'Someday', 1),
            (2, 'instapaper', 72, 'Work', 2),
            (3, 'instapaper', NULL, 'Never sent', 3),
            (4, 'local', NULL, 'Only here', 4);
        INSERT INTO tags (id, remote_id, name) VALUES
            (1, 81, 'rust'), (2, 82, 'gnome'), (3, NULL, 'wood'), (4, NULL, 'new'), (5, 83, 'old');
        INSERT INTO items
            (id, origin, residence, remote_id, url, title, folder_id, archived, liked, saved_at)
        VALUES
            (1, 'instapaper', 'instapaper', 501, 'https://example.org/1', 'One', 1, 0, 1, 10),
            (2, 'url', 'instapaper', 502, 'https://example.org/2', 'Two', 2, 1, 0, 20),
            (3, 'url', 'instapaper', NULL, 'https://example.org/3', 'Three', 2, 0, 1, 30),
            (4, 'url', 'instapaper', NULL, 'https://example.org/4', 'Four', NULL, 1, 0, 40),
            (5, 'url', 'local', NULL, 'https://example.org/5', 'Five', 4, 0, 0, 50),
            (6, 'document', 'local', NULL, NULL, 'Six', NULL, 0, 0, 60);
        INSERT INTO item_tags (item_id, tag_id) VALUES (1, 1), (1, 2), (1, 4), (2, 1), (3, 2), (5, 3);
        INSERT INTO content (item_id, state, markdown, plain_text, source, fetched_at) VALUES
            (1, 'ready', 'One', 'One', 'instapaper', 11),
            (3, 'ready', 'Three', 'Three', 'local', 31),
            (6, 'ready', 'Six', 'Six', 'local', 61);
        INSERT INTO outbox (id, item_id, remote_id, action, created_at) VALUES
            (1, 1, 501, 'archive', 100),
            (2, 3, NULL, 'save', 101),
            (3, NULL, 509, 'delete', 102),
            (4, 3, NULL, 'like', 103),
            (5, NULL, NULL, 'create_folder', 104),
            (6, NULL, NULL, 'rename_tag', 105),
            (7, 4, NULL, 'save', 106);
        INSERT INTO settings (key, value) VALUES ('sync.interval', '\"1d\"');
        UPDATE sync_state SET since = 1000, pulled_at = 1060, known_at = 1060, missing = 2;";

    /// Every row that `query` returns, with every column.
    fn rows(connection: &Connection, query: &str) -> Result<Vec<Vec<Value>>, LibraryError> {
        let mut statement = connection.prepare(query)?;
        let columns = statement.column_count();
        let rows = statement.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The first account as the screens see it, with [`LIBRARY`].
    fn connected_status(sync: bool) -> Status {
        Status::Connected {
            username: Some("reader@example.com".to_owned()),
            sync,
            last_sync: Timestamp::from_second(1060).ok(),
        }
    }

    fn disconnected_status() -> Status {
        Status::Disconnected {
            username: Some("reader@example.com".to_owned()),
            waiting: 7,
        }
    }

    /// Every way Instapaper may fail that is not a refused token.
    fn api_errors() -> [ApiError; 10] {
        [
            ApiError::Network(RequestFailure::Dns),
            ApiError::Network(RequestFailure::Connect(Some(
                io::ErrorKind::ConnectionRefused,
            ))),
            ApiError::Server {
                status: 503,
                retry_after: Some(Duration::from_secs(5)),
            },
            ApiError::RateLimited { retry_after: None },
            ApiError::BadRequest {
                message: "no".to_owned(),
            },
            ApiError::QuotaExhausted,
            ApiError::Forbidden {
                message: "suspended".to_owned(),
            },
            ApiError::NotFound,
            ApiError::UnexpectedStatus { status: 418 },
            ApiError::InvalidResponse,
        ]
    }

    const SECRET_ERRORS: [SecretError; 4] = [
        SecretError::Locked,
        SecretError::Denied,
        SecretError::Unavailable,
        SecretError::Failed,
    ];

    // --- Connecting ----------------------------------------------------------

    #[tokio::test]
    async fn a_good_token_connects_the_account() -> TestResult {
        let app = App::new().await?;
        assert_eq!(app.status().await?, Status::NoAccount);

        let Outcome::Connected(client) = app.connect(FakeInstapaper::TOKEN).await? else {
            return Err("no question to ask".into());
        };

        assert_eq!(app.keyring.stored().await.as_deref(), Some(ENTRY));
        assert_eq!(
            app.status().await?,
            Status::Connected {
                username: Some("reader@example.com".to_owned()),
                sync: true,
                last_sync: None,
            }
        );
        let state = app
            .library
            .call(|connection| rows(connection, "SELECT * FROM sync_state"))
            .await?;
        assert_eq!(
            state,
            [[
                Value::Text("instapaper".to_owned()),
                Value::Integer(42),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
            ]]
        );
        // The client is the one that was checked, with the token.
        assert_eq!(
            app.server.connections(),
            [Secret::new(FakeInstapaper::TOKEN)]
        );
        assert_eq!(client.me().await?.id, UserId(42));
        // And the app opens with the same token.
        let token = Secret::new(FakeInstapaper::TOKEN);
        assert_eq!(app.open().await?, Access::Token(token));
        Ok(())
    }

    /// With no account, with one connected, and with the copies of one.
    async fn every_start() -> TestResult<[App; 3]> {
        Ok([
            App::new().await?,
            App::connected().await?,
            App::disconnected().await?,
        ])
    }

    #[tokio::test]
    async fn a_refused_token_stores_nothing() -> TestResult {
        for app in every_start().await? {
            let (before, stored) = (app.everything().await?, app.keyring.stored().await);
            let error = app.connect("fake-unknown-token").await.unwrap_err();
            assert_eq!(error, SyncError::InvalidToken);

            // One that the client cannot even send.
            app.server.fail_next_connect();
            let error = app.connect(NEW_TOKEN).await.unwrap_err();
            assert_eq!(error, SyncError::InvalidToken);

            assert_eq!(app.everything().await?, before);
            assert_eq!(app.keyring.stored().await, stored);
            assert!(app.keyring.calls().is_empty());
        }
        Ok(())
    }

    #[tokio::test]
    async fn instapaper_out_of_reach_stores_nothing() -> TestResult {
        for app in every_start().await? {
            let (before, stored) = (app.everything().await?, app.keyring.stored().await);
            for error in api_errors() {
                app.server.fail_next_on(Endpoint::Me, error.clone());
                let failed = app.connect(NEW_TOKEN).await.unwrap_err();
                assert_eq!(failed, SyncError::Api(error));
            }
            assert_eq!(app.everything().await?, before);
            assert_eq!(app.keyring.stored().await, stored);
            assert!(app.keyring.calls().is_empty());
            assert_eq!(app.server.unused_steps(), 0);
        }
        Ok(())
    }

    /// The dialog closes while Instapaper has not answered.
    #[tokio::test]
    async fn a_late_answer_is_ignored() -> TestResult {
        for app in every_start().await? {
            let (before, stored) = (app.everything().await?, app.keyring.stored().await);
            let mut answer = app.server.hold_next(Endpoint::Me);
            tokio::select! {
                biased;
                _ = app.connect(NEW_TOKEN) => panic!("the answer is held"),
                () = answer.arrived() => {}
            }
            answer.release();
            assert_eq!(app.everything().await?, before);
            assert_eq!(app.keyring.stored().await, stored);
            assert!(app.keyring.calls().is_empty());
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_keyring_that_refuses_the_token_leaves_all_as_it_was() -> TestResult {
        for app in every_start().await? {
            let (before, stored) = (app.everything().await?, app.keyring.stored().await);
            let opens_with = app.open().await?;
            app.keyring.calls();
            for error in [
                SecretError::Locked,
                SecretError::Denied,
                SecretError::Unavailable,
            ] {
                app.keyring.fault("store", Fault::Refuse(error));
                let failed = app.connect(NEW_TOKEN).await.unwrap_err();
                assert_eq!(failed, SyncError::Secret(error));
                assert_eq!(app.keyring.calls(), ["store"]);
                assert_eq!(app.rows().await?, before[..7]);
                assert_eq!(app.keyring.stored().await, stored);
                // The next start has nothing to delete, so it shows no prompt.
                assert_eq!(app.open().await?, opens_with);
                assert!(!app.keyring.calls().contains(&"delete"));
            }
        }
        Ok(())
    }

    /// A keyring that failed may have the token all the same.
    #[tokio::test]
    async fn after_a_keyring_that_failed_the_next_start_leaves_no_token() -> TestResult {
        for fault in [
            Fault::Refuse(SecretError::Failed),
            Fault::Lose(SecretError::Failed),
        ] {
            for app in [App::new().await?, App::disconnected().await?] {
                let (before, status) = (app.rows().await?, app.status().await?);
                app.keyring.fault("store", fault);
                let failed = app.connect(NEW_TOKEN).await.unwrap_err();
                assert_eq!(failed, SyncError::Secret(SecretError::Failed));
                assert_eq!(app.status().await?, status, "{fault:?}");

                assert_eq!(app.open().await?, Access::NoAccount);
                assert_eq!(app.keyring.stored().await, None, "{fault:?}");
                assert_eq!(app.link().await?, InstapaperLink::Disconnected);
                assert_eq!(app.rows().await?, before);
            }
        }
        Ok(())
    }

    // --- The same account again ----------------------------------------------

    #[tokio::test]
    async fn the_same_account_resumes_where_it_stopped() -> TestResult {
        for token in [FakeInstapaper::TOKEN, NEW_TOKEN] {
            let app = App::disconnected().await?;
            let before = app.rows().await?;
            assert_eq!(app.status().await?, disconnected_status());

            let outcome = app.connect(token).await?;
            assert!(matches!(outcome, Outcome::Connected(_)), "{outcome:?}");

            // Nothing doubles, `since` stays, with what was missing from it, and
            // the queue is whole.
            assert_eq!(app.rows().await?, before);
            assert_eq!(
                text(&app, SETTINGS).await?,
                r#"instapaper.link|"connected" instapaper.sync|true instapaper.username|"reader@example.com" sync.interval|"1d""#
            );
            assert_eq!(app.status().await?, connected_status(true));
            assert_eq!(app.open().await?, Access::Token(Secret::new(token)));
        }
        Ok(())
    }

    /// "Connect Again", when the token of the account stopped working.
    #[tokio::test]
    async fn a_connected_account_takes_a_new_token() -> TestResult {
        let app = App::connected().await?;
        set_sync(&app.library, false).await?;
        app.server.revoke_token(&Secret::new(FakeInstapaper::TOKEN));
        let before = app.rows().await?;

        let outcome = app.connect(NEW_TOKEN).await?;
        assert!(matches!(outcome, Outcome::Connected(_)), "{outcome:?}");

        assert_eq!(app.rows().await?, before);
        // The switch turns on whenever an account connects.
        assert_eq!(app.status().await?, connected_status(true));
        assert_eq!(app.keyring.stored().await.as_deref(), Some(NEW_ENTRY));
        assert_eq!(app.keyring.calls(), ["store"]);
        Ok(())
    }

    #[tokio::test]
    async fn the_account_is_known_by_its_id_not_by_its_name() -> TestResult {
        let app = App::disconnected().await?;
        let before = app.rows().await?;
        let renamed = User {
            username: "new-name@example.com".to_owned(),
            ..app.server.user()
        };
        app.server.set_user(renamed.clone());

        let outcome = app.connect(FakeInstapaper::TOKEN).await?;
        assert!(matches!(outcome, Outcome::Connected(_)), "{outcome:?}");

        assert_eq!(app.rows().await?, before);
        assert_eq!(
            app.status().await?,
            Status::Connected {
                username: Some(renamed.username),
                sync: true,
                last_sync: Timestamp::from_second(1060).ok(),
            }
        );
        Ok(())
    }

    // --- Disconnecting -------------------------------------------------------

    #[tokio::test]
    async fn disconnecting_keeps_the_articles_and_the_queue() -> TestResult {
        let app = App::connected().await?;
        let before = app.rows().await?;
        disconnect(&app.library).await?;

        // At once, without the keyring.
        assert!(app.keyring.calls().is_empty());
        assert_eq!(app.rows().await?, before);
        assert_eq!(app.status().await?, disconnected_status());
        assert_eq!(app.link().await?, InstapaperLink::Undoable { sync: true });
        assert!(!app.switch().await?);

        app.discard_token().await?;
        assert_eq!(app.keyring.stored().await, None);
        assert_eq!(app.rows().await?, before);
        assert_eq!(app.status().await?, disconnected_status());
        assert_eq!(app.link().await?, InstapaperLink::Disconnected);
        assert!(!app.switch().await?);

        // The next start has nothing left to do.
        app.keyring.calls();
        assert_eq!(app.open().await?, Access::NoAccount);
        assert!(app.keyring.calls().is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn undo_brings_back_the_account_and_the_switch() -> TestResult {
        for sync in [true, false] {
            let app = App::connected().await?;
            set_sync(&app.library, sync).await?;
            let before = app.everything().await?;
            disconnect(&app.library).await?;

            // The second time, the account is connected already.
            let token = Secret::new(FakeInstapaper::TOKEN);
            for _ in 0..2 {
                assert_eq!(app.undo().await?, Access::Token(token.clone()));
                assert_eq!(app.everything().await?, before);
                assert_eq!(app.status().await?, connected_status(sync));
                assert_eq!(app.keyring.stored().await.as_deref(), Some(ENTRY));
            }
        }
        Ok(())
    }

    /// The toast closes late, or the prompt of the keyring is refused.
    #[tokio::test]
    async fn after_the_token_is_discarded_there_is_no_undo() -> TestResult {
        for fault in [
            None,
            Some(Fault::Refuse(SecretError::Denied)),
            Some(Fault::Lose(SecretError::Failed)),
        ] {
            let app = App::connected().await?;
            disconnect(&app.library).await?;
            if let Some(fault) = fault {
                app.keyring.fault("delete", fault);
                assert!(app.discard_token().await.is_err());
                assert_eq!(app.link().await?, InstapaperLink::Leftover);
            } else {
                app.discard_token().await?;
            }
            assert_eq!(app.undo().await.unwrap_err(), SyncError::NotConnected);
            assert_eq!(app.status().await?, disconnected_status());

            // The next start deletes what is still there.
            assert_eq!(app.open().await?, Access::NoAccount);
            assert_eq!(app.keyring.stored().await, None);
            assert_eq!(app.link().await?, InstapaperLink::Disconnected);
        }
        Ok(())
    }

    /// Undo never brings back an account over another connection, nor over
    /// one that failed.
    #[tokio::test]
    async fn a_new_connection_ends_the_undo() -> TestResult {
        for token in [NEW_TOKEN, "fake-unknown-token"] {
            let app = App::connected().await?;
            disconnect(&app.library).await?;
            let connected = app.connect(token).await.is_ok();

            let (undone, status, stored) = if connected {
                let access = Access::Token(Secret::new(NEW_TOKEN));
                (Ok(access), connected_status(true), Some(NEW_ENTRY))
            } else {
                (Err(SyncError::NotConnected), disconnected_status(), None)
            };
            assert_eq!(app.undo().await, undone);
            assert_eq!(app.status().await?, status);
            assert_eq!(app.keyring.stored().await.as_deref(), stored);
        }
        Ok(())
    }

    /// The account is back even so, and a second try finds its token.
    #[tokio::test]
    async fn a_keyring_that_fails_does_not_stop_the_undo() -> TestResult {
        for error in SECRET_ERRORS {
            let app = App::connected().await?;
            let before = app.everything().await?;
            disconnect(&app.library).await?;
            app.keyring.fault("read", Fault::Refuse(error));
            assert_eq!(app.undo().await, Err(SyncError::Secret(error)));
            assert_eq!(app.everything().await?, before);

            let token = Secret::new(FakeInstapaper::TOKEN);
            assert_eq!(app.undo().await?, Access::Token(token));
        }
        Ok(())
    }

    /// The old token goes first: if the keyring does not let it go, it would
    /// not take the new one.
    #[tokio::test]
    async fn a_connection_waits_for_the_old_token_to_go() -> TestResult {
        let app = App::connected().await?;
        disconnect(&app.library).await?;
        app.server.clear_calls();
        app.keyring
            .fault("delete", Fault::Refuse(SecretError::Denied));
        let error = app.connect(NEW_TOKEN).await.unwrap_err();
        assert_eq!(error, SyncError::Secret(SecretError::Denied));
        assert!(app.server.calls().is_empty());
        assert_eq!(app.status().await?, disconnected_status());
        Ok(())
    }

    #[tokio::test]
    async fn the_token_of_a_connected_account_is_not_discarded() -> TestResult {
        let app = App::connected().await?;
        let before = app.everything().await?;
        app.discard_token().await?;
        assert!(app.keyring.calls().is_empty());
        assert_eq!(app.keyring.stored().await.as_deref(), Some(ENTRY));
        assert_eq!(app.everything().await?, before);
        Ok(())
    }

    /// `Disconnected` is also what a damaged setting reads as: it is no
    /// reason to skip a deletion that was asked for.
    #[tokio::test]
    async fn a_token_the_library_does_not_know_is_discarded_too() -> TestResult {
        let app = App::connected().await?;
        app.change("UPDATE settings SET value = '?' WHERE key = 'instapaper.link'")
            .await?;
        assert_eq!(app.link().await?, InstapaperLink::Disconnected);
        app.discard_token().await?;
        assert_eq!(app.keyring.stored().await, None);
        assert_eq!(app.link().await?, InstapaperLink::Disconnected);
        Ok(())
    }

    #[tokio::test]
    async fn without_an_account_there_is_nothing_to_disconnect_or_switch() -> TestResult {
        let undoable = App::connected().await?;
        disconnect(&undoable.library).await?;
        for app in [App::new().await?, App::disconnected().await?, undoable] {
            let before = app.everything().await?;
            let error = disconnect(&app.library).await.unwrap_err();
            assert_eq!(error, SyncError::NotConnected);
            for on in [true, false] {
                let error = set_sync(&app.library, on).await.unwrap_err();
                assert_eq!(error, SyncError::NotConnected);
            }
            assert_eq!(app.everything().await?, before);
        }
        Ok(())
    }

    // --- The switch ----------------------------------------------------------

    #[tokio::test]
    async fn the_switch_pauses_the_sync_and_keeps_the_account() -> TestResult {
        let app = App::connected().await?;
        let before = app.rows().await?;
        for on in [false, true] {
            set_sync(&app.library, on).await?;
            assert_eq!(app.status().await?, connected_status(on));
            let syncing = app
                .library
                .call(|connection| is_syncing(connection))
                .await?;
            assert_eq!(syncing, on);
            assert_eq!(app.rows().await?, before);
        }
        assert!(app.keyring.calls().is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn nothing_syncs_without_an_account_whatever_the_switch_says() -> TestResult {
        let undoable = App::connected().await?;
        disconnect(&undoable.library).await?;
        for app in [App::new().await?, App::disconnected().await?, undoable] {
            let syncing = app
                .library
                .call(|connection| {
                    let off = is_syncing(connection)?;
                    INSTAPAPER_SYNC.write(connection, &true)?;
                    Ok([off, is_syncing(connection)?])
                })
                .await?;
            assert_eq!(syncing, [false, false]);
        }
        Ok(())
    }

    // --- Opening, and what a crash leaves ------------------------------------

    #[tokio::test]
    async fn an_app_without_an_account_does_not_touch_the_keyring() -> TestResult {
        for app in [App::new().await?, App::disconnected().await?] {
            // Not even for a token that the library does not know of.
            app.keyring.put(ENTRY).await;
            let before = app.everything().await?;
            assert_eq!(app.open().await?, Access::NoAccount);
            assert!(app.keyring.calls().is_empty());
            assert_eq!(app.everything().await?, before);
        }
        Ok(())
    }

    #[tokio::test]
    async fn an_account_without_its_token_stays_and_asks_for_one() -> TestResult {
        let app = App::connected().await?;
        app.keyring.secrets.delete(TOKEN).await?;
        let before = app.everything().await?;

        assert_eq!(app.open().await?, Access::TokenMissing);
        assert_eq!(app.status().await?, connected_status(true));
        assert_eq!(app.everything().await?, before);

        let outcome = app.connect(NEW_TOKEN).await?;
        assert!(matches!(outcome, Outcome::Connected(_)), "{outcome:?}");
        assert_eq!(app.everything().await?, before);
        Ok(())
    }

    /// A library that came back from a backup, or a token that nobody can
    /// tell whose it is.
    #[tokio::test]
    async fn a_token_that_is_not_of_the_account_is_never_used() -> TestResult {
        for entry in [
            OTHER_ENTRY,
            "4:fake-token",
            "421:fake-token",
            "fake-token",
            "42",
            "",
        ] {
            let app = App::connected().await?;
            app.keyring.put(entry).await;
            let before = app.everything().await?;
            assert_eq!(app.open().await?, Access::TokenMissing, "{entry}");
            assert_eq!(app.keyring.stored().await, None, "{entry}");
            assert_eq!(app.everything().await?, before, "{entry}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_wrong_token_that_cannot_be_deleted_is_not_used_either() -> TestResult {
        for error in SECRET_ERRORS {
            let app = App::connected().await?;
            app.keyring.put(OTHER_ENTRY).await;
            let before = app.everything().await?;
            app.keyring.fault("delete", Fault::Refuse(error));
            assert_eq!(app.open().await, Err(SyncError::Secret(error)));
            assert_eq!(app.everything().await?, before);
            assert_eq!(app.keyring.stored().await.as_deref(), Some(OTHER_ENTRY));

            assert_eq!(app.open().await?, Access::TokenMissing);
            assert_eq!(app.keyring.stored().await, None);
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_token_may_have_a_colon() -> TestResult {
        let app = App::new().await?;
        app.server.accept_token(Secret::new("fake:token:"));
        app.connect("fake:token:").await?;
        let token = Secret::new("fake:token:");
        assert_eq!(app.open().await?, Access::Token(token));
        Ok(())
    }

    #[tokio::test]
    async fn a_keyring_that_fails_at_the_start_changes_nothing() -> TestResult {
        for error in SECRET_ERRORS {
            let app = App::connected().await?;
            let before = app.everything().await?;
            app.keyring.fault("read", Fault::Refuse(error));
            assert_eq!(app.open().await.unwrap_err(), SyncError::Secret(error));
            assert_eq!(app.everything().await?, before);

            let token = Secret::new(FakeInstapaper::TOKEN);
            assert_eq!(app.open().await?, Access::Token(token));
        }
        Ok(())
    }

    /// The crashes of a disconnection: after it was recorded, after the undo
    /// ended, and after the token was deleted.
    #[tokio::test]
    async fn a_disconnection_cut_short_ends_at_the_next_start() -> TestResult {
        for fault in [None, Some(Fault::WaitBefore), Some(Fault::WaitAfter)] {
            let app = App::connected().await?;
            let before = app.rows().await?;
            disconnect(&app.library).await?;
            if let Some(fault) = fault {
                app.keyring.fault("delete", fault);
                app.cut(app.discard_token()).await;
            }
            let left = !matches!(fault, Some(Fault::WaitAfter));
            assert_eq!(app.keyring.stored().await.is_some(), left, "{fault:?}");
            assert_eq!(app.status().await?, disconnected_status(), "{fault:?}");

            assert_eq!(app.open().await?, Access::NoAccount, "{fault:?}");
            assert_eq!(app.keyring.stored().await, None, "{fault:?}");
            assert_eq!(app.link().await?, InstapaperLink::Disconnected);
            assert_eq!(app.rows().await?, before, "{fault:?}");
            assert_eq!(app.status().await?, disconnected_status(), "{fault:?}");
        }
        Ok(())
    }

    /// The crashes of a connection with no account connected: before the
    /// token is stored, and before the library has the account.
    #[tokio::test]
    async fn a_connection_cut_short_leaves_no_token() -> TestResult {
        for fault in [Fault::WaitBefore, Fault::WaitAfter] {
            for app in [App::new().await?, App::disconnected().await?] {
                let (before, status) = (app.rows().await?, app.status().await?);
                app.keyring.fault("store", fault);
                app.cut(app.connect(NEW_TOKEN)).await;
                let left = matches!(fault, Fault::WaitAfter);
                assert_eq!(app.keyring.stored().await.is_some(), left, "{fault:?}");
                assert_eq!(app.status().await?, status, "{fault:?}");
                assert!(!app.switch().await?, "{fault:?}");

                assert_eq!(app.open().await?, Access::NoAccount, "{fault:?}");
                assert_eq!(app.keyring.stored().await, None, "{fault:?}");
                assert_eq!(app.link().await?, InstapaperLink::Disconnected);
                assert_eq!(app.rows().await?, before, "{fault:?}");
                assert_eq!(app.status().await?, status, "{fault:?}");
            }
        }
        Ok(())
    }

    /// The same, when the dialog closes and the app goes on: the next
    /// connection clears it too, whatever comes of it.
    #[tokio::test]
    async fn a_cancelled_connection_is_cleared_by_the_next_one() -> TestResult {
        let app = App::new().await?;
        app.keyring.fault("store", Fault::WaitAfter);
        app.cut(app.connect(NEW_TOKEN)).await;
        assert!(app.connect("fake-unknown-token").await.is_err());
        assert_eq!(app.keyring.stored().await, None);
        assert_eq!(app.link().await?, InstapaperLink::Disconnected);
        Ok(())
    }

    /// The dialog closes too late, with the library already on its way: the
    /// account is connected, and the app finds its token.
    #[tokio::test]
    async fn a_connection_cancelled_too_late_is_found_by_open() -> TestResult {
        let app = App::new().await?;
        app.keyring.fault("store", Fault::WaitAfter);
        let (free, busy) = std::sync::mpsc::channel::<()>();
        {
            let mut connecting = pin!(app.connect(NEW_TOKEN));
            tokio::select! {
                biased;
                _ = &mut connecting => panic!("the keyring waits"),
                () = app.keyring.asked() => {}
            }
            // The library is busy, so the change waits in its queue when the
            // future is dropped. Each of the two is polled once.
            let mut other_part = pin!(app.library.call(move |_| {
                let _ = busy.recv();
                Ok(())
            }));
            tokio::select! {
                biased;
                _ = &mut other_part => panic!("the library is busy"),
                () = ready(()) => {}
            }
            app.keyring.go_on();
            tokio::select! {
                biased;
                _ = &mut connecting => panic!("the library is busy"),
                () = ready(()) => {}
            }
        }
        free.send(())?;
        assert_eq!(app.open().await?, Access::Token(Secret::new(NEW_TOKEN)));
        Ok(())
    }

    /// The account stays connected, with the token it had or with the new
    /// one.
    #[tokio::test]
    async fn a_new_token_cut_short_keeps_the_account() -> TestResult {
        for (fault, token) in [
            (Fault::WaitBefore, FakeInstapaper::TOKEN),
            (Fault::WaitAfter, NEW_TOKEN),
        ] {
            let app = App::connected().await?;
            let before = app.everything().await?;
            app.keyring.fault("store", fault);
            app.cut(app.connect(NEW_TOKEN)).await;

            assert_eq!(app.open().await?, Access::Token(Secret::new(token)));
            assert_eq!(app.everything().await?, before, "{fault:?}");
        }
        Ok(())
    }

    /// While the user looks for the password of the keyring.
    #[tokio::test]
    async fn the_library_goes_on_while_the_keyring_waits() -> TestResult {
        for call in ["store", "delete", "read"] {
            let app = App::connected().await?;
            app.keyring.fault(call, Fault::WaitBefore);
            let work = async {
                match call {
                    "store" => drop(app.connect(NEW_TOKEN).await?),
                    "read" => drop(app.open().await?),
                    _ => {
                        disconnect(&app.library).await?;
                        app.discard_token().await?;
                    }
                }
                Ok::<_, SyncError>(())
            };
            let reader = async {
                app.keyring.asked().await;
                let status = app.status().await;
                app.keyring.go_on();
                status
            };
            let (worked, status) = tokio::join!(work, reader);
            worked?;
            let expected = if call == "delete" {
                disconnected_status()
            } else {
                connected_status(true)
            };
            assert_eq!(status?, expected, "{call}");
        }
        Ok(())
    }

    // --- Another account -----------------------------------------------------

    #[tokio::test]
    async fn another_account_is_a_question_and_nothing_is_written() -> TestResult {
        for app in [App::connected().await?, App::disconnected().await?] {
            let (before, stored) = (app.everything().await?, app.keyring.stored().await);
            let question = app.ask().await?;
            assert_eq!(question.username(), Some("reader@example.com"));
            assert_eq!(question.articles(), 2);
            // Of the seven that wait, three are of articles that stay, and one
            // creates a folder that stays.
            assert_eq!(question.changes(), 3);

            // Cancel.
            drop(question);
            assert_eq!(app.everything().await?, before);
            assert_eq!(app.keyring.stored().await, stored);
            assert!(app.keyring.calls().is_empty());
        }
        Ok(())
    }

    const SETTINGS: &str = "SELECT key, value FROM settings ORDER BY key";

    /// A change is lost when its article leaves, by the bookmark that the
    /// article has and not by the one the row has: the row of a save has none,
    /// even once its article got its own.
    #[tokio::test]
    async fn a_change_is_lost_with_its_article() -> TestResult {
        for sql in [
            "UPDATE outbox SET remote_id = NULL",
            "UPDATE outbox SET remote_id = 600",
        ] {
            let app = App::disconnected().await?;
            app.change(sql).await?;
            assert_eq!(app.ask().await?.changes(), 3, "{sql}");
        }
        Ok(())
    }

    /// What is made here is not lost: a folder or a tag that Instapaper never
    /// got stays, only in Lectern. The save of an article that was deleted
    /// after it left is told by its delete, which counts once.
    #[tokio::test]
    async fn only_what_the_old_account_would_have_got_is_a_lost_change() -> TestResult {
        let cases = [
            ("DELETE FROM outbox", 0),
            (
                "INSERT INTO outbox (action, created_at) VALUES ('create_tag', 107)",
                3,
            ),
            (
                "INSERT INTO outbox (action, created_at) VALUES ('create_folder', 107)",
                3,
            ),
            (
                "INSERT INTO outbox (action, created_at) VALUES ('delete_folder', 107)",
                4,
            ),
            (
                "INSERT INTO outbox (action, created_at) VALUES ('reorder_folders', 107)",
                4,
            ),
            (
                "INSERT INTO outbox (action, created_at) VALUES ('rename_tag', 107)",
                4,
            ),
            // The article was deleted: its row has no item, and its delete says
            // what became of it.
            (
                "INSERT INTO outbox (item_id, action, created_at, sent_at)
                 VALUES (NULL, 'save', 107, 106)",
                3,
            ),
            (
                "INSERT INTO outbox (item_id, action, created_at, sent_at)
                 VALUES (NULL, 'upload', 107, 106)",
                3,
            ),
            // The article that was sent, and whose answer is not known, stays.
            (
                "UPDATE outbox SET sent_at = 106 WHERE id = 2;
                 INSERT INTO outbox (item_id, action, created_at)
                 VALUES (3, 'add_tag', 107)",
                3,
            ),
        ];
        for (sql, changes) in cases {
            let app = App::disconnected().await?;
            app.change(sql).await?;
            assert_eq!(app.ask().await?.changes(), changes, "{sql}");
        }
        Ok(())
    }

    /// What the library has after [`LIBRARY`] and a change of account: what is
    /// only in Lectern.
    const LEFT: [(&str, &str); 6] = [
        (
            "SELECT id, residence, remote_id, title FROM folders ORDER BY id",
            "2|local||Work 3|local||Never sent 4|local||Only here",
        ),
        (
            "SELECT id, origin, residence, remote_id, url, title, folder_id, archived, liked
             FROM items ORDER BY id",
            "3|url|local||https://example.org/3|Three|2|0|1 \
             4|url|local||https://example.org/4|Four||1|0 \
             5|url|local||https://example.org/5|Five|4|0|0 \
             6|document|local|||Six||0|0",
        ),
        ("SELECT * FROM tags ORDER BY id", "2||gnome 3||wood 4||new"),
        ("SELECT * FROM item_tags ORDER BY 1", "3|2 5|3"),
        (
            "SELECT item_id, plain_text FROM content ORDER BY 1",
            "3|Three 6|Six",
        ),
        ("SELECT * FROM outbox", ""),
    ];

    /// The rows of `query` as text: `|` between the columns, a space between
    /// the rows, and nothing for a NULL.
    async fn text(app: &App, query: &'static str) -> Result<String, LibraryError> {
        let rows = app
            .library
            .call(move |connection| rows(connection, query))
            .await?;
        let rows = rows.into_iter().map(|row| {
            let values = row.into_iter().map(|value| match value {
                Value::Null => String::new(),
                Value::Integer(value) => value.to_string(),
                Value::Text(value) => value,
                value => format!("{value:?}"),
            });
            values.collect::<Vec<_>>().join("|")
        });
        Ok(rows.collect::<Vec<_>>().join(" "))
    }

    #[tokio::test]
    async fn the_confirmed_account_takes_the_place_of_the_other() -> TestResult {
        for app in [App::connected().await?, App::disconnected().await?] {
            let question = app.ask().await?;
            let Outcome::Connected(client) = app.replace(&question).await? else {
                return Err("it was already confirmed".into());
            };
            assert_eq!(client.me().await?, app.other.user());

            for (query, left) in LEFT {
                assert_eq!(text(&app, query).await?, left, "{query}");
            }
            assert_eq!(
                text(&app, "SELECT * FROM sync_state").await?,
                "instapaper|977||||||",
                "the next pull is a whole one"
            );
            assert_eq!(
                text(&app, SETTINGS).await?,
                r#"instapaper.link|"connected" instapaper.sync|true instapaper.username|"helena@example.org" sync.interval|"1d""#
            );
            assert_eq!(
                app.status().await?,
                Status::Connected {
                    username: Some(OTHER_NAME.to_owned()),
                    sync: true,
                    last_sync: None,
                }
            );
            assert_eq!(app.keyring.stored().await.as_deref(), Some(OTHER_ENTRY));
            assert_eq!(app.open().await?, Access::Token(Secret::new(OTHER_TOKEN)));
        }
        Ok(())
    }

    /// Leaves nothing in [`LIBRARY`] that a change of account would lose: no
    /// article of the account, and only the changes of those never sent.
    const NOTHING_TO_LOSE: &str = "
        DELETE FROM items WHERE remote_id IS NOT NULL;
        DELETE FROM outbox WHERE item_id IS NULL;";

    #[tokio::test]
    async fn an_account_with_nothing_to_lose_is_replaced_without_a_question() -> TestResult {
        for app in [App::connected().await?, App::disconnected().await?] {
            app.change(NOTHING_TO_LOSE).await?;
            let outcome = app.connect(OTHER_TOKEN).await?;
            assert!(matches!(outcome, Outcome::Connected(_)), "{outcome:?}");

            // It is a change of account all the same.
            for (query, left) in LEFT {
                assert_eq!(text(&app, query).await?, left, "{query}");
            }
            assert_eq!(
                text(&app, "SELECT * FROM sync_state").await?,
                "instapaper|977||||||"
            );
            assert_eq!(app.open().await?, Access::Token(Secret::new(OTHER_TOKEN)));
        }
        Ok(())
    }

    /// One article, or one change, is enough to ask.
    #[tokio::test]
    async fn either_number_alone_is_a_question() -> TestResult {
        for (sql, articles, changes) in [
            (
                "INSERT INTO items (origin, residence, remote_id, saved_at)
                 VALUES ('instapaper', 'instapaper', 503, 70)",
                1,
                0,
            ),
            (
                "INSERT INTO outbox (remote_id, action, created_at) VALUES (502, 'delete', 107)",
                0,
                1,
            ),
        ] {
            for app in [App::connected().await?, App::disconnected().await?] {
                app.change(NOTHING_TO_LOSE).await?;
                app.change(sql).await?;
                let question = app.ask().await?;
                let numbers = (question.articles(), question.changes());
                assert_eq!(numbers, (articles, changes), "{sql}");

                // With nothing to lose when the keyring is asked, and this by
                // the time it answers.
                app.change(NOTHING_TO_LOSE).await?;
                app.keyring.fault("store", Fault::WaitBefore);
                let other_part = async {
                    app.keyring.asked().await;
                    let changed = app.change(sql).await;
                    let rows = app.rows().await;
                    app.keyring.go_on();
                    changed.and(rows)
                };
                let (asked, rows) = tokio::join!(app.ask(), other_part);
                let question = asked?;
                let numbers = (question.articles(), question.changes());
                assert_eq!(numbers, (articles, changes), "{sql}");
                assert_eq!(app.rows().await?, rows?, "{sql}");
                assert_eq!(app.keyring.stored().await, None, "{sql}");
            }
        }
        Ok(())
    }

    /// What was changed meanwhile, and the numbers of the new question.
    const MEANWHILE: [(&str, u64, u64); 6] = [
        // An article more, and one less.
        (
            "INSERT INTO items (origin, residence, remote_id, saved_at)
             VALUES ('instapaper', 'instapaper', 503, 70)",
            3,
            3,
        ),
        ("DELETE FROM items WHERE id = 2", 1, 3),
        // A change more, and one less.
        (
            "INSERT INTO outbox (item_id, remote_id, action, created_at)
             VALUES (2, 502, 'like', 107)",
            2,
            4,
        ),
        ("DELETE FROM outbox WHERE id = 1", 2, 2),
        // An article never sent that was sent: it would leave now.
        (
            "UPDATE items SET remote_id = 504 WHERE id = 4;
             DELETE FROM outbox WHERE id = 7",
            3,
            3,
        ),
        // Another account, connected meanwhile.
        ("UPDATE sync_state SET account_id = 43", 2, 3),
    ];

    #[tokio::test]
    async fn an_answer_to_another_question_is_asked_again() -> TestResult {
        for (sql, articles, changes) in MEANWHILE {
            for app in [App::connected().await?, App::disconnected().await?] {
                let question = app.ask().await?;
                app.change(sql).await?;
                let (before, stored) = (app.everything().await?, app.keyring.stored().await);

                let Outcome::OtherAccount(again) = app.replace(&question).await? else {
                    return Err(format!("not what was asked: {sql}").into());
                };
                assert_eq!(
                    (again.articles(), again.changes()),
                    (articles, changes),
                    "{sql}"
                );
                assert_eq!(app.everything().await?, before, "{sql}");
                assert_eq!(app.keyring.stored().await, stored, "{sql}");
                assert!(app.keyring.calls().is_empty(), "{sql}");

                // The new question can be answered.
                let outcome = app.replace(&again).await?;
                assert!(matches!(outcome, Outcome::Connected(_)), "{sql}");
            }
        }
        Ok(())
    }

    /// The library changes while the keyring waits for the user: nothing of it
    /// leaves, and the new token does not stay.
    #[tokio::test]
    async fn a_change_during_the_prompt_is_asked_about_too() -> TestResult {
        for (sql, articles, changes) in MEANWHILE {
            for app in [App::connected().await?, App::disconnected().await?] {
                let question = app.ask().await?;
                let before = app.status().await?;
                app.keyring.fault("store", Fault::WaitBefore);
                let other_part = async {
                    app.keyring.asked().await;
                    let changed = app.change(sql).await;
                    let rows = app.rows().await;
                    app.keyring.go_on();
                    changed.and(rows)
                };
                let (outcome, rows) = tokio::join!(app.replace(&question), other_part);

                let Outcome::OtherAccount(again) = outcome? else {
                    return Err(format!("not what was asked: {sql}").into());
                };
                assert_eq!(
                    (again.articles(), again.changes()),
                    (articles, changes),
                    "{sql}"
                );
                assert_eq!(app.rows().await?, rows?, "{sql}");
                assert_eq!(app.keyring.stored().await, None, "{sql}");
                assert_ne!(app.link().await?, InstapaperLink::Leftover, "{sql}");
                let after = app.status().await?;
                assert_eq!(
                    matches!(after, Status::Connected { .. }),
                    matches!(before, Status::Connected { .. }),
                    "{sql}"
                );
            }
        }
        Ok(())
    }

    /// The numbers are what was asked: other articles and other changes in the
    /// same number are the same question.
    #[tokio::test]
    async fn the_same_numbers_are_the_same_question() -> TestResult {
        let app = App::disconnected().await?;
        let question = app.ask().await?;
        app.change(
            "DELETE FROM outbox WHERE id = 1;
             INSERT INTO outbox (item_id, remote_id, action, created_at)
             VALUES (2, 502, 'like', 107);
             INSERT INTO items (origin, residence, saved_at) VALUES ('url', 'local', 70);",
        )
        .await?;
        let outcome = app.replace(&question).await?;
        assert!(matches!(outcome, Outcome::Connected(_)), "{outcome:?}");
        // What came to Lectern alone meanwhile stays.
        assert_eq!(text(&app, "SELECT id FROM items").await?, "3 4 5 6 7");
        Ok(())
    }

    /// The question was about one account: the token opens another one now.
    #[tokio::test]
    async fn an_answer_about_one_account_does_not_connect_another() -> TestResult {
        let app = App::disconnected().await?;
        let question = app.ask().await?;
        let before = app.everything().await?;
        app.other.set_user(User {
            id: UserId(978),
            ..app.other.user()
        });
        let outcome = app.replace(&question).await?;
        assert!(matches!(outcome, Outcome::OtherAccount(_)), "{outcome:?}");
        assert_eq!(app.everything().await?, before);
        assert_eq!(app.keyring.stored().await, None);
        Ok(())
    }

    /// The account of the question is the library's by now: there is nothing
    /// to take out.
    #[tokio::test]
    async fn an_answer_given_twice_takes_nothing_more() -> TestResult {
        let app = App::disconnected().await?;
        let question = app.ask().await?;
        app.replace(&question).await?;
        app.change(
            "INSERT INTO items (id, origin, residence, remote_id, saved_at)
             VALUES (9, 'instapaper', 'instapaper', 601, 90);
             INSERT INTO outbox (item_id, remote_id, action, created_at)
             VALUES (9, 601, 'like', 91);
             UPDATE sync_state SET since = 2000, pulled_at = 2060, known_at = 2060, missing = 3;",
        )
        .await?;
        let before = app.everything().await?;
        let outcome = app.replace(&question).await?;
        assert!(matches!(outcome, Outcome::Connected(_)), "{outcome:?}");
        assert_eq!(app.everything().await?, before);
        Ok(())
    }

    #[tokio::test]
    async fn a_confirmed_account_that_cannot_connect_takes_nothing_out() -> TestResult {
        for app in [App::connected().await?, App::disconnected().await?] {
            let question = app.ask().await?;
            let (before, stored) = (app.everything().await?, app.keyring.stored().await);

            for error in api_errors() {
                app.server.fail_next_on(Endpoint::Me, error.clone());
                let failed = app.replace(&question).await.unwrap_err();
                assert_eq!(failed, SyncError::Api(error));
            }
            app.other.revoke_token(&Secret::new(OTHER_TOKEN));
            let failed = app.replace(&question).await.unwrap_err();
            assert_eq!(failed, SyncError::InvalidToken);
            assert_eq!(app.everything().await?, before);
            assert_eq!(app.keyring.stored().await, stored);

            app.other.accept_token(Secret::new(OTHER_TOKEN));
            for error in SECRET_ERRORS {
                app.keyring.fault("store", Fault::Refuse(error));
                let failed = app.replace(&question).await.unwrap_err();
                assert_eq!(failed, SyncError::Secret(error));
                assert_eq!(app.rows().await?, before[..7]);
                assert_eq!(app.keyring.stored().await, stored);
            }

            // The same question still has its answer.
            let outcome = app.replace(&question).await?;
            assert!(matches!(outcome, Outcome::Connected(_)), "{outcome:?}");
        }
        Ok(())
    }

    /// The crashes of a change of account: the articles and the queue are
    /// still there, and the new token is gone.
    #[tokio::test]
    async fn a_change_of_account_cut_short_takes_nothing_out() -> TestResult {
        for fault in [Fault::WaitBefore, Fault::WaitAfter] {
            // With no account connected, as any other connection.
            let app = App::disconnected().await?;
            let question = app.ask().await?;
            let before = app.rows().await?;
            app.keyring.fault("store", fault);
            app.cut(app.replace(&question)).await;
            assert_eq!(app.open().await?, Access::NoAccount, "{fault:?}");
            assert_eq!(app.keyring.stored().await, None, "{fault:?}");
            assert_eq!(app.link().await?, InstapaperLink::Disconnected);
            assert_eq!(app.rows().await?, before, "{fault:?}");

            // With the old account connected, it stays. Once the keyring has
            // the new token, the old account has none.
            let app = App::connected().await?;
            let question = app.ask().await?;
            let before = app.everything().await?;
            app.keyring.fault("store", fault);
            app.cut(app.replace(&question)).await;
            let (access, stored) = if matches!(fault, Fault::WaitBefore) {
                let token = Secret::new(FakeInstapaper::TOKEN);
                (Access::Token(token), Some(ENTRY))
            } else {
                (Access::TokenMissing, None)
            };
            assert_eq!(app.open().await?, access, "{fault:?}");
            assert_eq!(app.keyring.stored().await.as_deref(), stored, "{fault:?}");
            assert_eq!(app.everything().await?, before, "{fault:?}");
        }
        Ok(())
    }

    /// Even when the account changes while the keyring waits, which the caller
    /// does not let happen: a token never goes with the library of another
    /// account.
    #[tokio::test]
    async fn open_answers_for_the_account_the_library_has_in_the_end() -> TestResult {
        let replaced = Access::Token(Secret::new(OTHER_TOKEN));
        for (replace, access, stored) in [
            (true, replaced, OTHER_ENTRY),
            (false, Access::NoAccount, ENTRY),
        ] {
            let app = App::connected().await?;
            let question = app.ask().await?;
            app.keyring.fault("read", Fault::WaitAfter);
            let other_part = async {
                app.keyring.asked().await;
                let changed = if replace {
                    app.replace(&question).await.map(drop)
                } else {
                    disconnect(&app.library).await
                };
                app.keyring.go_on();
                changed
            };
            let (opened, changed) = tokio::join!(app.open(), other_part);
            changed?;
            assert_eq!(opened?, access);
            // And the token that is there stays.
            assert_eq!(app.keyring.stored().await.as_deref(), Some(stored));
        }
        Ok(())
    }

    /// The library changes whole or not at all.
    #[tokio::test]
    async fn a_change_of_account_that_fails_takes_nothing_out() -> TestResult {
        let app = App::disconnected().await?;
        let question = app.ask().await?;
        let before = app.rows().await?;
        app.change(
            "CREATE TEMP TRIGGER refuse BEFORE INSERT ON settings
             WHEN NEW.key = 'instapaper.username' BEGIN SELECT RAISE(ABORT, 'no'); END;",
        )
        .await?;
        let failed = app.replace(&question).await.unwrap_err();
        assert!(matches!(failed, SyncError::Library(_)), "{failed:?}");
        assert_eq!(app.rows().await?, before);

        app.change("DROP TRIGGER temp.refuse").await?;
        assert_eq!(app.open().await?, Access::NoAccount);
        assert_eq!(app.keyring.stored().await, None);
        assert_eq!(app.status().await?, disconnected_status());
        Ok(())
    }

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).expect("a time")
    }

    #[tokio::test]
    async fn a_pause_of_the_pull_is_found_until_it_is_over() -> TestResult {
        let app = App::connected().await?;
        let now = at(1_000_000);
        assert_eq!(rate_limited_until(&app.library, now).await?, None);
        rate_limit(&app.library, at(1_000_900), now).await?;
        assert_eq!(
            rate_limited_until(&app.library, now).await?,
            Some(at(1_000_900))
        );
        assert_eq!(
            rate_limited_until(&app.library, at(1_000_899)).await?,
            Some(at(1_000_900))
        );
        assert_eq!(rate_limited_until(&app.library, at(1_000_900)).await?, None);
        Ok(())
    }

    #[tokio::test]
    async fn a_pause_never_shortens_the_one_that_stands_and_never_passes_a_day() -> TestResult {
        let app = App::connected().await?;
        let now = at(1_000_000);
        rate_limit(&app.library, at(1_003_000), now).await?;
        rate_limit(&app.library, at(1_001_000), now).await?;
        assert_eq!(
            rate_limited_until(&app.library, now).await?,
            Some(at(1_003_000)),
            "a shorter one leaves the longer"
        );
        rate_limit(&app.library, at(1_005_000), now).await?;
        assert_eq!(
            rate_limited_until(&app.library, now).await?,
            Some(at(1_005_000)),
            "a longer one takes its place"
        );
        // A 429 that asks for a week is a day.
        let far = at(1_000_000 + 7 * 24 * 3600);
        rate_limit(&app.library, far, now).await?;
        assert_eq!(
            rate_limited_until(&app.library, now).await?,
            Some(at(1_000_000 + 24 * 3600))
        );
        // One that is already over writes nothing.
        let app = App::connected().await?;
        rate_limit(&app.library, at(999_000), now).await?;
        assert_eq!(rate_limited_until(&app.library, at(0)).await?, None);
        Ok(())
    }

    #[tokio::test]
    async fn disconnecting_clears_the_pause_of_the_pull() -> TestResult {
        let app = App::connected().await?;
        let now = at(1_000_000);
        rate_limit(&app.library, at(1_000_900), now).await?;
        disconnect(&app.library).await?;
        assert_eq!(rate_limited_until(&app.library, now).await?, None);
        Ok(())
    }

    #[tokio::test]
    async fn a_complete_pull_can_be_requested() -> TestResult {
        let app = App::connected().await?;
        app.library
            .call(|connection| request_complete_pull(connection))
            .await?;
        assert_eq!(
            text(&app, "SELECT * FROM sync_state").await?,
            "instapaper|42|||1060|1060||"
        );
        // With no account, the first pull is a complete one anyway.
        let app = App::new().await?;
        app.library
            .call(|connection| request_complete_pull(connection))
            .await?;
        assert_eq!(text(&app, "SELECT * FROM sync_state").await?, "");
        Ok(())
    }

    // --- What is private -----------------------------------------------------

    #[tokio::test]
    async fn no_debug_output_holds_the_name_the_token_or_the_id() -> TestResult {
        let app = App::new().await?;
        let connected = app.connect(OTHER_TOKEN).await?;
        app.change(LIBRARY).await?;
        let status = app.status().await?;
        let access = app.open().await?;
        let question = app.connect(FakeInstapaper::TOKEN).await?;
        disconnect(&app.library).await?;
        let disconnected = app.status().await?;
        let shown = format!("{connected:?} {status:?} {access:?} {question:?} {disconnected:?}");
        assert!(shown.contains("OtherAccount"), "{shown}");
        for private in [OTHER_NAME, OTHER_TOKEN, "977", FakeInstapaper::TOKEN, "42"] {
            assert!(!shown.contains(private), "{private} is in {shown}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn the_log_tells_of_a_wrong_token_without_what_is_private() -> TestResult {
        let log = LogCapture::start();

        let app = App::connected().await?;
        app.keyring.put(OTHER_ENTRY).await;
        app.keyring
            .fault("delete", Fault::Refuse(SecretError::Denied));
        assert!(app.open().await.is_err());
        // It does not say what did not happen.
        assert_eq!(log.text(), "");

        app.open().await?;
        assert_eq!(
            log.text(),
            "message=a token that was not of the connected account was deleted\n"
        );

        // Nothing else has a word to say.
        app.connect(NEW_TOKEN).await?;
        disconnect(&app.library).await?;
        app.undo().await?;
        assert!(app.connect("fake-unknown-token").await.is_err());
        app.keyring.fault("store", Fault::Lose(SecretError::Failed));
        assert!(app.connect(NEW_TOKEN).await.is_err());
        app.replace(&app.ask().await?).await?;
        disconnect(&app.library).await?;
        app.discard_token().await?;
        assert_eq!(log.text().lines().count(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn the_changes_that_wait_are_counted_for_the_interface() -> TestResult {
        let app = App::new().await?;
        let waiting_now = || app.library.call(|connection| waiting(connection));
        assert_eq!(waiting_now().await?, 0);
        app.library
            .call(|connection| {
                connection.execute_batch(
                    "INSERT INTO outbox (id, item_id, remote_id, action, created_at) VALUES
                         (1, NULL, 509, 'delete', 100), (2, NULL, NULL, 'create_folder', 101)",
                )?;
                Ok(())
            })
            .await?;
        assert_eq!(waiting_now().await?, 2);
        Ok(())
    }

    /// The facade runs them in a task of tokio.
    #[tokio::test]
    async fn the_futures_can_go_to_another_thread() -> TestResult {
        fn sent<T: Send>(future: T) -> T {
            future
        }
        let app = App::new().await?;
        sent(app.connect(FakeInstapaper::TOKEN)).await?;
        sent(app.open()).await?;
        sent(disconnect(&app.library)).await?;
        sent(app.undo()).await?;
        sent(set_sync(&app.library, false)).await?;
        sent(app.discard_token()).await?;
        Ok(())
    }
}
