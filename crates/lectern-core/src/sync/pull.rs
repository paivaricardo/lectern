// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pull of the changes from Instapaper: folders and tags, then the
//! bookmarks, whole or since the last pull, with the deleted ids and the
//! conflict rules, and a typed report. Written by TAR-057.
//!
//! # A cycle
//!
//! [`pull`] reads the lists of folders and tags, whole, since a folder or a
//! tag that is renamed or deleted changes no bookmark; and then, page by page,
//! what changed since the last whole pull. Each answer is stored in
//! transactions of its own, and `sync_state.since` goes forward in the last
//! one: a cycle that stops anywhere leaves the library right as far as it
//! went, and the next one reads the same again, which writes nothing twice.
//!
//! `sync_state.since` says where the next cycle reads from. `NULL` asks for a
//! complete pull ([`account::request_complete_pull`]), which reads from 1, the
//! least the API takes, so that the deleted ids come too. It writes the 1 in
//! the column before its first page: so an interrupted one is still complete,
//! and one asked for meanwhile, `NULL` again, is told apart at the end.
//!
//! The cycle reads towards the count of its first page, in different ids:
//! bookmarks and deleted ids together, one that is in both counted once. A
//! cycle that does not reach it is cut ([`End::Cut`]), and the next one reads
//! from the same `since`. The count is taken as wrong, and the cycle is whole,
//! when the same few are missing twice in a row (one in a hundred, and one at
//! least) or when the first cut since the last whole pull is a day old,
//! whatever each one missed; [`Report::missing`] says how many.
//! The end of a whole cycle joins the articles that wait for their save with the
//! bookmarks it brought ([`outbox::after_pull`], [`Report::notices`]).
//!
//! The next `since` is the time at which the cycle began, less five minutes,
//! and the server reads it by its own clock. So the cycle goes by the server's
//! time, from the `Date` of its first answer (the list of the folders,
//! [`FoldersApi::list_folders_timed`]), and only when there is none, or it is
//! no time, by the computer's: a computer whose clock is off by a day would
//! otherwise lose the changes of the other devices, or read a day again at
//! every cycle. Only the `since` and its check ([`begin`]) are of the server's
//! clock. The time of the last pull (`pulled_at`) and the day of the cuts
//! (`missing_at`) are the computer's, written and read: the outbox compares the
//! first with its own times.
//!
//! A wrong answer never empties the library. An article leaves only by the
//! deleted ids; the folders and the tags that a wrong list takes away come
//! back with the next good one, which asks for a complete pull.
//!
//! What waits in the queue is not undone by the pull, and what the pull drops
//! for it no later `since` says again. If the user undoes the delete of an
//! article or of a folder before the cycle ends, the next pull is complete: the
//! bookmark that a page brought for an article that was deleted here, the
//! deleted id of one that was gone on both sides, the bookmark in a folder that
//! the library did not know, and the tags that the lists took away with an
//! article that was not there then.
//!
//! # Each field
//!
//! | Field                                               | Who wins                                               | While an action on it waits            |
//! | --------------------------------------------------- | ------------------------------------------------------ | -------------------------------------- |
//! | URL, title, author, description, image, publication | the server; what it lacks, or sends blank, stays       | no action changes them                 |
//! | the place: To Read, the Archive or a folder         | the server                                             | the one here stays                     |
//! | when it was saved                                   | the server                                             | the one here stays (a save)            |
//! | the like                                            | the server                                             | the one here stays                     |
//! | the tags                                            | the server                                             | the ones here stay                     |
//! | the progress                                        | the later time, here or there                          | the same: the one here has its time    |
//! | the text                                            | not touched; a mark of "no text" goes with another URL | no action changes it                   |
//! | the item, deleted there                             | it leaves, with its text                               | it leaves, unless the action is a save |
//! | the item, deleted here                              |                                                        | the cycle passes over the bookmark     |
//!
//! What waits is in the `outbox` table ([`Action::fields`]). A row that cannot
//! be read may be anything, so its bookmark stays as it is here, and out of the
//! library if it is not in it. What the cycle passes over does not come again
//! with a later `since`, so a row leaves the queue as [`outbox`](super::outbox)
//! says.
//!
//! # What the caller does
//!
//! - One cycle at a time, and nothing is sent while it runs: an answer read
//!   before an action was sent, and stored after it left the queue, would undo
//!   it here until the next cycle.
//! - The queue is sent before the pull, so that the server wins over what was
//!   already there, and not over an action that waits.
//! - The cycle stops before the account changes ([`account`]). It can be
//!   dropped at any time.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::AddAssign;

use jiff::{SignedDuration, Timestamp};
use rusqlite::{params, Connection, Transaction};

use super::account;
use super::outbox::{self, Action, Field, Notice};
use super::SyncError;
use crate::instapaper::bookmarks::PAGE_LIMIT;
use crate::instapaper::types as remote;
use crate::instapaper::types::{Bookmark, BookmarkId, SyncPage, SyncRequest, UserId};
use crate::instapaper::{ApiError, BookmarksApi, FoldersApi, TagsApi};
use crate::library::connection::Library;
use crate::library::items::{self, NewItem, Upserted};
use crate::library::types::{Item, ItemId, Origin, Progress, Residence};
use crate::library::{content, folders, tags, LibraryError};
use crate::net::RequestFailure;

