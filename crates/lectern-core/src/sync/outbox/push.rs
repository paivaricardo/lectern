// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The push: sends the queue to Instapaper, and writes what it answers.
//!
//! # One pass
//!
//! [`push`] goes over the queue once, in the order of the ids. A row that
//! cannot go now is passed over, and stops only those that need it:
//!
//! | The row                    | waits for                                     |
//! | -------------------------- | --------------------------------------------- |
//! | any                        | its `not_before`                              |
//! | on an item                 | the save of the item, for the bookmark's id   |
//! | a move to a folder         | the creation of the folder                    |
//! | the order of the folders   | the creations queued before it                |
//! | the rename of a tag        | the creation of the tag                       |
//! | a save or an upload        | an older delete of the same article           |
//! | one of them sent before    | a whole pull, which may bring its bookmark    |
//!
//! None of it is stored: the push works it out from the queue, so a row goes
//! as soon as what it waited for is gone, whatever became of it. And what a
//! row needs was queued before it, so one pass is enough.
//!
//! A push never deletes an article that is in the library. A bookmark that a
//! save is answered with, and that another article has, stays with that one,
//! and the delete of it, of the article that was deleted, does not go out. A
//! known limit: an article that the user deleted may be back, brought by a pull
//! under another address, when the save of it had arrived and no answer came.
//!
//! A known limit: a tag that goes by its name alone, in a request whose answer is
//! lost, may be on the bookmark by that name. A rename of the tag before the next
//! try leaves the old name there, and the next pull brings it as another tag.
//!
//! The transaction that writes an answer also chooses the next request, and
//! asks each time whether the account is still the one of the client and the
//! switch is still on. What an answer says is written only for the rows that
//! are still there: the others were undone, or took a newer form, while it was
//! on its way.
//!
//! # Sent, with no answer known
//!
//! A save, an upload, a creation, a delete, a move, a like and the tags are
//! marked (`sent_at`) before they leave, so that a push cut short at any point,
//! or an answer that never came, is told from a request that never left. The
//! next push looks before it sends a save, an upload or a creation again: for
//! the bookmark that a whole pull brought, or for the name in the list of the
//! folders or of the tags. A delete goes again as it is,
//! since a bookmark that is gone is a 400. A move, a like and the tags say how a
//! thing is to be, so they go again as they are too: their mark is for the undo,
//! which takes a row out of the queue only if it surely never left
//! ([`untrace`](super::untrace)). The others have no mark.
//!
//! # The failures
//!
//! | The answer                           | What becomes of the row             |
//! | ------------------------------------ | ----------------------------------- |
//! | 401                                  | it stays; [`Stopped::TokenRefused`] |
//! | 403, the application is suspended    | it stays; [`Stopped::Suspended`]    |
//! | no name, no connection, no TLS       | it stays; [`Stopped::Offline`]      |
//! | 429                                  | put off for as long as the server   |
//! |                                      | says; [`Stopped::RateLimited`]      |
//! | 5xx, 408, no answer in time, a       | put off, a minute and then twice as |
//! | broken one, or one it cannot read on | long each time, up to six hours; at |
//! | a save or a list                     | the second, [`Stopped::Failing`]    |
//! | the same for the tenth time, if a    | refused, [`Refusal::Failing`]       |
//! | whole pull ended after the failure   |                                     |
//! | before the last                      |                                     |
//! | 400 and other 4xx on a save          | put off four hours, twice; then     |
//! |                                      | refused                             |
//! | 400 on a creation, the rename of a   | the list of the account tells       |
//! | tag, or tags known by their ids      | whether it is refused               |
//! | 400 on a delete                      | done: it was already deleted        |
//! | one it cannot read on the others     | done, with a complete pull          |
//! | 403 on an upload, a file of another  | refused                             |
//! | kind or too large, any other 4xx     |                                     |
//!
//! A stop for a 429, or for the second failure of a push, puts the whole queue
//! off: nothing goes before the wait of the stop, which is [`Pushed::next`]. The
//! rows that go first are the same each time, so the wait of a stop that comes
//! after another grows, up to six hours. A 429 is also written to
//! `sync_state.paused_until` (with the cap of a day; a time further ahead than
//! that is of a clock that was corrected, and does not count), so that a push that
//! starts before it is over, whatever started it, makes no request and answers
//! with the time left, and a row added meanwhile waits too. The account owns it:
//! connecting, replacing or disconnecting clears it, a complete pull does not.
//!
//! The tenth failure refuses a row only if something went through since it
//! began to fail: a whole pull that ended after the failure before the last.
//! Without it, the server may be down, and a row is no worse than the others.
//!
//! A row that is refused leaves with a complete pull, which puts back what the
//! server has, and with a [`Notice`]. A refused save or upload loses no
//! article: it stays, only in Lectern ([`Notice::OnlyHere`]). So does a folder
//! or a tag that Instapaper does not take. An answer 429 counts for no
//! attempt, as it refuses everyone.
//!
//! A row that the library itself refuses to settle is put off as after a
//! failure, with nothing of it written, and the others go on. Only when the
//! database fails does the push end with an error.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction};