/// The least `since` the API takes, one second after the epoch: everything,
/// with the deleted ids.
const FIRST: i64 = 1;

/// How far before its start a cycle's `since` is. A change made after the page
/// that would hold it was read has a time from the start on, and a server that
/// stamps it a little before, or a `Date` that is a little late, would put it out
/// of every later pull; and reading some changes twice costs nothing.
const CLOCK_SKEW: SignedDuration = SignedDuration::from_mins(5);

/// What a cycle did, so far or in the end.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// The articles: those that came, those that changed here (in any field or
    /// in their tags) and those deleted.
    pub items: Changes,
    /// The folders and the tags, by their lists.
    pub folders: Changes,
    pub tags: Changes,
    /// How many of the `total` changes of the account were read, bookmarks and
    /// deleted ids together.
    pub read: u64,
    pub total: u64,
    /// After a whole complete pull, how many articles of the library it did
    /// not bring, neither as bookmarks nor as deleted ids. They stay: they may
    /// have been deleted long ago, and the answer may be wrong.
    pub unconfirmed: u64,
    /// How many of the `total` changes Instapaper counts the cycle did not
    /// read: the count may be wrong, but a few of them may be articles that
    /// are lost. The cycle was cut ([`End::Cut`]), or the count was taken as
    /// wrong ([`cut`]): a few, twice in a row, or cuts for a day.
    pub missing: u64,
    /// What the queue of actions found when the cycle ended whole
    /// ([`outbox::after_pull`]): articles that were joined with the bookmark
    /// that this pull brought. For the caller to tell the screens and the
    /// user; empty while the cycle runs, and for one that was cut or stopped.
    pub notices: Vec<Notice>,
    /// How the cycle ended; `None` while it runs.
    pub end: Option<End>,
}

impl Report {
    /// Whether anything in the library is not as it was.
    pub fn changed_the_library(&self) -> bool {
        [self.items, self.folders, self.tags]
            .iter()
            .any(|changes| *changes != Changes::default())
    }
}

/// How many things a cycle added, changed and removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changes {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
}

impl AddAssign for Changes {
    fn add_assign(&mut self, other: Self) {
        self.added += other.added;
        self.changed += other.changed;
        self.removed += other.removed;
    }
}

/// How a cycle ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum End {
    /// Everything was read, and the next pull reads what changes from now on.
    Whole,
    /// The server had no more to give, and its own count said that there was
    /// more. What came is in the library, and the next cycle reads it again:
    /// if as much is missing then, the count is wrong and that one is whole.
    Cut,
    /// The switch was turned off, or the account was disconnected or changed:
    /// from then on nothing was written.
    Stopped,
}

/// How a cycle asks for the changes, and stores them.
#[derive(Debug, Clone, Copy)]
struct Paging {
    /// How many entries a page has, bookmarks and deleted ids together.
    limit: u16,
    /// The limit after a page that could not be read, or that was too slow.
    smaller: u16,
    /// How many entries a page repeats from the one before it.
    ///
    /// The reference says that the newest come first, and not by what time. If
    /// a bookmark that was read leaves the list before the next page, as a
    /// deletion may make it, the others move up, and one would go from that
    /// page to the one already read.
    overlap: u64,
    /// How many entries a transaction stores: while one runs, no screen reads
    /// the library.
    batch: usize,
}

const PAGING: Paging = Paging {
    limit: PAGE_LIMIT,
    smaller: 100,
    overlap: 20,
    batch: 50,
};

/// Brings the changes of the account to the library: one cycle.
///
/// `account` is the one that `api` is a client of, as the caller learned when
/// it built the client, and not the one of the library: a new account and an
/// old client would otherwise go together. `now` is the clock of the computer;
/// the next `since` goes by the server's, which `api` tells in its first answer,
/// and by `now` only when it does not.
/// `progress` is called after each transaction of a page or of the lists, with
/// the report so far: what it tells is already in the library, also when the
/// cycle fails later. The report of the end is the answer.
///
/// The same changes again write nothing, and the report says so
/// ([`Report::changed_the_library`]).
///
/// When the library is of another account, or the switch is off, nothing is
/// asked or written ([`End::Stopped`]).
///
/// Fails with [`SyncError::NotConnected`] when no account is connected; with
/// [`SyncError::Api`] when Instapaper does not answer, refuses the token or
/// sends what cannot be read; and with [`SyncError::Library`]. The next cycle
/// begins again from the same `since`.
pub async fn pull<A, N, P>(
    library: &Library,
    api: &A,
    account: UserId,
    now: N,
    progress: P,
) -> Result<Report, SyncError>
where
    A: BookmarksApi + FoldersApi + TagsApi,
    N: Fn() -> Timestamp + Send,
    P: FnMut(&Report) + Send,
{
    pull_in_pages(library, api, account, now, progress, PAGING).await
}

async fn pull_in_pages<A, N, P>(
    library: &Library,
    api: &A,
    account: UserId,
    now: N,
    progress: P,
    paging: Paging,
) -> Result<Report, SyncError>
where
    A: BookmarksApi + FoldersApi + TagsApi,
    N: Fn() -> Timestamp + Send,
    P: FnMut(&Report) + Send,
{
    let mut report = Report::default();
    let end = match cycle(library, api, account, now, progress, paging, &mut report).await {
        Ok(end) => end,
        Err(Halt::Stopped) => End::Stopped,
        Err(Halt::Failed(error)) => return Err(error),
    };
    // Numbers alone: the notices have the ids of articles.
    tracing::debug!(
        items = ?report.items,
        folders = ?report.folders,
        tags = ?report.tags,
        read = report.read,
        total = report.total,
        unconfirmed = report.unconfirmed,
        missing = report.missing,
        notices = report.notices.len(),
        ?end,
        "a pull ended"
    );
    report.end = Some(end);
    Ok(report)
}

/// Why a cycle does not go on.
enum Halt {
    /// It is not the account it began with any more, or the switch is off.
    Stopped,
    Failed(SyncError),
}

impl<E: Into<SyncError>> From<E> for Halt {
    fn from(error: E) -> Self {
        Self::Failed(error.into())
    }
}

async fn cycle<A, N, P>(
    library: &Library,
    api: &A,
    account: UserId,
    now: N,
    mut progress: P,
    paging: Paging,
    report: &mut Report,
) -> Result<End, Halt>
where
    A: BookmarksApi + FoldersApi + TagsApi,
    N: Fn() -> Timestamp + Send,
    P: FnMut(&Report) + Send,
{
    // Before the first request: what changes during the cycle may be on a page
    // already read, and is in the next one.
    let started = now();
    let connected = library
        .call(|connection| account::connected(connection))
        .await?;
    if connected.is_none() {
        return Err(SyncError::NotConnected.into());
    }
    write(library, account, |_| Ok(())).await?;

    // The first answer of the cycle is the one whose `Date` is the time that the
    // server will read the next `since` by.
    let (folders, served) = readable_timed(api.list_folders_timed().await)?;
    let tags = readable(api.list_tags().await)?;
    let at_start = start_of(started, served);
    let begun = write(library, account, move |transaction| {
        begin(transaction, at_start, folders, tags)
    })
    .await?;
    report.folders = begun.folders;
    report.tags = begun.tags;
    progress(report);

    let mut known = begun.known;
    let mut reading = Reading::new(paging);
    reading.passed.deletes = begun.deleting;
    loop {
        let request = reading.request(begun.since);
        let page = match api.sync_bookmarks(&request).await {
            Err(ApiError::InvalidResponse | ApiError::Network(RequestFailure::Timeout))
                if reading.shrink() =>
            {
                continue;
            }
            answer => answer?,
        };
        let taken = reading.take(&page);
        let ids = page.bookmarks.iter().map(|bookmark| bookmark.id);
        for id in ids.chain(page.deleted_ids.iter().copied()) {
            known.remove(&id);
        }
        report.read = reading.read();
        report.total = reading.total();

        // A bookmark that came in this cycle is not deleted by it: a URL saved
        // again after its deletion may have its old id, and be in both lists.
        // One deleted since it came is in the next cycle.
        let mut gone = page.deleted_ids;
        gone.retain(|id| !reading.has_bookmark(*id));
        for batch in batches(gone, paging.batch) {
            let (changes, passed) = write(library, account, move |transaction| {
                remove(transaction, &batch)
            })
            .await?;
            report.items += changes;
            reading.passed.merge(passed);
            progress(report);
        }
        for batch in batches(page.bookmarks, paging.batch) {
            let (changes, passed) = write(library, account, move |transaction| {
                store(transaction, &batch)
            })
            .await?;
            report.items += changes;
            reading.passed.merge(passed);
            progress(report);
        }

        if taken.last {
            break;
        }
        if !taken.new {
            let missing = reading.missing();
            if missing > 0 {
                let (read, total) = (report.read, report.total);
                let at = now();
                report.missing = missing;
                let wrong = write(library, account, move |transaction| {
                    cut(transaction, begun.since, (missing, total), at)
                })
                .await?;
                if !wrong {
                    tracing::warn!(read, total, "Instapaper sent less than it has");
                    return Ok(End::Cut);
                }
                tracing::warn!(read, total, "Instapaper counts more than it has");
            }
            break;
        }
    }

    let ended = now();
    let (came, passed) = (reading.came(), reading.passed);
    // What a cut that the count taken as wrong left out: more than a few is
    // enough to hide a bookmark, and the pull is no proof that it is not there.
    let hidden = report.missing > few(report.total);
    report.notices = write(library, account, move |transaction| {
        finish(
            transaction,
            begun.since,
            (at_start, ended),
            (came, hidden, &passed),
        )
    })
    .await?;
    report.unconfirmed = u64::try_from(known.len()).unwrap_or(u64::MAX);
    Ok(End::Whole)
}

/// What a cycle has read so far, and where its next page is.
struct Reading {
    paging: Paging,
    /// The limit of the next request: it gets smaller for good after a page
    /// that cannot be read.
    limit: u16,
    offset: u64,
    /// What the first page counted. Not the later ones: the account changes
    /// while the cycle runs, and what a count says then is of another list.
    total: Option<u64>,
    bookmarks: HashSet<BookmarkId>,
    /// What the pages said and the cycle did not store, for something that
    /// waited in the library.
    passed: Passed,
    /// The ids of the bookmarks and the deleted ones together: an id that is in
    /// both lists counts once, as a page that repeats one.
    seen: HashSet<BookmarkId>,
}