use super::queue::{self, RowId, Stored};
use super::{Action, Destination, QueuedTag};
use crate::instapaper::types::{
    self as remote, Bookmark, BookmarkId, BookmarkTags, FolderPosition, MoveTarget, SaveRequest,
    TagIdRef, TagName, TagRef, TagsRequest, UpdateRequest, UploadRequest, UserId,
};
use crate::instapaper::{ApiError, InstapaperApi};
use crate::library::connection::Library;
use crate::library::items::{self, Details, NewItem, Place};
use crate::library::types::{FolderId, Item, ItemId, Origin, Progress, Residence, TagId};
use crate::library::{content, folders, tags, LibraryError};
use crate::net::RequestFailure;
use crate::sync::{account, SyncError};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// The longest a row is put off, also when the server asks for more.
const LONGEST_WAIT: i64 = DAY;

/// The longest wait after a failure that the server puts no time to.
const LONGEST_BACKOFF: i64 = 6 * HOUR;

/// How long the push leaves Instapaper alone after a 429 that does not say.
const RATE_LIMIT_WAIT: i64 = 15 * MINUTE;

/// How many times a row fails before it is refused, if the rest goes through.
const ATTEMPTS: u32 = 10;

/// How many times Instapaper refuses a save before the article stays only
/// here, and the time between them: the page may have been down.
const SAVE_REFUSALS: u32 = 3;
const SAVE_REFUSED_WAIT: i64 = 4 * HOUR;

/// How many rows may fail in one push: the first may be the only one that
/// does, and the second says that Instapaper is down.
const FAILURES: u32 = 2;

/// How many times one push looks at the same row again.
const LOOKS: u32 = 3;

// --- What it answers --------------------------------------------------------

/// What came of a [`push`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pushed {
    /// How many actions reached Instapaper.
    pub sent: u64,
    /// How many are still in the queue.
    pub waiting: u64,
    /// When the next one that was put off may go.
    pub next: Option<Timestamp>,
    /// Why it stopped before the end of the queue, if it did.
    pub stopped: Option<Stopped>,
    /// Whether an article that was saved took its title, or another of its
    /// details, from the answer: the lists have to read it again.
    pub named: bool,
}

/// Why a [`push`] stopped before the end of the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// The switch is off, or the account of the client is not the one that is
    /// connected.
    NotSyncing,
    /// Instapaper cannot be reached.
    Offline,
    /// 401: the account needs a new token.
    TokenRefused,
    /// 403: Instapaper does not let Lectern in.
    Suspended,
    /// 429: too many requests.
    RateLimited,
    /// Instapaper is failing.
    Failing,
}

/// Something that the user should know, or that the screens follow.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    /// Two items were the same bookmark: `gone` is now `kept`.
    Merged { gone: ItemId, kept: ItemId },
    /// Instapaper did not take the article, which is now only in Lectern.
    /// [`send`](super::send) tries again.
    OnlyHere { item: ItemId, reason: Refusal },
    /// The same for a folder. Its articles on Instapaper left it.
    FolderOnlyHere { folder: FolderId },
    /// The same for a tag.
    TagOnlyHere { tag: TagId },
    /// Instapaper did not take another action. The next pull puts back what
    /// it has.
    Refused { action: Action, reason: Refusal },
    /// A row of the queue could not be read, as it is damaged or of another
    /// version of Lectern, and it was left out: what it asked is not done.
    /// `action` is the name that the row had.
    Unreadable { action: String },
}

/// Why an action was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Instapaper does not accept it.
    NotAccepted,
    /// What it is about is no longer on Instapaper.
    Gone,
    /// An upload needs a Premium account.
    NeedsPremium,
    /// Only plain text and Markdown files can be uploaded.
    UnsupportedFile,
    /// The file is larger than `limit` bytes.
    FileTooLarge { limit: u64 },
    /// It failed ten times, while the rest went through.
    Failing,
}

// --- The requests -----------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Request {
    Save(SaveRequest),
    Upload(UploadRequest),
    Move(BookmarkId, MoveTarget),
    Like(BookmarkId, bool),
    Progress(BookmarkId, remote::Progress),
    Tags(BookmarkId, TagsRequest),
    Delete(BookmarkId),
    CreateTag(String),
    RenameTag(remote::TagId, String),
    CreateFolder(String),
    DeleteFolder(remote::FolderId),
    ReorderFolders(Vec<FolderPosition>),
    /// Looks for the tag, or the folder, of the row; `refused` when Instapaper
    /// has just answered it with a 400.
    FindTags {
        refused: bool,
    },
    FindFolder {
        refused: bool,
    },
}

#[derive(Debug)]
enum Answer {
    Bookmark(Box<Bookmark>),
    BookmarkTags(BookmarkTags),
    Tag(remote::Tag),
    Tags(Vec<remote::Tag>),
    Folder(remote::Folder),
    Folders(Vec<remote::Folder>),
    /// Nothing that is not known already.
    Done,
}

impl Request {
    async fn send<A: InstapaperApi>(&self, api: &A) -> Result<Answer, ApiError> {
        let bookmark = |bookmark| Answer::Bookmark(Box::new(bookmark));
        match self {
            Self::Save(request) => api.save_bookmark(request).await.map(bookmark),
            Self::Upload(request) => api.upload_bookmark(request).await.map(bookmark),
            Self::Move(id, to) => api.move_bookmark(*id, *to).await.map(bookmark),
            Self::Like(id, true) => api.like_bookmark(*id).await.map(bookmark),
            Self::Like(id, false) => api.unlike_bookmark(*id).await.map(bookmark),
            Self::Progress(id, progress) => {
                let request = UpdateRequest {
                    progress: Some(*progress),
                    ..UpdateRequest::default()
                };
                api.update_bookmark(*id, &request).await.map(bookmark)
            }
            Self::Tags(id, request) => api
                .tag_bookmark(*id, request)
                .await
                .map(Answer::BookmarkTags),
            Self::Delete(id) => api.delete_bookmark(*id).await.map(|()| Answer::Done),
            Self::CreateTag(name) => api.create_tag(name).await.map(Answer::Tag),
            Self::RenameTag(id, name) => api.rename_tag(*id, name).await.map(Answer::Tag),
            Self::CreateFolder(title) => api.create_folder(title).await.map(Answer::Folder),
            Self::DeleteFolder(id) => api.delete_folder(*id).await.map(|()| Answer::Done),
            Self::ReorderFolders(order) => api.reorder_folders(order).await.map(|_| Answer::Done),
            Self::FindTags { .. } => api.list_tags().await.map(Answer::Tags),
            Self::FindFolder { .. } => api.list_folders().await.map(Answer::Folders),
        }
    }

    /// Whether it is marked before it leaves.
    fn is_marked(&self) -> bool {
        matches!(
            self,
            Self::Save(_)
                | Self::Upload(_)
                | Self::CreateTag(_)
                | Self::CreateFolder(_)
                | Self::Delete(_)
                | Self::DeleteFolder(_)
                | Self::Move(..)
                | Self::Like(..)
                | Self::Tags(..)
        )
    }
}

/// A request, and what its answer is about.
#[derive(Debug)]
struct Sending {
    request: Request,
    /// The row it is for.
    row: RowId,
    /// The other rows that it also sends.
    covered: Vec<RowId>,
    /// The tags that it names, and the names: they may change meanwhile.
    named: Vec<(TagId, String)>,
    /// What `sent_at` was before it.
    sent_at: Option<i64>,
    /// The same for the covered rows that were marked with it.
    marks: Vec<(RowId, Option<i64>)>,
}

impl Sending {
    fn new(request: Request, row: &Stored) -> Self {
        Self {
            request,
            row: row.id,
            covered: Vec::new(),
            named: Vec::new(),
            sent_at: row.sent_at,
            marks: Vec::new(),
        }
    }

    fn rows(&self) -> impl Iterator<Item = RowId> + '_ {
        std::iter::once(self.row).chain(self.covered.iter().copied())
    }

    /// The same rows, with another request.
    fn instead(self, request: Request) -> Self {
        Self { request, ..self }
    }
}

// --- The pass ---------------------------------------------------------------

/// What one push knows, and does not store.
#[derive(Debug)]
struct Pass {
    account: UserId,
    /// The last row it looked at.
    after: RowId,
    sent: u64,
    failures: u32,
    /// The latest time that a row was put off to in this push, which is how long
    /// a stop for failures or for a 429 lasts.
    until: i64,
    /// Until when a 429 of this push, or one before it, asks to be left alone.
    paused: i64,
    looks: HashMap<RowId, u32>,
    /// Tags that the account has no more.
    gone_tags: HashSet<remote::TagId>,
    /// What [`Pushed::named`] says.
    named: bool,
}

/// What follows an answer.
#[derive(Debug)]
enum Then {
    /// The next row.
    GoOn,
    /// The same row, as it is now.
    Again,
    Send(Box<Sending>),
    Stop(Stopped),
}

/// Sends what the queue has to the account of `api`, which is `account`.
///
/// It runs alone: never two at once, nor one during a pull. `clock` gives the
/// time. `notice` is called as each [`Notice`] happens, once it is in the
/// library, so a push that is dropped in the middle has already told what it
/// did.
///
/// A failure of Instapaper is in [`Pushed::stopped`], never an error. The
/// error is of the library alone, and the rows not answered are still there.
pub async fn push<A>(
    library: &Library,
    api: &A,
    account: UserId,
    clock: impl Fn() -> Timestamp + Send,
    mut notice: impl FnMut(Notice) + Send,
) -> Result<Pushed, SyncError>
where
    A: InstapaperApi,
{
    let mut pass = Pass {
        account,
        after: 0,
        sent: 0,
        failures: 0,
        until: 0,
        paused: 0,
        looks: HashMap::new(),
        gone_tags: HashSet::new(),
        named: false,
    };
    let mut answered = None;
    loop {
        let now = clock();
        let turn = library
            .call(move |connection| turn(connection, pass, answered, now))
            .await?;
        turn.notices.into_iter().for_each(&mut notice);
        pass = turn.pass;
        match turn.next {
            Next::Send(sending) => {
                let answer = sending.request.send(api).await;
                answered = Some((*sending, answer));
            }
            Next::End(pushed) => return Ok(pushed),
        }
    }
}

struct Turn {
    pass: Pass,
    notices: Vec<Notice>,
    next: Next,
}

enum Next {
    Send(Box<Sending>),
    End(Pushed),
}