/// What the cycle was told and did not store, because of something that waited
/// in the library: the user may undo it before the cycle ends, and what was
/// dropped is then not in any later `since`.
#[derive(Debug, Default)]
struct Passed {
    /// The bookmarks and the deleted ids that no article took, as a delete of
    /// the article waits in the queue.
    bookmarks: Vec<BookmarkId>,
    /// The folders of a bookmark that the library did not know, as the delete
    /// of the folder waits: the bookmark went to To Read.
    folders: Vec<remote::FolderId>,
    /// The articles whose delete waited when the cycle began, and the lists
    /// were stored without them: the tags that only they had are gone.
    deletes: Vec<ItemId>,
}

impl Passed {
    /// Adds what a transaction passed over. The deletes are of [`begin`], once.
    fn merge(&mut self, other: Self) {
        self.bookmarks.extend(other.bookmarks);
        self.folders.extend(other.folders);
    }
}

/// What a page added to a [`Reading`].
struct Taken {
    /// The page has an id that no one before had.
    new: bool,
    /// Nothing is left after it.
    last: bool,
}

impl Reading {
    fn new(paging: Paging) -> Self {
        Self {
            paging,
            limit: paging.limit,
            offset: 0,
            total: None,
            bookmarks: HashSet::new(),
            passed: Passed::default(),
            seen: HashSet::new(),
        }
    }

    fn request(&self, since: Timestamp) -> SyncRequest {
        SyncRequest {
            since,
            limit: self.limit,
            offset: self.offset,
        }
    }

    /// Takes a smaller limit from now on, if it is not that one already.
    fn shrink(&mut self) -> bool {
        let smaller = self.limit > self.paging.smaller;
        if smaller {
            self.limit = self.paging.smaller;
        }
        smaller
    }

    /// Reads a page, and sets the offset of the next one.
    fn take(&mut self, page: &SyncPage) -> Taken {
        let entries = page.bookmarks.len() + page.deleted_ids.len();
        let mut new = false;
        for bookmark in &page.bookmarks {
            new |= self.seen.insert(bookmark.id);
            self.bookmarks.insert(bookmark.id);
        }
        for id in &page.deleted_ids {
            new |= self.seen.insert(*id);
        }
        let total = *self.total.get_or_insert(page.total);
        // Not the count of the page, which reckons the same id twice if it is
        // in both lists, nor of a later one, of a list that moved.
        let last = entries < usize::from(self.limit) && self.read() >= total;
        let read = self
            .offset
            .saturating_add(u64::try_from(entries).unwrap_or(u64::MAX));
        // Always forward, even after a page shorter than the overlap.
        self.offset = read
            .saturating_sub(self.paging.overlap)
            .max(self.offset + 1);
        Taken { new, last }
    }

    /// How many different ids came.
    fn read(&self) -> u64 {
        u64::try_from(self.seen.len()).unwrap_or(u64::MAX)
    }

    /// What the account counts, or what came if that is more.
    fn total(&self) -> u64 {
        self.total.unwrap_or_default().max(self.read())
    }

    fn missing(&self) -> u64 {
        self.total() - self.read()
    }

    fn has_bookmark(&self, id: BookmarkId) -> bool {
        self.bookmarks.contains(&id)
    }

    /// Whether anything came at all.
    fn came(&self) -> bool {
        !self.seen.is_empty()
    }
}