/// Writes an answer and chooses the next request, in one transaction.
fn turn(
    connection: &mut Connection,
    mut pass: Pass,
    answered: Option<(Sending, Result<Answer, ApiError>)>,
    now: Timestamp,
) -> Result<Turn, LibraryError> {
    let mut transaction = connection.transaction()?;
    let mut notices = Vec::new();
    let mut then = Then::GoOn;
    if account::account(&transaction)? != Some(pass.account) {
        // The answer, if any, is of an account that is not here any more. One
        // that is only disconnected is still that of the library.
        then = Then::Stop(Stopped::NotSyncing);
    } else if let Some((sending, answer)) = answered {
        let row = sending.row;
        let settled = guarded(&mut transaction, &mut notices, |transaction, notices| {
            settle(transaction, &mut pass, sending, answer, now, notices)
        })?;
        if let Some(settled) = settled {
            then = settled;
        } else {
            set_aside(&mut transaction, row, now, &mut notices)?;
        }
        if matches!(then, Then::Again) {
            then = look_again(&mut transaction, &mut pass, row, now, &mut notices)?;
        }
    }
    if !matches!(then, Then::Stop(_)) && !account::is_syncing(&transaction)? {
        then = Then::Stop(Stopped::NotSyncing);
    }
    if pass.after == 0 && !matches!(then, Then::Stop(_)) {
        // A 429 asked Lectern to leave Instapaper alone: nothing is sent, whatever
        // started the push, and the rows that were added meanwhile wait too.
        if let Some(until) = account::paused_until(&transaction, now.as_second(), LONGEST_WAIT)? {
            pass.until = until;
            pass.paused = until;
            then = Then::Stop(Stopped::RateLimited);
        } else {
            notices.extend(meet_bookmarks(&mut transaction, false)?);
        }
    }
    // Only a 429 sets it, and it ends the pass.
    if pass.paused > now.as_second() {
        account::pause_until(&transaction, pass.paused)?;
    }
    if matches!(then, Then::Stop(Stopped::Failing | Stopped::RateLimited))
        && pass.until > now.as_second()
    {
        // Instapaper does not take requests now, whatever they are: nothing goes
        // before the wait of the stop, so that the next push finds the same rows
        // as the first to ask, and the wait grows with them.
        queue::postpone_all(&transaction, pass.until)?;
    }
    let (sending, stopped) = match then {
        Then::Stop(stopped) => (None, Some(stopped)),
        Then::Send(sending) => (Some(*sending), None),
        Then::GoOn | Then::Again => (next(&mut transaction, &mut pass, now, &mut notices)?, None),
    };
    let next = match sending {
        Some(mut sending) => {
            if sending.request.is_marked() {
                queue::set_sent(&transaction, sending.row, Some(now.as_second()))?;
            }
            if matches!(sending.request, Request::Tags(..)) {
                for id in sending.covered.clone() {
                    if let Some(row) = queue::get(&transaction, id)? {
                        sending.marks.push((id, row.sent_at));
                        queue::set_sent(&transaction, id, Some(now.as_second()))?;
                    }
                }
            }
            Next::Send(Box::new(sending))
        }
        None => Next::End(report(&transaction, &pass, stopped, now)?),
    };
    transaction.commit()?;
    Ok(Turn {
        pass,
        notices,
        next,
    })
}

/// Does what is about one row. `None` when the library refuses it: what it did
/// is undone, and the other rows go on. A failure of the database itself, such
/// as a full disk, is an error.
fn guarded<T>(
    transaction: &mut Transaction<'_>,
    notices: &mut Vec<Notice>,
    work: impl FnOnce(&mut Transaction<'_>, &mut Vec<Notice>) -> Result<T, LibraryError>,
) -> Result<Option<T>, LibraryError> {
    let told = notices.len();
    transaction.execute_batch("SAVEPOINT one_row")?;
    match work(transaction, notices) {
        Ok(done) => {
            transaction.execute_batch("RELEASE one_row")?;
            Ok(Some(done))
        }
        Err(error) if is_of_the_row(error) => {
            tracing::warn!(%error, "the library refused a row of the outbox");
            transaction.execute_batch("ROLLBACK TO one_row; RELEASE one_row")?;
            notices.truncate(told);
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Whether the same would go well with another row. A failure of the database
/// itself does not: a full disk, a file that cannot be read, a connection that
/// is closed. (The constraint codes of SQLite never get here as `Sqlite`: the
/// library says `Duplicate`, `NotFound` or `Statement` for them.)
fn is_of_the_row(error: LibraryError) -> bool {
    match error {
        LibraryError::Sqlite { .. } | LibraryError::Closed | LibraryError::Migration => false,
        LibraryError::NotFound
        | LibraryError::Duplicate
        | LibraryError::LocalFolder
        | LibraryError::RemoteFolder
        | LibraryError::InvalidData
        | LibraryError::Statement => true,
    }
}

/// Puts off a row that the library refused, as after a failure. One that it
/// does not even let go is put off all the same: it stops no other.
fn set_aside(
    transaction: &mut Transaction<'_>,
    row: RowId,
    now: Timestamp,
    notices: &mut Vec<Notice>,
) -> Result<(), LibraryError> {
    let done = guarded(transaction, notices, |transaction, notices| {
        put_off(transaction, &[row], None, now, notices).map(drop)
    })?;
    if done.is_none() {
        queue::put_off(
            transaction,
            row,
            ATTEMPTS,
            now.as_second() + LONGEST_BACKOFF,
        )?;
    }
    Ok(())
}

/// The time of the next row that is put off.
pub(super) const NEXT_TIME: &str = "SELECT min(not_before) FROM outbox WHERE not_before > ?1";

fn report(
    connection: &Connection,
    pass: &Pass,
    stopped: Option<Stopped>,
    now: Timestamp,
) -> Result<Pushed, LibraryError> {
    // Two queries, on indexes: a row with a file keeps its other columns behind
    // the 5 MB of the file, which one that reads them has to go through.
    let waiting: i64 = connection.query_row("SELECT count(*) FROM outbox", [], |row| row.get(0))?;
    let next: Option<i64> = connection.query_row(NEXT_TIME, [now.as_second()], |row| row.get(0))?;
    // A stop for a 429 is as long as it says, for the rows that were there and for
    // those that come.
    let next = if pass.paused > now.as_second() {
        Some(pass.paused)
    } else {
        next
    };
    Ok(Pushed {
        sent: pass.sent,
        waiting: waiting.unsigned_abs(),
        next: next
            .map(Timestamp::from_second)
            .transpose()
            .map_err(|_| LibraryError::InvalidData)?,
        stopped,
        named: pass.named,
    })
}

/// Goes back to a row that the answer changed, but not for ever: one that
/// comes back too often is put off, as after a failure.
fn look_again(
    transaction: &mut Transaction<'_>,
    pass: &mut Pass,
    row: RowId,
    now: Timestamp,
    notices: &mut Vec<Notice>,
) -> Result<Then, LibraryError> {
    let looks = pass.looks.entry(row).or_default();
    *looks += 1;
    if *looks > LOOKS {
        put_off(transaction, &[row], None, now, notices)?;
    } else {
        pass.after = row - 1;
    }
    Ok(Then::GoOn)
}

// --- The next request -------------------------------------------------------

/// What the push does with a row.
enum Plan {
    Send(Box<Sending>),
    Wait,
    /// Instapaper has it already, in another way: the row leaves.
    Leave,
    /// There is nothing to send, and Instapaper did not get it: the row leaves
    /// with a complete pull.
    Drop,
    /// An article that cannot be sent: it stays only here, and its row leaves.
    KeepHere(ItemId),
}

/// The next request of the pass, or `None` at the end of the queue.
fn next(
    transaction: &mut Transaction<'_>,
    pass: &mut Pass,
    now: Timestamp,
    notices: &mut Vec<Notice>,
) -> Result<Option<Sending>, LibraryError> {
    while let Some(row) = queue::first_due(transaction, pass.after, now, LONGEST_WAIT)? {
        pass.after = row.id;
        let looked = guarded(transaction, notices, |transaction, notices| {
            look_at(transaction, pass, &row, now, notices)
        })?;
        match looked {
            Some(None) => {}
            Some(Some(sending)) => return Ok(Some(sending)),
            None => set_aside(transaction, row.id, now, notices)?,
        }
    }
    Ok(None)
}

/// The request of a row, if it has one to send now.
fn look_at(
    transaction: &mut Transaction<'_>,
    pass: &Pass,
    row: &Stored,
    now: Timestamp,
    notices: &mut Vec<Notice>,
) -> Result<Option<Sending>, LibraryError> {
    let Some(action) = &row.action else {
        tracing::warn!("a row of the outbox could not be read, and left it");
        drop_unreadable(transaction, row, notices)?;
        return Ok(None);
    };
    match plan(transaction, pass, row, action, now)? {
        Plan::Send(sending) => return Ok(Some(*sending)),
        Plan::Wait => {}
        Plan::Leave => {
            queue::remove(transaction, row.id)?;
        }
        Plan::Drop => {
            queue::remove(transaction, row.id)?;
            account::request_complete_pull(transaction)?;
        }
        Plan::KeepHere(item) => {
            // Its row goes with the others of the article.
            account::request_complete_pull(transaction)?;
            keep_here(transaction, item, Refusal::NotAccepted, notices)?;
        }
    }
    Ok(None)
}

/// A row that is damaged, or of another version of Lectern. An item that it
/// would have sent is not lost: it stays, only here.
fn drop_unreadable(
    transaction: &mut Transaction<'_>,
    row: &Stored,
    notices: &mut Vec<Notice>,
) -> Result<(), LibraryError> {
    queue::remove(transaction, row.id)?;
    account::request_complete_pull(transaction)?;
    if let Some(item) = row.item_id {
        let item = items::get(transaction, item)?;
        if item.remote_id.is_none() && queue::save_of(transaction, item.id)?.is_none() {
            return keep_here(transaction, item.id, Refusal::NotAccepted, notices);
        }
    }
    notices.push(Notice::Unreadable {
        action: row.name().to_owned(),
    });
    Ok(())
}

fn plan(
    transaction: &Transaction<'_>,
    pass: &Pass,
    row: &Stored,
    action: &Action,
    now: Timestamp,
) -> Result<Plan, LibraryError> {
    let request = match action {
        Action::Save { item, .. } | Action::Upload { item, .. } => {
            return plan_save(transaction, row, action, *item, now);
        }
        Action::AddTag { .. } | Action::RemoveTag { .. } => {
            return plan_tags(transaction, pass, row);
        }
        Action::Move { item, to } => {
            let Some(bookmark) = row.remote_id else {
                return without_bookmark(transaction, *item);
            };
            match target(transaction, *to)? {
                Some(target) => Request::Move(bookmark, target),
                None => return Ok(Plan::Wait),
            }
        }
        Action::Like { item, liked } => match row.remote_id {
            Some(bookmark) => Request::Like(bookmark, *liked),
            None => return without_bookmark(transaction, *item),
        },
        Action::Progress { item, progress } => match row.remote_id {
            Some(bookmark) => Request::Progress(bookmark, *progress),
            None => return without_bookmark(transaction, *item),
        },
        Action::Delete { item, .. } => match row.remote_id {
            Some(bookmark) => Request::Delete(bookmark),
            None => return without_bookmark(transaction, *item),
        },
        Action::CreateTag { tag } => {
            let known = match local_tag(transaction, tag)? {
                Some(known) if known.remote_id.is_none() => known,
                _ => return Ok(Plan::Leave),
            };
            if row.sent_at.is_some() {
                Request::FindTags { refused: false }
            } else {
                // The name it goes out with, to look for it later.
                let tag = queue::queued(&known);
                queue::rewrite(transaction, row.id, &Action::CreateTag { tag })?;
                Request::CreateTag(known.name)
            }
        }
        Action::RenameTag { tag } => match local_tag(transaction, tag)? {
            Some(known) => match known.remote_id {
                Some(id) => {
                    let named = vec![(known.id, known.name.clone())];
                    let request = Request::RenameTag(id, known.name);
                    return Ok(Plan::Send(Box::new(Sending {
                        named,
                        ..Sending::new(request, row)
                    })));
                }
                None if makes_tag(transaction, known.id)? => return Ok(Plan::Wait),
                None => return Ok(Plan::Drop),
            },
            None => return Ok(Plan::Drop),
        },
        Action::CreateFolder { folder } => match found(folders::get(transaction, *folder))? {
            Some(folder)
                if folder.residence == Residence::Instapaper && folder.remote_id.is_none() =>
            {
                if row.sent_at.is_some() {
                    Request::FindFolder { refused: false }
                } else {
                    Request::CreateFolder(folder.title)
                }
            }
            _ => return Ok(Plan::Leave),
        },
        Action::DeleteFolder { remote_id, .. } => match remote_id {
            Some(id) => Request::DeleteFolder(*id),
            None => Request::FindFolder { refused: false },
        },
        Action::ReorderFolders {} => {
            let creations = queue::named(transaction, "create_folder")?;
            if creations.iter().any(|creation| creation.id < row.id) {
                return Ok(Plan::Wait);
            }
            let order: Vec<FolderPosition> = folders::list(transaction)?
                .into_iter()
                .filter_map(|folder| {
                    folder.remote_id.map(|folder_id| FolderPosition {
                        folder_id,
                        position: folder.position,
                    })
                })
                .collect();
            if order.is_empty() {
                return Ok(Plan::Leave);
            }
            Request::ReorderFolders(order)
        }
    };
    Ok(Plan::Send(Box::new(Sending::new(request, row))))
}

/// A row with no bookmark waits for the save of its item.
fn without_bookmark(connection: &Connection, item: ItemId) -> Result<Plan, LibraryError> {
    Ok(if queue::save_of(connection, item)?.is_some() {
        Plan::Wait
    } else {
        Plan::Drop
    })
}

/// Where a move goes on Instapaper; `None` while its folder has no id there. A
/// folder that is gone, or that is only here, sent its articles to To Read.
fn target(connection: &Connection, to: Destination) -> Result<Option<MoveTarget>, LibraryError> {
    let folder = match to {
        Destination::Inbox => return Ok(Some(MoveTarget::Home)),
        Destination::Archive => return Ok(Some(MoveTarget::Archive)),
        Destination::Folder(folder) => found(folders::get(connection, folder))?,
    };
    Ok(match folder {
        Some(folder) if folder.residence == Residence::Instapaper => {
            folder.remote_id.map(MoveTarget::Folder)
        }
        _ => Some(MoveTarget::Home),
    })
}

/// The tag of a row, as the library has it now: by its id, or by its name once
/// it became one with another.
fn local_tag(
    connection: &Connection,
    tag: &QueuedTag,
) -> Result<Option<crate::library::types::Tag>, LibraryError> {
    match found(tags::get(connection, tag.id))? {
        Some(known) => Ok(Some(known)),
        None => tags::find_by_name(connection, &tag.name),
    }
}

/// Whether the tag of a rename got another name while the request was on its
/// way. The row, which holds the last name, is still to be sent then, whatever
/// the answer was: that one is about the name before.
fn is_renamed_again(
    connection: &Connection,
    sending: &Sending,
    action: &Action,
) -> Result<bool, LibraryError> {
    let Action::RenameTag { tag } = action else {
        return Ok(false);
    };
    let known = local_tag(connection, tag)?;
    Ok(known.is_some_and(|known| {
        let sent = sending.named.iter().find(|(id, _)| *id == known.id);
        sent.is_some_and(|(_, name)| *name != known.name)
    }))
}

/// Whether a row in the queue is still to give the tag its id.
fn makes_tag(connection: &Connection, tag: TagId) -> Result<bool, LibraryError> {
    for name in ["create_tag", "add_tag"] {
        for row in queue::named(connection, name)? {
            if let Some(Action::CreateTag { tag: queued } | Action::AddTag { tag: queued, .. }) =
                row.action
            {
                if queued.id == tag {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// `None` for what is not in the library.
fn found<T>(result: Result<T, LibraryError>) -> Result<Option<T>, LibraryError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(LibraryError::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The save of an item, with its place and its tags.
fn plan_save(
    transaction: &Transaction<'_>,
    row: &Stored,
    action: &Action,
    id: ItemId,
    now: Timestamp,
) -> Result<Plan, LibraryError> {
    let item = found(items::get(transaction, id))?;
    if item
        .as_ref()
        .is_some_and(|item| item.remote_id.is_some() || item.residence == Residence::Local)
    {
        return Ok(Plan::Leave);
    }
    let url = match (&item, action) {
        (Some(item), _) => item.url.clone(),
        (None, Action::Save { url, .. }) => url.clone(),
        (None, _) => None,
    };
    if let Some(sent_at) = row.sent_at {
        if !pulled_since(transaction, sent_at, now)? {
            return Ok(Plan::Wait);
        }
    }
    if waits_for_delete(transaction, row.id, id, url.as_deref())? {
        return Ok(Plan::Wait);
    }

    let mut covered = Vec::new();
    let mut named = Vec::new();
    let mut place = MoveTarget::Home;
    for other in queue::of_item(transaction, id)? {
        match other.action {
            Some(Action::Move { to, .. }) => {
                if let Some(target) = target(transaction, to)? {
                    place = target;
                    covered.push(other.id);
                }
            }
            Some(Action::AddTag { tag, .. }) => {
                // One that the account knows by another name goes by its id.
                let renamed = queue::named(transaction, "rename_tag")?.iter().any(|rename| {
                    matches!(&rename.action, Some(Action::RenameTag { tag: queued }) if queued.id == tag.id)
                });
                let here = local_tag(transaction, &tag)?;
                let id = here.as_ref().map_or(tag.id, |known| known.id);
                if !renamed && !rename_before(transaction, other.id, id)? {
                    let name = here.map_or(tag.name, |known| known.name);
                    named.push((tag.id, name));
                    covered.push(other.id);
                }
            }
            _ => {}
        }
    }
    let (folder_id, archived) = match place {
        MoveTarget::Home => (None, None),
        MoveTarget::Archive => (None, Some(true)),
        MoveTarget::Folder(folder) => (Some(folder), None),
    };
    let tag_names = named
        .iter()
        .map(|(_, name)| TagName { name: name.clone() })
        .collect();
    let request = if let Action::Upload { file_name, .. } = action {
        // A file that is not there to send: the article stays only here.
        let Some(bytes) = queue::attachment(transaction, row.id)? else {
            return Ok(Plan::KeepHere(id));
        };
        Request::Upload(UploadRequest {
            file_name: file_name.clone(),
            bytes,
            folder_id,
            archived,
            tags: tag_names,
        })
    } else {
        Request::Save(SaveRequest {
            url,
            title: item.and_then(|item| item.title),
            folder_id,
            archived,
            tags: tag_names,
            ..SaveRequest::default()
        })
    };
    Ok(Plan::Send(Box::new(Sending {
        covered,
        named,
        ..Sending::new(request, row)
    })))
}

/// Whether a whole pull ended after `sent_at`, so that a bookmark the save made
/// would be here. After a day without one, it counts as if it had; a time that
/// is still to come is of a clock that was put back.
fn pulled_since(
    connection: &Connection,
    sent_at: i64,
    now: Timestamp,
) -> Result<bool, LibraryError> {
    let now = now.as_second();
    let pulled = last_pull(connection)?.is_some_and(|pulled| pulled > sent_at);
    Ok(pulled || now - sent_at >= DAY || now < sent_at)
}

/// When the last whole pull ended.
pub(super) fn last_pull(connection: &Connection) -> Result<Option<i64>, LibraryError> {
    Ok(connection
        .query_row(
            "SELECT pulled_at FROM sync_state WHERE service = 'instapaper'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .flatten())
}

/// Whether an older delete of the same article, or of one with the same URL, is
/// still in the queue. If the save went first, Instapaper would answer it with
/// the old bookmark, and what that one had; or delete the article just saved.
///
/// The URLs are compared as they were stored, as [`items::find_by_url`] does.
/// When Instapaper knows one page by two URLs, the save does not wait: then
/// [`saved`] takes the delete out of the queue, but one already on its way could
/// still arrive after it.
fn waits_for_delete(
    connection: &Connection,
    save: RowId,
    item: ItemId,
    url: Option<&str>,
) -> Result<bool, LibraryError> {
    for row in queue::named(connection, "delete")? {
        if let Some(Action::Delete {
            item: deleted,
            url: deleted_url,
        }) = row.action
        {
            let of_it = deleted == item || (url.is_some() && deleted_url.as_deref() == url);
            if of_it && row.id < save {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A tag, as the rows of the queue on it are compared: by the id that Instapaper
/// gives it, or by the one of the library once it is resolved. Two rows that
/// name the tag in ways that differ, as after a pull joined two tags, are on
/// one tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    There(remote::TagId),
    Here(TagId),
}

/// A row on a tag of the item, with the tag as the library has it now.
struct OnTag<'a> {
    row: &'a Stored,
    action: &'a Action,
    tag: &'a QueuedTag,
    local: Option<crate::library::types::Tag>,
    /// Its id on Instapaper, if it has one.
    id: Option<remote::TagId>,
    which: Which,
}

/// Whether the rename of another tag, one that Instapaper has, is waiting in the
/// queue before the row: a tag that goes by its name could be the old name of
/// that one. The rename of a tag that Instapaper has not yet waits for the row
/// that makes it, and the row never waits for it.
fn rename_before(connection: &Connection, row: RowId, tag: TagId) -> Result<bool, LibraryError> {
    for rename in queue::named(connection, "rename_tag")? {
        let Some(Action::RenameTag { tag: queued }) = &rename.action else {
            continue;
        };
        if rename.id < row {
            let known = local_tag(connection, queued)?;
            if known.is_some_and(|known| known.id != tag && known.remote_id.is_some()) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// All the tags that an item gets and loses, in one request. Of the rows on one
/// tag the last one wins, whatever way each names it.
fn plan_tags(
    transaction: &Transaction<'_>,
    pass: &Pass,
    row: &Stored,
) -> Result<Plan, LibraryError> {
    let Some(item) = row.item_id else {
        return Ok(Plan::Drop);
    };
    let Some(bookmark) = row.remote_id else {
        return without_bookmark(transaction, item);
    };
    let rows = queue::of_item(transaction, item)?;
    let mut on_tags = Vec::new();
    for other in &rows {
        if other.id != row.id && other.not_before.is_some() {
            continue;
        }
        let Some(action @ (Action::AddTag { tag, .. } | Action::RemoveTag { tag, .. })) =
            &other.action
        else {
            continue;
        };
        let local = local_tag(transaction, tag)?;
        let id = local
            .as_ref()
            .and_then(|known| known.remote_id)
            .or(tag.remote_id);
        let which = id.map_or_else(
            || Which::Here(local.as_ref().map_or(tag.id, |known| known.id)),
            Which::There,
        );
        on_tags.push(OnTag {
            row: other,
            action,
            tag,
            local,
            id,
            which,
        });
    }
    let mut request = TagsRequest::default();
    let mut named = Vec::new();
    let mut covered = Vec::new();
    for (index, on) in on_tags.iter().enumerate() {
        let other = on.row;
        if on_tags[index + 1..]
            .iter()
            .any(|later| later.which == on.which)
        {
            // A later row on the same tag is the last word; this one leaves with
            // the request.
            if other.id != row.id {
                covered.push(other.id);
            }
            continue;
        }
        let id_there = on.id.filter(|id| !pass.gone_tags.contains(id));
        if matches!(on.action, Action::RemoveTag { .. }) {
            match (id_there, on.id) {
                (Some(id), _) => request.remove_tags.push(TagIdRef { id }),
                // The tag is gone from the account, and so from the bookmark.
                (None, Some(_)) if other.id == row.id => return Ok(Plan::Drop),
                (None, None) if other.id == row.id => {
                    let request = Request::FindTags { refused: false };
                    return Ok(Plan::Send(Box::new(Sending::new(request, row))));
                }
                (None, _) => continue,
            }
        } else if let Some(id) = id_there {
            request.add_tags.push(TagRef::Id(id));
        } else if rename_before(
            transaction,
            other.id,
            on.local.as_ref().map_or(on.tag.id, |known| known.id),
        )? {
            // By its name it could be a tag that a rename gives another name.
            if other.id == row.id {
                return Ok(Plan::Wait);
            }
            continue;
        } else {
            let name = on
                .local
                .as_ref()
                .map_or_else(|| on.tag.name.clone(), |known| known.name.clone());
            request.add_tags.push(TagRef::Name(name.clone()));
            named.push((on.tag.id, name));
        }
        // The row itself is always among them, and goes as the first of its own.
        if other.id != row.id {
            covered.push(other.id);
        }
    }
    Ok(Plan::Send(Box::new(Sending {
        covered,
        named,
        ..Sending::new(Request::Tags(bookmark, request), row)
    })))
}

mod answers;
mod failures;

pub use self::answers::after_pull;
pub(super) use self::answers::{folder_place, same_name};
use self::answers::{leave, meet_bookmarks, settle};
use self::failures::{keep_here, put_off, refuse, settle_failure};

#[cfg(test)]
mod tests {
    use super::answers::as_ours;
    use super::*;

    #[test]
    fn only_a_failure_of_the_row_is_of_the_row() {
        let of_the_row = [
            LibraryError::NotFound,
            LibraryError::Duplicate,
            LibraryError::LocalFolder,
            LibraryError::RemoteFolder,
            LibraryError::InvalidData,
            LibraryError::Statement,
        ];
        for error in of_the_row {
            assert!(is_of_the_row(error), "{error:?}");
        }
        // The database itself: a full disk, a broken file, a closed connection.
        let of_the_database = [
            LibraryError::Sqlite {
                code: rusqlite::ffi::SQLITE_FULL,
            },
            LibraryError::Sqlite {
                code: rusqlite::ffi::SQLITE_IOERR,
            },
            LibraryError::Sqlite {
                code: rusqlite::ffi::SQLITE_CONSTRAINT,
            },
            LibraryError::Closed,
            LibraryError::Migration,
        ];
        for error in of_the_database {
            assert!(!is_of_the_row(error), "{error:?}");
        }
    }

    #[test]
    fn names_are_the_same_without_the_case_of_ascii_letters_and_the_spaces_around_them() {
        assert!(same_name("Rust", "rust"));
        assert!(same_name(" Rust ", "RUST"));
        assert!(same_name("Rust\t", "Rust"));
        assert!(!same_name("Rust", "Rusty"));
        assert!(!same_name("Ru st", "Rust"));
    }

    #[test]
    fn a_percentage_that_instapaper_gives_outside_zero_to_one_is_not_believed() {
        let at = Timestamp::from_second(1_000).unwrap();
        let theirs = |percentage| remote::Progress {
            percentage,
            timestamp: at,
        };
        let percentage = |theirs| Some(as_ours(theirs).percentage);
        assert_eq!(percentage(theirs(1.7)), Some(1.0));
        assert_eq!(percentage(theirs(-0.2)), Some(0.0));
        assert_eq!(percentage(theirs(0.4)), Some(0.4));
        assert_eq!(as_ours(theirs(0.4)).timestamp, at);
    }
}