/// Runs `change` in a transaction of its own, if the cycle may go on: the
/// account is still the one it began with, and the switch is on.
async fn write<T, F>(library: &Library, account: UserId, change: F) -> Result<T, Halt>
where
    T: Send + 'static,
    F: FnOnce(&mut Transaction<'_>) -> Result<T, LibraryError> + Send + 'static,
{
    let changed = library
        .call(move |connection| {
            let mut transaction = connection.transaction()?;
            if account::connected(&transaction)? != Some(account)
                || !account::is_syncing(&transaction)?
            {
                return Ok(None);
            }
            let changed = change(&mut transaction)?;
            transaction.commit()?;
            Ok(Some(changed))
        })
        .await?;
    changed.ok_or(Halt::Stopped)
}

/// [`readable`] for the list that comes with the server's time, which a list
/// that cannot be read does not have.
#[allow(clippy::type_complexity)]
fn readable_timed<T>(
    list: Result<(Vec<T>, Option<Timestamp>), ApiError>,
) -> Result<(Option<Vec<T>>, Option<Timestamp>), ApiError> {
    match list {
        Ok((list, served)) => Ok((Some(list), served)),
        Err(error) => readable(Err(error)).map(|list: Option<Vec<T>>| (list, None)),
    }
}

/// When the cycle began, by the clock that the next `since` is read by: the
/// server's, from the `Date` of its first answer, and when there is none, or it
/// is too near the epoch for a `since` five minutes before it, the computer's
/// `started`.
///
/// Any other time is believed, whatever its distance from the computer's clock,
/// which is no better a witness than the server's. One that is wrong costs a
/// longer answer when it is old (a cache moves `since` back). One that is ahead
/// leaves `since` ahead of the time that the server stamps its changes with:
/// the next cycle, by a right time, finds it in the future and asks for a
/// complete pull ([`begin`]), but only if it comes before the server's clock
/// reaches that `since`. A `Date` an hour ahead, once, with three hours to the
/// next cycle, loses what changed in between, until a complete pull.
fn start_of(started: Timestamp, served: Option<Timestamp>) -> Timestamp {
    let Some(served) = served.filter(|served| served.as_second() >= FIRST + CLOCK_SKEW.as_secs())
    else {
        return started;
    };
    let off = served.as_second().saturating_sub(started.as_second());
    if off.unsigned_abs() > CLOCK_SKEW.as_secs().unsigned_abs() {
        // Seconds alone: no time of the account is in the line.
        tracing::warn!(
            seconds = off,
            "the clock of the computer is not Instapaper's"
        );
    }
    served
}

/// A list of the account, or `None` when it cannot be read: the folders or the
/// tags here then stay as they are, and the articles still come. What they
/// miss, such as a folder made since, the next good list brings.
fn readable<T>(list: Result<Vec<T>, ApiError>) -> Result<Option<Vec<T>>, ApiError> {
    match list {
        Ok(list) => Ok(Some(list)),
        Err(ApiError::InvalidResponse) => {
            tracing::warn!("a list of Instapaper could not be read");
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// `entries` in pieces of at most `size`.
fn batches<T>(entries: Vec<T>, size: usize) -> impl Iterator<Item = Vec<T>> {
    let mut entries = entries.into_iter();
    std::iter::from_fn(move || {
        let batch: Vec<T> = entries.by_ref().take(size).collect();
        (!batch.is_empty()).then_some(batch)
    })
}

// --- The lists, and where the cycle reads from ------------------------------

/// What [`begin`] found, for the rest of the cycle.
struct Begun {
    folders: Changes,
    tags: Changes,
    /// What the pages are asked with, and `sync_state.since` has.
    since: Timestamp,
    /// In a complete pull, the bookmarks of the library.
    known: HashSet<BookmarkId>,
    /// The articles with a delete in the queue, as the lists found them.
    deleting: Vec<ItemId>,
}

/// Stores the lists, and settles where the pages are read from.
fn begin(
    transaction: &Transaction<'_>,
    at_start: Timestamp,
    folders: Option<Vec<remote::Folder>>,
    tags: Option<Vec<remote::Tag>>,
) -> Result<Begun, LibraryError> {
    let waiting = waiting(transaction)?;
    let mut begun = Begun {
        folders: Changes::default(),
        tags: Changes::default(),
        since: Timestamp::UNIX_EPOCH,
        known: HashSet::new(),
        deleting: deleting(&waiting),
    };
    let mut complete = false;
    if let Some(folders) = folders {
        begun.folders = mirror_folders(transaction, folders, &waiting, &mut complete)?;
    }
    if let Some(tags) = tags {
        begun.tags = mirror_tags(transaction, tags, &waiting, &mut complete)?;
    }
    // The lists took away a tag that only an article with a delete that waits
    // had, and the cycle may not end whole (an error, a cut, a drop, a
    // disconnect): the undo of the delete then brings the article back with the
    // tag made again here, and nothing of the account says that it is not
    // there. The end of a whole cycle asks too, but this one may never come.
    complete |= begun.tags.removed > 0 && !begun.deleting.is_empty();
    if complete {
        account::request_complete_pull(transaction)?;
    }

    // Only now: the lists may have asked for a complete pull.
    let since: Option<i64> = transaction.query_row(
        "SELECT since FROM sync_state WHERE service = 'instapaper'",
        [],
        |row| row.get(0),
    )?;
    // One after the start comes from a clock that was wrong and was put right:
    // nobody knows what it missed. It is a time of the server, as the start is,
    // when the cycle has one.
    let since = since
        .filter(|since| (FIRST..=at_start.as_second()).contains(since))
        .unwrap_or(FIRST);
    if since == FIRST {
        // What was missing from another `since` says nothing of this pull.
        transaction.execute(
            "UPDATE sync_state
             SET since = ?1,
                 missing = CASE WHEN since = ?1 THEN missing END,
                 missing_at = CASE WHEN since = ?1 THEN missing_at END
             WHERE service = 'instapaper'",
            [FIRST],
        )?;
        begun.known = transaction
            .prepare("SELECT remote_id FROM items WHERE remote_id IS NOT NULL")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
    }
    begun.since = Timestamp::from_second(since).map_err(|_| LibraryError::InvalidData)?;
    Ok(begun)
}

/// Makes the folders here those of the account, but for what waits: a folder
/// deleted here does not come back, and a new order stays.
fn mirror_folders(
    transaction: &Transaction<'_>,
    mut account: Vec<remote::Folder>,
    waiting: &[Waiting],
    complete: &mut bool,
) -> Result<Changes, LibraryError> {
    let actions = || waiting.iter().filter_map(|waiting| waiting.action.as_ref());
    for action in actions() {
        account.retain(|folder| !action.deletes_folder(folder));
    }
    let before = folders::list(transaction)?;
    let mirrored = folders::mirror(transaction, &account)?;
    *complete |= mirrored.needs_complete_pull();
    if actions().any(|action| matches!(action, Action::ReorderFolders {})) {
        let order: Vec<_> = before.iter().map(|folder| folder.id).collect();
        folders::reorder(transaction, &order)?;
    }
    let after = folders::list(transaction)?;
    Ok(difference(before, after, |folder| folder.id))
}

/// Makes the tags here those of the account, but for what waits: a tag renamed
/// here keeps its name, and an item whose tags changed here keeps them.
fn mirror_tags(
    transaction: &Transaction<'_>,
    mut account: Vec<remote::Tag>,
    waiting: &[Waiting],
    complete: &mut bool,
) -> Result<Changes, LibraryError> {
    let before: Vec<_> = tags::list(transaction)?
        .into_iter()
        .map(|count| count.tag)
        .collect();
    for waiting in waiting {
        let Some(Action::RenameTag { tag: renamed }) = &waiting.action else {
            continue;
        };
        // The local id is gone when two tags became one.
        let by_remote_id = |id| before.iter().find(|tag| tag.remote_id == Some(id));
        let here = before
            .iter()
            .find(|tag| tag.id == renamed.id)
            .or_else(|| renamed.remote_id.and_then(by_remote_id));
        if let Some(here) = here {
            for tag in account
                .iter_mut()
                .filter(|tag| Some(tag.id) == here.remote_id)
            {
                tag.name.clone_from(&here.name);
            }
        }
    }

    let mirrored = tags::mirror_account(transaction, &account)?;
    *complete |= mirrored.needs_complete_pull();
    let spared: HashSet<ItemId> = waiting
        .iter()
        .filter(|waiting| waiting.changes(Field::Tags))
        .filter_map(|waiting| waiting.item)
        .collect();
    for stale in &mirrored.stale {
        if !spared.contains(&stale.item) {
            tags::remove_from_item(transaction, stale.item, stale.tag)?;
        }
    }
    mirrored.delete_unused(transaction)?;
    let after = tags::list(transaction)?
        .into_iter()
        .map(|count| count.tag)
        .collect();
    Ok(difference(before, after, |tag| tag.id))
}

/// What changed from `before` to `after`, two lists of things with an id.
fn difference<T, I>(before: Vec<T>, after: Vec<T>, id: impl Fn(&T) -> I) -> Changes
where
    T: PartialEq,
    I: Eq + Hash,
{
    let mut before: HashMap<I, T> = before
        .into_iter()
        .map(|thing| (id(&thing), thing))
        .collect();
    let mut changes = Changes::default();
    for thing in after {
        match before.remove(&id(&thing)) {
            None => changes.added += 1,
            Some(old) if old != thing => changes.changed += 1,
            Some(_) => {}
        }
    }
    changes.removed = before.len();
    changes
}

/// How many entries less than Instapaper counts a cycle may take as a wrong
/// count, in the second cycle in a row: one in a hundred, and one at least.
fn few(total: u64) -> u64 {
    (total / 100).max(1)
}

/// How long the cuts may go on, from the first since the last whole pull,
/// before the count is taken as wrong, whatever is missing and whether it was
/// the same each time: an account whose count is never right, or wrong by a
/// number that changes, would never have a whole pull, and the outbox waits for
/// one. The pull that the day makes whole is a pull for the outbox and for the
/// last sync, but not for the undo of a save when more than a few are missing
/// ([`finish`]): what the cut hid stays out of the library until the next
/// complete pull, and asking for one at each cut would read all again at each
/// cycle of an account whose count is always wrong.
const A_DAY: SignedDuration = SignedDuration::from_hours(24);

/// Records that a cycle that read from `since` got `missing` entries less than
/// the `total` that Instapaper counts, at time `at`, and answers whether it is
/// the count that is wrong, and the cycle is whole.
///
/// It is, when the first cut since the last whole pull is a day old ([`A_DAY`]),
/// whatever each one missed; or when the cycle before it, from the same `since`,
/// missed just as many, and that is a few ([`few`]). Reading all again at every
/// cycle would never end. Other numbers begin only the count of two in a row,
/// and not the day: that is of the first cut, and a whole pull begins it again.
fn cut(
    transaction: &Transaction<'_>,
    since: Timestamp,
    (missing, total): (u64, u64),
    at: Timestamp,
) -> Result<bool, LibraryError> {
    let missing = i64::try_from(missing).unwrap_or(i64::MAX);
    let (before, first): (Option<i64>, Option<i64>) = transaction.query_row(
        "SELECT missing, missing_at FROM sync_state WHERE service = 'instapaper'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let again = before == Some(missing);
    // The first of the cuts since the last whole pull, whatever each missed.
    // One that is still to come was written by a clock that was ahead, and is
    // put right: it does not count, or the day would take as long as the clock
    // was wrong.
    let first = first
        .filter(|first| *first <= at.as_second())
        .unwrap_or(at.as_second());
    let old = at.as_second().saturating_sub(first) >= A_DAY.as_secs();
    let small = u64::try_from(missing).is_ok_and(|missing| missing <= few(total));
    // Not when a complete pull was asked for during the cycle: the next one
    // reads something else.
    transaction.execute(
        "UPDATE sync_state SET missing = ?1, missing_at = ?2
         WHERE service = 'instapaper' AND since = ?3",
        params![missing, first, since.as_second()],
    )?;
    Ok(old || (again && small))
}

/// Records that everything since `since` was read by a cycle that began at
/// `at_start`, by the clock of the server when it had told, and ended at `ended`, by
/// the computer's, and joins the articles that wait for their
/// save with the bookmarks that it brought ([`outbox::after_pull`]), in the same
/// transaction: a failure of that leaves `since` where it was, and the next
/// cycle reads the same again.
///
/// A complete pull that `came` to nothing, and a count of nothing, is no proof
/// that the account is empty: `since` stays at 1, and the next cycle asks for
/// everything again, with the deletions. It is a whole pull all the same, and
/// `pulled_at` says so, for the last sync and for the outbox; but `known_at`
/// stays as it was, for the undo of a save would take the account for empty,
/// and delete a bookmark that it only found there. In an account that really is
/// empty, that undo keeps the article until a pull brings something.
///
/// `known_at` is the proof that the undo of a save takes from a whole pull: the
/// bookmark that the save found there already would have been brought. A pull
/// that was cut and taken for whole, with more `hidden` than a few missing, has
/// not brought it, and `since` goes on past it: no later pull does. So such a
/// pull clears `known_at`, and no pull writes it again but a complete one that
/// is read to its end: an incremental one only moves a time that is there. Until
/// then the undo of a save keeps the article. What the cut hid stays out of the
/// library until the next complete pull: asking for one at every cut would
/// read everything again at each cycle of an account whose count is never
/// right, and that is not worth it. `pulled_at` is not touched by any of this:
/// the last sync shows, and a save with no answer waits for a pull and not for
/// a day.
///
/// What the cycle passed over ([`Passed`]) and the user brought back before
/// the end (the undo of a delete, of an article or of a folder) had its changes
/// dropped, and no later `since` brings them: the next pull is complete. A
/// delete that was sent meanwhile (no row, no article) asks for nothing, nor
/// does a row that cannot be read.
///
/// Only a whole cycle gets here, never one that was cut.
fn finish(
    transaction: &mut Transaction<'_>,
    since: Timestamp,
    (at_start, ended): (Timestamp, Timestamp),
    (came, hidden, passed): (bool, bool, &Passed),
) -> Result<Vec<Notice>, LibraryError> {
    let notices = outbox::after_pull(transaction)?;
    if came_back(transaction, passed)? {
        account::request_complete_pull(transaction)?;
    }
    let nothing = since.as_second() == FIRST && !came;
    let next = if nothing {
        FIRST
    } else {
        at_start.as_second() - CLOCK_SKEW.as_secs()
    };
    // Someone may have asked for a complete pull during the cycle: the column
    // is then NULL, which is equal to nothing. And with nothing that came, the
    // proof for the undo of a save stays as it was, as that undo takes it for a
    // proof that its bookmark was not there before.
    transaction.execute(
        "UPDATE sync_state
         SET pulled_at = ?1,
             known_at = CASE
                 WHEN ?5 THEN NULL
                 WHEN ?4 THEN known_at
                 WHEN ?6 OR known_at IS NOT NULL THEN ?1
                 ELSE known_at
             END,
             missing = NULL, missing_at = NULL,
             since = CASE WHEN since = ?2 THEN ?3 ELSE since END
         WHERE service = 'instapaper'",
        params![
            ended.as_second(),
            since.as_second(),
            next,
            nothing,
            hidden,
            since.as_second() == FIRST
        ],
    )?;
    Ok(notices)
}

/// Whether something that the cycle passed over is back in the library, with
/// nothing that waits for it any more.
fn came_back(connection: &Connection, passed: &Passed) -> Result<bool, LibraryError> {
    for id in &passed.bookmarks {
        let deleting = waiting_for(connection, *id)?.iter().any(deletes);
        if !deleting && items::find_by_remote_id(connection, *id)?.is_some() {
            return Ok(true);
        }
    }
    for folder in &passed.folders {
        if folders::by_remote_id(connection, *folder)?.is_some() {
            return Ok(true);
        }
    }
    // The row of a delete that waits has no article, as the delete takes the
    // article away at once and the ids are never used again; an article that
    // is back has no such row. So the article is enough.
    for item in &passed.deletes {
        match items::get(connection, *item) {
            Ok(_) => return Ok(true),
            Err(LibraryError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

// --- What waits in the outbox -----------------------------------------------

/// A row of the outbox.
struct Waiting {
    /// `None` for an action on no item, and for one whose item is gone.
    item: Option<ItemId>,
    /// `None` when the row cannot be read.
    action: Option<Action>,
}

impl Waiting {
    /// Whether it changes `field`, as far as anyone knows.
    fn changes(&self, field: Field) -> bool {
        self.action
            .as_ref()
            .is_none_or(|action| action.fields().contains(&field))
    }
}

/// Every row of the outbox.
fn waiting(connection: &Connection) -> Result<Vec<Waiting>, LibraryError> {
    read(connection, "SELECT item_id, action, data FROM outbox", [])
}

/// The articles that a row of the outbox deletes.
fn deleting(rows: &[Waiting]) -> Vec<ItemId> {
    rows.iter()
        .filter_map(|waiting| match waiting.action {
            Some(Action::Delete { item, .. }) => Some(item),
            _ => None,
        })
        .collect()
}

/// The rows of the outbox about the bookmark `id`.
fn waiting_for(connection: &Connection, id: BookmarkId) -> Result<Vec<Waiting>, LibraryError> {
    read(
        connection,
        "SELECT item_id, action, data FROM outbox WHERE remote_id = ?1",
        [id],
    )
}

fn read(
    connection: &Connection,
    query: &str,
    parameters: impl rusqlite::Params,
) -> Result<Vec<Waiting>, LibraryError> {
    let mut statement = connection.prepare_cached(query)?;
    let rows = statement.query_map(parameters, |row| {
        let (action, data): (String, String) = (row.get(1)?, row.get(2)?);
        Ok(Waiting {
            item: row.get(0)?,
            action: Action::decode(&action, &data).ok(),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// --- The bookmarks ----------------------------------------------------------

/// Deletes the items of these bookmarks, with their text, and says how many.
///
/// One with a save in the queue stays: the user saved its URL again here, and
/// the save makes another bookmark. A bookmark with no item, as its delete
/// waits in the queue, is passed over.
fn remove(
    transaction: &Transaction<'_>,
    gone: &[BookmarkId],
) -> Result<(Changes, Passed), LibraryError> {
    let mut changes = Changes::default();
    let mut passed = Passed::default();
    for id in gone {
        let Some(item) = items::find_by_remote_id(transaction, *id)? else {
            if waiting_for(transaction, *id)?.iter().any(deletes) {
                passed.bookmarks.push(*id);
            }
            continue;
        };
        let saved = waiting_for(transaction, *id)?.iter().any(|waiting| {
            matches!(
                waiting.action,
                None | Some(Action::Save { .. } | Action::Upload { .. })
            )
        });
        if !saved {
            items::delete(transaction, item.id)?;
            changes.removed += 1;
        }
    }
    Ok((changes, passed))
}

/// Stores these bookmarks with their tags, as the table of the module says.
fn store(
    transaction: &Transaction<'_>,
    bookmarks: &[Bookmark],
) -> Result<(Changes, Passed), LibraryError> {
    let mut changes = Changes::default();
    let mut passed = Passed::default();
    for bookmark in bookmarks {
        let waiting = waiting_for(transaction, bookmark.id)?;
        if waiting.iter().any(deletes) {
            passed.bookmarks.push(bookmark.id);
            continue;
        }
        let stays = |field| waiting.iter().any(|waiting| waiting.changes(field));

        let here = items::find_by_remote_id(transaction, bookmark.id)?;
        let mut item = new_item(transaction, bookmark, &mut passed)?;
        if let Some(here) = &here {
            keep(&mut item, here, stays);
        }
        let (id, upserted) = items::upsert(transaction, &item)?;
        if here.is_some_and(|here| item.url.is_some() && item.url != here.url) {
            content::unmark_unavailable(transaction, id)?;
        }
        let tagged = !stays(Field::Tags) && {
            let tags = tags::mirror_bookmark(transaction, &bookmark.tags)?;
            tags::set_for_item(transaction, id, &tags)?
        };
        match upserted {
            Upserted::Inserted => changes.added += 1,
            Upserted::Updated => changes.changed += 1,
            Upserted::Unchanged => changes.changed += usize::from(tagged),
        }
    }
    Ok((changes, passed))
}

/// Whether a row of the queue deletes its bookmark: it was deleted here. A row
/// that cannot be read may be a delete too.
fn deletes(waiting: &Waiting) -> bool {
    matches!(waiting.action, None | Some(Action::Delete { .. }))
}

/// The item of `bookmark`, as the server has it.
fn new_item(
    connection: &Connection,
    bookmark: &Bookmark,
    passed: &mut Passed,
) -> Result<NewItem, LibraryError> {
    let folder = match bookmark.folder_id {
        // Not in the library when it was made after the list was read, or when
        // its deletion waits: the item is then in no folder.
        Some(folder) => {
            let folder = folders::by_remote_id(connection, folder)?.map(|folder| folder.id);
            if folder.is_none() {
                passed.folders.extend(bookmark.folder_id);
            }
            folder
        }
        None => None,
    };
    Ok(NewItem {
        remote_id: Some(bookmark.id),
        url: present(bookmark.url.as_ref()),
        title: present(bookmark.title.as_ref()),
        author: present(bookmark.author.as_ref()),
        description: present(bookmark.description.as_ref()),
        image_url: present(bookmark.image.as_ref()),
        folder_id: folder,
        archived: bookmark.archived,
        liked: bookmark.liked,
        progress: progress(bookmark),
        published_at: bookmark.pubtime,
        ..NewItem::new(Origin::Instapaper, Residence::Instapaper, bookmark.time)
    })
}

/// A text that says something: a blank one would erase what the library has.
fn present(text: Option<&String>) -> Option<String> {
    text.filter(|text| !text.trim().is_empty()).cloned()
}

/// How far the reader has got, within what the library takes.
///
/// The reference does not say what the API sends of an article that was never
/// opened: a 0 at the time of the save, or at no time, is no progress.
fn progress(bookmark: &Bookmark) -> Option<Progress> {
    let remote::Progress {
        percentage,
        timestamp,
    } = bookmark.progress;
    let unread =
        percentage <= 0.0 && (timestamp == bookmark.time || timestamp <= Timestamp::UNIX_EPOCH);
    (percentage.is_finite() && !unread).then(|| Progress {
        percentage: percentage.clamp(0.0, 1.0),
        timestamp,
    })
}

/// Leaves in `item` what is `here`, for the fields that an action changed and
/// Instapaper does not have yet. The progress has no need: the later time wins.
fn keep(item: &mut NewItem, here: &Item, stays: impl Fn(Field) -> bool) {
    if stays(Field::Place) {
        item.archived = here.archived;
        item.folder_id = here.folder_id;
    }
    if stays(Field::SavedAt) {
        item.saved_at = here.saved_at;
    }
    if stays(Field::Liked) {
        item.liked = here.liked;
    }
}

#[cfg(test)]
mod tests;
