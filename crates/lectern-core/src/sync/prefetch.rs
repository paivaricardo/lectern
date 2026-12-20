// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The prefetch of the text and the images of To Read and Favorites, from
//! Instapaper's parse or Lectern's own extraction, a few at a time; and one
//! item's, when an archived item opens. Written by TAR-059.
//!
//! # What is downloaded (DEC-055)
//!
//! Every item with no text that is not archived, in a folder or not, and every
//! favorite, archived or not: [`content::unfetched`] and [`images::unfetched`]
//! say which, and a favorite that was archived enters the next cycle. The rest
//! of the Archive is downloaded when it is opened, by [`Prefetcher::fetch_text`]
//! and [`Prefetcher::fetch_images`]. Nothing here deletes a text: archiving an
//! item that was downloaded keeps it.
//!
//! A text comes from the parse when the caller gives one ([`Parse`]) and the
//! item lives on Instapaper with a bookmark; from the page otherwise. With
//! the switch off or no account the caller gives none, and not a single call
//! reaches the API. `text.rs` has the rest of the choice, `policy.rs` what a
//! failure means, `pictures.rs` the images and the cache folder.
//!
//! # A cycle
//!
//! [`Prefetcher::run`] has two phases, the texts of all the items and then the
//! images of all of them, so that the whole library can be read offline
//! before the first picture is. Each reads its list a page at a time, with
//! the `after` of the last item of the page, to the end: the item that
//! failed stays in the list until the library is told to wait, and asking
//! for the first page again would bring the same failures for ever. The next
//! cycle begins from the start.
//!
//! - **A few at once.** [`AT_ONCE`] items are in flight, so at most that many
//!   requests to the API, and as many to the sites. The extraction and the
//!   conversion take the turns of [`HEAVY`], whatever the other work: the
//!   worst page takes seven seconds of processor and a hundred megabytes in
//!   the extraction, and a text of the largest size some two seconds and a
//!   gigabyte in the conversion (see their docs), and each of them keeps one
//!   thread of tokio's pool for blocking work. Several together would be a
//!   computer that does nothing else, so they queue; a hundred ordinary pages
//!   take less than a second in all.
//! - **One item's failure stops no other.** What is the account's does:
//!   a 401, a 402, a refusal, or no reply from Instapaper stops the parse
//!   for the cycle ([`ParseStop`]); a 429 does it for as long as the server
//!   said, even in the cycles that come, as it may be asked more than once.
//!   Nobody is charged for those: the item stays as it was. A request of the
//!   parse that ran out of time, or whose answer broke, is the item's: it may
//!   be the article that is too slow, and a timeout that stopped the parse
//!   would keep the newest item from ever reaching its page. But the third in
//!   a row, with no answer of Instapaper in between, is Instapaper's: the
//!   parse is left alone for the cycle ([`ParseStop::Unreachable`]), and the
//!   items of that run are not charged either, or a network that drops its
//!   packets would push every item to the page, which is not the text the
//!   apps of Instapaper show. The charge of an item that got no answer waits
//!   for what comes after it: an answer makes it the item's, and the end of
//!   the texts, with none, does too ([`Silence`]). The items that a stop
//!   spared are kept by the session, and the next cycle asks for them after
//!   all the pages: three articles that Instapaper never parses in time would
//!   otherwise be the first of every cycle and stop the parse for all the
//!   others, for as long as they stay at the top. If Instapaper is really
//!   down the others are silent too, and nothing changes. A full disk stops the
//!   images; a failure of the library ends the cycle ([`Stop`]), and a task
//!   that panicked does not: its item is put off like one that failed, and
//!   counted ([`Report::tasks_lost`]).
//! - **A failure that is the item's** is recorded in the library: a wait, or
//!   for what cannot be had, a mark that stops the tries (see `policy.rs`).
//!   A network failure of the page is the item's, and does not mark.
//! - **The report** says how it went. A cycle with a [`Stop`] or a
//!   [`ParseStop`] is not complete, and the caller does not take it for done.
//!
//! # When the future is dropped
//!
//! At any point, and the next cycle goes on. The work in flight is aborted
//! with it, but for what tokio cannot stop: the extraction, which ends and
//! throws its answer away, and a write to the library already queued, which
//! is one transaction, whole or not at all. The charges that wait for the end
//! of a run of silences are lost with it: those items are tried again.
//!
//! **The turn of the extraction comes back too soon.** The turn of the
//! conversion goes into its thread and comes back when the thread ends. The
//! extraction is `extract`'s own thread, which takes no turn and cannot be
//! stopped, and the turn is held by the future: if the future is dropped
//! during an extraction, the turn comes back before the extraction ends (some
//! seconds, and a hundred megabytes, at worst). A cycle begun at once can
//! then have more than [`HEAVY`] of them running together, for as long as the
//! old ones last. The text is stored with its
//! images pending in the same statement (a trigger of the library), so a
//! text that is there and images that are not leave the item among those of
//! the next cycle; and what is recorded after an image is one call, so that
//! an item whose images were downloaded and not told is downloaded again,
//! from the cache.
//!
//! # What the caller does (TAR-060)
//!
//! - One [`Prefetcher`] for the whole session, and no other with the same
//!   cache folder: the session is what remembers that a lost cache was
//!   handled, and what keeps a 429 in mind.
//! - [`run`](Prefetcher::run) after each pull, and at the start, when online,
//!   with a [`Parse`] only while the account is connected and the switch is
//!   on. The future is dropped before an account is connected, replaced or
//!   disconnected, as `account.rs` says of the sync cycle; a result that
//!   comes after still writes nothing for another account. Calls of `run`
//!   that do not drop the one before wait in a line, and each runs a whole
//!   cycle after the one before it: a caller that calls it after every pull
//!   and keeps the old futures queues cycles behind a long one. It drops the
//!   one that is on, which has older lists than the pull that comes, or leaves
//!   the call out while one is on.
//! - [`run_with`](Prefetcher::run_with) instead of `run` when a screen
//!   follows the cycle: it tells, item by item, the texts that were stored
//!   and the images that came ([`Arrival`]), as they do, and nothing of what
//!   was there already; and when the token of the account is refused, with
//!   [`Scope::OnlyHere`]: the texts of the items that live in Lectern alone,
//!   whose pages need no account, and the images of all of them.
//! - [`fetch_text`](Prefetcher::fetch_text) when an item without a text
//!   opens, then [`fetch_images`](Prefetcher::fetch_images) once it shows it.
//! - [`clean_cache`](Prefetcher::clean_cache) before a sync starts, with no
//!   [`run`](Prefetcher::run) or [`fetch_text`](Prefetcher::fetch_text) in
//!   course.
//! - What the page said of itself is kept only for the title and the author
//!   of an item that lives in Lectern alone and has none: the rest (a cover,
//!   a description, a date) is not, and an item on Instapaper has what its
//!   bookmark has. The text of a page that is a login or an error comes out
//!   as an article, as `extract.rs` says; `content.words` is what tells it
//!   apart.

mod pictures;
mod policy;
#[cfg(test)]
mod tests;
mod text;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};
use tokio::sync::{OnceCell, Semaphore};
use tokio::task::JoinSet;

use self::policy::{
    answer, backoff, cap, decide, decide_unanswered, kind, Answer, Decision, SILENCES,
};
use self::text::{Act, Check, Failure, Obtained, Target, Titles};
use crate::content::fetch::Fetcher;
use crate::content::images::ImageCache;
use crate::content::ContentError;
use crate::instapaper::types::UserId;
use crate::instapaper::{ApiError, BookmarksApi};
use crate::library::connection::Library;
use crate::library::types::{Content, ContentSource, ItemId, Residence};
use crate::library::{content, images, items, LibraryError};
use crate::sync::SyncError;

/// How many items are in flight at once.
pub const AT_ONCE: usize = 3;

/// How many extractions and conversions run at once.
pub const HEAVY: usize = 2;

/// How many items a page of the lists holds.
const PAGE: u32 = 20;

/// The account whose parse gives the text of the items that live on
/// Instapaper.
pub struct Parse<A> {
    /// The client of the account.
    pub api: Arc<A>,
    /// The account it belongs to, as `connected` reads it: the id of its
    /// user. A text is stored only while the library still has that account
    /// connected, with the switch on.
    pub account: UserId,
}

impl<A> Clone for Parse<A> {
    fn clone(&self) -> Self {
        Self {
            api: Arc::clone(&self.api),
            account: self.account,
        }
    }
}

/// Why the parse was left alone in a cycle: no item is to blame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseStop {
    /// 401: the token is no longer good, and the user connects again.
    Unauthorized,
    /// 402: the quota of the parser is used up.
    QuotaExhausted,
    /// Another refusal that no article escapes: the application is not
    /// allowed, or an endpoint is gone.
    Refused,
    /// The request did not reach Instapaper, or its answer did not come.
    Unreachable,
    /// 429: not before this time, which is never more than a day from now.
    RateLimited { until: Timestamp },
    /// The account is not the one the cycle began with, or the switch is off.
    AccountChanged,
}

/// Why a cycle ended before the end of its lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The library failed: reading a list or writing, which ends the cycle.
    Library(LibraryError),
    /// The cache folder could not be written, as when the disk is full: the
    /// rest of the images would fail alike.
    Cache(io::ErrorKind),
}

/// How a cycle went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Texts stored.
    pub texts_stored: u32,
    /// Texts that cannot be had, now marked so, with no more tries.
    pub texts_marked: u32,
    /// Texts that failed in a way that may pass: they wait.
    pub texts_postponed: u32,
    /// Items whose text was not tried or not written: it needs a parse that
    /// was stopped, it has nowhere to come from, or it changed meanwhile.
    pub texts_left: u32,
    /// Items whose images are all there, or cannot be had.
    pub images_done: u32,
    /// Items with an image that failed in a way that may pass: they wait.
    pub images_postponed: u32,
    /// Tasks of the cycle that ended without an answer, because they
    /// panicked (a bug, and logged as one): the cycle went on, and their
    /// items were put off like any that failed, so that one that repeats does
    /// not keep the older ones out.
    pub tasks_lost: u32,
    /// What stopped the parse, if anything did.
    pub parse_stopped: Option<ParseStop>,
    /// What ended the cycle early, if anything did.
    pub stopped: Option<Stop>,
}

impl Report {
    /// Whether every item of both lists was tried, the parse was never left
    /// alone and no task was lost: what failed for its own reason waits, and
    /// does not count against it.
    pub fn is_complete(&self) -> bool {
        self.stopped.is_none() && self.parse_stopped.is_none() && self.tasks_lost == 0
    }

    /// Keeps the first reason that ended the cycle.
    fn stop(&mut self, why: Stop) {
        self.stopped.get_or_insert(why);
    }

    /// Counts what the work for the text of an item came to.
    fn text_ended(&mut self, end: End) {
        match end {
            End::Stored => self.texts_stored += 1,
            End::Marked => self.texts_marked += 1,
            End::Postponed => self.texts_postponed += 1,
            End::Left => self.texts_left += 1,
            // Counted when its verdict comes: `Prefetcher::settle`.
            End::Held => {}
            End::Fatal(error) => self.stop(Stop::Library(error)),
        }
    }

    /// Counts what the work for the images of an item came to.
    fn ended(&mut self, end: pictures::End) {
        match end {
            pictures::End::Done => self.images_done += 1,
            pictures::End::Postponed => self.images_postponed += 1,
            pictures::End::Left => {}
            pictures::End::Stopped(kind) => self.stop(Stop::Cache(kind)),
            pictures::End::Fatal(error) => self.stop(Stop::Library(error)),
        }
    }
}

/// What opening an item with no text came to: [`Prefetcher::fetch_text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetched {
    /// The text is stored.
    Stored,
    /// The item had a text already, and it stays as it is.
    Had,
    /// There is no text to be had: Instapaper has none and the page gives
    /// none, or the item has no page. Nothing was marked.
    NoText,
    /// The item has no place to fetch from now: a private bookmark, with no
    /// account or the switch off.
    Nowhere,
    /// The item changed meanwhile, or is gone: nothing was written, and the
    /// screen reads the library again.
    Stale,
}

/// What [`Prefetcher::fetch_images`] came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pictures {
    /// Every image is in the cache, or cannot be had.
    Done,
    /// Some failed in a way that may pass: they wait for the next cycle, if
    /// the item is in one.
    Later,
}

/// What came of an item that was not in the library: [`Prefetcher::run_with`]
/// tells it, item by item, as it comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrival {
    /// Its text, stored.
    Text,
    /// At least one image of it, downloaded now and not there before.
    Images,
}

/// Which items a cycle takes the texts of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    /// Every item that has no text.
    #[default]
    All,
    /// Only the items that live in Lectern alone, which get their text from
    /// their page: what a cycle can do while the parse of Instapaper is
    /// not to be asked (its token is refused, or cannot be read), which
    /// would send the items of Instapaper to their pages and store as theirs
    /// a text that is not the one Instapaper counts the progress of. The
    /// images are every item's, whatever the scope: they come from the
    /// sites, and no account is asked. The items left out are not charged
    /// anything and keep their place in the lists; the report of such a
    /// cycle is of what it did, and does not say that the lists were done:
    /// the caller knows which scope it asked for.
    OnlyHere,
}

/// What a cycle calls when something arrives for an item: the item and what
/// came. It is called from the tasks of the cycle, once the library has what
/// came (for the text) or the file is in the cache (for the images), and it
/// must not wait: a screen that reads the item again is told by an event, and
/// does the reading elsewhere.
pub type Arrived = Arc<dyn Fn(ItemId, Arrival) + Send + Sync>;

/// What stops the work of a cycle, shared by the items in flight.
#[derive(Default)]
struct Flags {
    parse: Mutex<Option<ParseStop>>,
    silence: Mutex<Silence>,
    images_stopped: AtomicBool,
    /// Who is told of what arrives, if anyone.
    arrived: Option<Arrived>,
    /// Whose text the cycle takes.
    scope: Scope,
}

/// The requests of the parse that got no answer, and what each item that had
/// one is charged.
///
/// A request that runs out of time may be the fault of the article (the parse
/// takes long for a large one), and then it is the item's to count: the page
/// comes first after a few, and a text that Instapaper cannot give is had all
/// the same. But when it is Instapaper that does not answer, no article is to
/// blame, and charging each of them would push them all to the page, which is
/// not the text its apps show. What tells the two apart is what comes after:
/// an answer of Instapaper, to any request, says the silence before it was an
/// article's own; [`SILENCES`] in a row say it was Instapaper's.
///
/// So the charge of an item that got no answer waits for that, and three
/// items in flight at once may be in the same run. When the run is Instapaper's
/// none of them is charged: they stay as they were, and the next cycle tries
/// them. A cycle that ends with the run unsettled (no more items to ask)
/// charges them, as nothing says it was not theirs.
///
/// But three articles that are too slow, at the top of the list, look like an
/// Instapaper that is down in every cycle, and would be the first ones asked
/// in each, and stop the parse before the others. So the session keeps the
/// items that a stop spared ([`Session::keep_last`]), and a cycle asks for
/// them after all the pages: the others are had, and these are asked at the
/// end, where a stop costs nobody anything. They leave the set when they are
/// answered, charged or marked, and the set is trimmed to what the list still
/// has at the end of each whole walk, so it holds at most the items that wait
/// for a text. A stop spares them again, and then they go to the back of the
/// set, so what was spared the longest ago is asked first among them.
#[derive(Default)]
struct Silence {
    /// Requests that got no answer, with none from Instapaper between them.
    run: u32,
    /// The items of that run, whose charge waits for its end.
    held: Vec<Target>,
    /// The items that an answer came after: their charge is due.
    due: Vec<Target>,
    /// The items that were held when the run was taken for Instapaper's.
    spared: u32,
}

/// What a request that got no answer comes to for its item.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Quiet {
    /// Its charge waits for the end of the run.
    Held,
    /// It is the third, or came after it: Instapaper is silent, and the item
    /// is not to blame. The items that this spared are the ones that were
    /// held, and this one if it has a charge of its own: the next cycle asks
    /// for them last.
    Spared(Vec<ItemId>),
}

/// What the silences settled: [`Flags::settled`].
#[derive(Debug, Default)]
struct Settled {
    /// The items to charge.
    due: Vec<Target>,
    /// The items that were not charged, for Instapaper did not answer.
    spared: u32,
}

impl Flags {
    /// Whether anyone is told of what arrives.
    fn listens(&self) -> bool {
        self.arrived.is_some()
    }

    /// Tells that `what` arrived for `item`, if anyone listens.
    fn arrive(&self, item: ItemId, what: Arrival) {
        if let Some(arrived) = &self.arrived {
            arrived(item, what);
        }
    }

    /// Records that the parse is left alone: the first reason stays.
    fn stop_parse(&self, why: ParseStop) {
        let mut stopped = self.parse.lock().unwrap_or_else(PoisonError::into_inner);
        stopped.get_or_insert(why);
    }

    fn parse_stop(&self) -> Option<ParseStop> {
        *self.parse.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn silence(&self) -> std::sync::MutexGuard<'_, Silence> {
        self.silence.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Instapaper answered, with anything: the items held for the silence
    /// before it had it of their own, and their charge is due.
    fn heard(&self) {
        let mut silence = self.silence();
        silence.run = 0;
        let held = std::mem::take(&mut silence.held);
        silence.due.extend(held);
    }

    /// A request of the parse got no answer. `item` is the one whose failure
    /// it is to count, if it is: not when the page failed first, and the item
    /// is charged for the page. At the third request in a row Instapaper is
    /// left alone for the cycle, and what was held is not charged.
    fn silent(&self, item: Option<&Target>) -> Quiet {
        let mut silence = self.silence();
        silence.run += 1;
        if silence.run < SILENCES {
            silence.held.extend(item.cloned());
            return Quiet::Held;
        }
        let held = std::mem::take(&mut silence.held);
        silence.spared += u32::try_from(held.len()).unwrap_or(u32::MAX);
        drop(silence);
        self.stop_parse(ParseStop::Unreachable);
        let spared = held.iter().chain(item).map(|target| target.id);
        Quiet::Spared(spared.collect())
    }

    /// What the silences have settled so far. At the `end` of the texts those
    /// still held are settled too: nothing more will come to say they were not
    /// the items' own.
    fn settled(&self, end: bool) -> Settled {
        let mut silence = self.silence();
        if end {
            let held = std::mem::take(&mut silence.held);
            silence.due.extend(held);
        }
        Settled {
            due: std::mem::take(&mut silence.due),
            spared: std::mem::take(&mut silence.spared),
        }
    }

    /// Stops the images of the cycle, for the failure of the cache.
    fn stop_images(&self, error: &SyncError) -> pictures::End {
        self.images_stopped.store(true, Ordering::Relaxed);
        match error {
            SyncError::Library(error) => pictures::End::Fatal(*error),
            SyncError::Content(ContentError::Io(kind)) => pictures::End::Stopped(*kind),
            _ => pictures::End::Stopped(io::ErrorKind::Other),
        }
    }
}

/// What the session remembers.
#[derive(Default)]
struct Session {
    /// The marker is in the cache folder, or was written.
    checked: OnceCell<()>,
    /// The library was told to download every image again.
    refetched: OnceCell<()>,
    /// Instapaper asked for no request from an account before this time (a
    /// 429): the limit is the account's, and does not hold for another.
    paused: Mutex<HashMap<UserId, Timestamp>>,
    /// The items that a stop of three silences of the parse spared, oldest
    /// first: the next cycle asks for them after all the others
    /// ([`Silence`]).
    last: Mutex<Vec<ItemId>>,
    /// A cycle is on: one at a time, or an item that fails would be charged
    /// for each of them.
    cycle: tokio::sync::Mutex<()>,
}

impl Session {
    fn pause(&self, account: UserId, until: Timestamp) {
        let mut paused = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        let longest = paused
            .get(&account)
            .map_or(until, |earlier| *earlier.max(&until));
        paused.insert(account, longest);
    }

    /// Until when Instapaper is left alone for `account`, if it still is at
    /// `now`.
    fn paused(&self, account: UserId, now: Timestamp) -> Option<Timestamp> {
        let paused = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        paused.get(&account).copied().filter(|until| *until > now)
    }

    fn last(&self) -> std::sync::MutexGuard<'_, Vec<ItemId>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts `ids` at the back of the items kept for last, in this order: one
    /// that was already there goes to the back again, so that what was spared
    /// the longest ago is asked for first.
    fn keep_last(&self, ids: &[ItemId]) {
        let mut last = self.last();
        for id in ids {
            last.retain(|kept| kept != id);
            last.push(*id);
        }
    }

    /// The items kept for last, oldest first.
    fn kept_last(&self) -> Vec<ItemId> {
        self.last().clone()
    }

    /// `id` was answered or charged: it is an item like any other.
    fn forget_last(&self, id: ItemId) {
        self.last().retain(|kept| *kept != id);
    }

    /// Only the items of `listed` stay: the others are gone, or have a text,
    /// or wait for a day, and none of them is of any use here.
    fn prune_last(&self, listed: &HashSet<ItemId>) {
        self.last().retain(|kept| listed.contains(kept));
    }
}

/// What the work for an item came to, for the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Stored,
    Marked,
    Postponed,
    Left,
    /// The request got no answer, and the charge waits for the end of the
    /// run of silences ([`Silence`]).
    Held,
    Fatal(LibraryError),
}

type Clock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

/// The prefetch: the library, the places to fetch from and the folder of the
/// images. Cheap to clone; the clones share the session.
#[derive(Clone)]
pub struct Prefetcher {
    library: Library,
    fetcher: Fetcher,
    cache: ImageCache,
    cache_folder: Arc<PathBuf>,
    heavy: Arc<Semaphore>,
    session: Arc<Session>,
    clock: Clock,
}

impl Prefetcher {
    /// A prefetch that downloads pages with `fetcher` and images with
    /// `cache`, whose folder is `cache_folder`: the one given to
    /// [`ImageCache::new`], which does not tell it.
    pub fn new(
        library: Library,
        fetcher: Fetcher,
        cache: ImageCache,
        cache_folder: impl Into<PathBuf>,
    ) -> Self {
        Self {
            library,
            fetcher,
            cache,
            cache_folder: Arc::new(cache_folder.into()),
            heavy: Arc::new(Semaphore::new(HEAVY)),
            session: Arc::default(),
            clock: Arc::new(Timestamp::now),
        }
    }

    /// The same, with another clock, for the tests.
    #[cfg(test)]
    fn with_clock(mut self, clock: impl Fn() -> Timestamp + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    fn now(&self) -> Timestamp {
        (self.clock)()
    }

    // --- A cycle ---------------------------------------------------------------

    /// Downloads the texts and then the images of what is to be read offline.
    ///
    /// It never fails: what went wrong is in the [`Report`]. It runs for as
    /// long as there is work, and the caller drops it to stop it. Only one
    /// cycle runs at a time: another call waits for the one that is on, and
    /// then runs a cycle of its own, from the lists as that one left them.
    /// Calls that do not drop the one before wait in a line, one cycle each.
    pub async fn run<A>(&self, parse: Option<Parse<A>>) -> Report
    where
        A: BookmarksApi + 'static,
    {
        self.run_with(parse, Scope::All, None).await
    }

    /// The same as [`run`](Self::run), and `arrived` is called for each item
    /// whose text was stored or that got an image it did not have, as soon as
    /// it did: so a screen that shows the item can read it again while the
    /// cycle goes on, not only at its end. A text that is stored and the
    /// images that come after it are two calls. Nothing is called for what
    /// was there already, so a cycle that finds everything in place says
    /// nothing.
    pub async fn run_with<A>(
        &self,
        parse: Option<Parse<A>>,
        scope: Scope,
        arrived: Option<Arrived>,
    ) -> Report
    where
        A: BookmarksApi + 'static,
    {
        // One cycle at a time: two of them would try the same items together,
        // and charge a failure twice. The second waits for the first.
        let _turn = self.session.cycle.lock().await;
        let flags = Arc::new(Flags {
            arrived,
            scope,
            ..Flags::default()
        });
        let mut report = Report::default();
        self.text_phase(parse.as_ref(), &flags, &mut report).await;
        if !matches!(report.stopped, Some(Stop::Library(_))) {
            self.image_phase(&flags, &mut report).await;
        }
        report.parse_stopped = flags.parse_stop();
        report
    }

    /// The texts, a page at a time, and then what the silences of the parse
    /// left to settle.
    async fn text_phase<A>(&self, parse: Option<&Parse<A>>, flags: &Arc<Flags>, report: &mut Report)
    where
        A: BookmarksApi + 'static,
    {
        self.text_pages(parse, flags, report).await;
        self.settle(flags, true, report).await;
    }

    /// The pages of the texts, and then the items that a stop of silences
    /// spared in the cycles before ([`Silence`]), which are asked for last, so
    /// that the ones that Instapaper parses in time are not kept waiting by
    /// the ones that it does not. The charges that the silences of the parse
    /// have settled are written at the end of each page, so that a cycle that
    /// is dropped loses the ones of a page at most.
    ///
    /// The pages go by the `after` of their last item, whether it is one of
    /// those kept for last or not: those are set aside as the pages come, and
    /// nobody is skipped or asked twice.
    async fn text_pages<A>(&self, parse: Option<&Parse<A>>, flags: &Arc<Flags>, report: &mut Report)
    where
        A: BookmarksApi + 'static,
    {
        let rank: HashMap<ItemId, usize> = (self.session.kept_last().into_iter())
            .enumerate()
            .map(|(rank, id)| (id, rank))
            .collect();
        let (mut listed, mut last) = (HashSet::new(), Vec::new());
        let mut after = None;
        loop {
            let (now, last_seen) = (self.now(), after);
            let page = self
                .library
                .call(move |connection| {
                    content::unfetched(connection, now, last_seen.as_ref(), PAGE)
                })
                .await;
            let page = match page {
                Ok(page) => page,
                Err(error) => return report.stop(Stop::Library(error)),
            };
            let last_page = page.len() < PAGE as usize;
            after = page.last().cloned();
            listed.extend(page.iter().map(|item| item.id));
            // Whose text this cycle takes. What was listed is the whole list,
            // so that the set of the items kept for last is trimmed to it.
            let page: Vec<_> = match flags.scope {
                Scope::All => page,
                Scope::OnlyHere => (page.into_iter())
                    .filter(|item| item.residence == Residence::Local)
                    .collect(),
            };
            let (kept, page): (Vec<_>, Vec<_>) = page
                .into_iter()
                .partition(|item| rank.contains_key(&item.id));
            last.extend(kept);
            self.texts(page, parse, flags, report).await;
            if report.stopped.is_some() {
                return;
            }
            if last_page {
                break;
            }
        }
        // The list was read to the end, so what is not in it is of no use to
        // the set: the items that are gone, that have a text, that wait for
        // another day. A list cut short says nothing of those it did not get
        // to, and leaves the set as it is.
        self.session.prune_last(&listed);
        last.sort_by_key(|item| rank.get(&item.id).copied());
        for batch in last.chunks(PAGE as usize) {
            self.texts(batch.to_vec(), parse, flags, report).await;
            if report.stopped.is_some() {
                return;
            }
        }
    }

    /// The texts of `items`, a few at a time, and what they came to.
    async fn texts<A>(
        &self,
        items: Vec<content::Unfetched>,
        parse: Option<&Parse<A>>,
        flags: &Arc<Flags>,
        report: &mut Report,
    ) where
        A: BookmarksApi + 'static,
    {
        let (ends, panicked) = concurrently(items, |item| {
            let (this, parse, flags) = (self.clone(), parse.cloned(), Arc::clone(flags));
            async move { (item.id, this.text(&item, parse, &flags).await) }
        })
        .await;
        for (id, end) in ends {
            self.text_ended(id, end, report);
        }
        for item in panicked {
            self.put_off_text(&item, flags, report).await;
        }
        self.settle(flags, false, report).await;
    }

    /// What the text of the item `id` came to, for the report. An item that
    /// got its text, its mark or its charge is not kept for last any more: it
    /// is an item like any other.
    fn text_ended(&self, id: ItemId, end: End, report: &mut Report) {
        if matches!(end, End::Stored | End::Marked | End::Postponed) {
            self.session.forget_last(id);
        }
        report.text_ended(end);
    }

    /// The task of an item panicked. It is counted, and the item is put off
    /// like one that failed: a task that does it again would otherwise be the
    /// first of every cycle, and the older items would never be reached.
    async fn put_off_text(&self, item: &content::Unfetched, flags: &Flags, report: &mut Report) {
        report.tasks_lost += 1;
        let target = Target::from(item);
        let ended = self
            .postpone(&target, backoff(target.attempts), flags)
            .await;
        self.text_ended(target.id, ended, report);
    }

    /// Writes the charges that the silences of the parse settled, and counts
    /// the items that were spared them. At the `end` of the texts, those that
    /// were still waiting for a verdict are charged too.
    async fn settle(&self, flags: &Flags, end: bool, report: &mut Report) {
        let Settled { due, spared } = flags.settled(end);
        report.texts_left += spared;
        for target in due {
            let ended = self
                .postpone(&target, backoff(target.attempts), flags)
                .await;
            self.text_ended(target.id, ended, report);
        }
    }

    /// The images, a page at a time. The cache is looked at first: if it was
    /// lost, the library makes the images pending again, and the lists below
    /// have them.
    async fn image_phase(&self, flags: &Arc<Flags>, report: &mut Report) {
        if let Err(error) = self.ensure_cache().await {
            report.ended(flags.stop_images(&error));
            return;
        }
        let mut after = None;
        loop {
            let (now, last) = (self.now(), after);
            let page = self
                .library
                .call(move |connection| images::unfetched(connection, now, last.as_ref(), PAGE))
                .await;
            let page = match page {
                Ok(page) => page,
                Err(error) => return report.stop(Stop::Library(error)),
            };
            let last_page = page.len() < PAGE as usize;
            after = page.last().cloned();
            let (ends, panicked) = concurrently(page, |item| {
                let (this, flags) = (self.clone(), Arc::clone(flags));
                async move { this.pictures(item, &flags).await }
            })
            .await;
            for end in ends {
                report.ended(end);
            }
            for item in panicked {
                // As for the texts: put off, and the cycle goes on.
                report.tasks_lost += 1;
                let wait = Some(backoff(item.attempts));
                report.ended(self.pictures_told(item, wait).await);
            }
            if last_page || report.stopped.is_some() {
                return;
            }
        }
    }

    // --- One text --------------------------------------------------------------

    /// The text of one item of a cycle, and what is recorded when it fails.
    async fn text<A>(
        &self,
        item: &content::Unfetched,
        parse: Option<Parse<A>>,
        flags: &Flags,
    ) -> End
    where
        A: BookmarksApi + 'static,
    {
        let target = Target::from(item);
        let Some(mut route) = target.route(parse.as_ref()) else {
            return End::Left;
        };
        // The library first: the parse is not asked about an item that has a
        // text, is gone or changed, or of an account that is not connected any
        // more.
        match self.write(&target, route.account(), Act::Look).await {
            Ok(Check::Go) => {}
            Ok(Check::AccountOff) => {
                flags.stop_parse(ParseStop::AccountChanged);
                match route.without_parse() {
                    Some(page) => route = page,
                    None => return End::Left,
                }
            }
            Ok(Check::Gone | Check::Changed | Check::Had) => return End::Left,
            Err(error) => return End::Fatal(error),
        }
        // Then, with nothing awaited before the call, whether the parse was
        // left alone while the library answered. An item that has a page goes
        // on without it.
        if route
            .account()
            .is_some_and(|account| self.held(account, flags))
        {
            match route.without_parse() {
                Some(page) => route = page,
                None => return End::Left,
            }
        }
        let account = route.account();
        match self.obtain(&target, route, flags).await {
            Ok(Obtained::Text(content, titles)) => {
                let account = account.filter(|_| content.source == ContentSource::Instapaper);
                let act = Act::Store(content, titles);
                let end = self
                    .recorded(&target, account, act, End::Stored, flags)
                    .await;
                if end == End::Stored {
                    flags.arrive(target.id, Arrival::Text);
                }
                end
            }
            Ok(Obtained::NoText(source)) => self.mark(&target, source, flags).await,
            Err(Failure::Content {
                error,
                source,
                asked,
                parse,
            }) => {
                tracing::debug!(%error, "a text could not be fetched");
                // The parse was asked after the page, and Instapaper answered
                // that it failed with this item: a 5xx, or an answer that
                // cannot be read. Not a refusal of the account, and not a
                // silence: that says nothing of the text, and one that comes
                // after a week of days with the switch off must not mark it.
                let failed = parse
                    .as_ref()
                    .is_some_and(|trouble| matches!(answer(trouble), Answer::Count(_)));
                if let Some(trouble) = &parse {
                    self.parse_left_alone(account, trouble, flags);
                }
                let decision = match decide(kind(&error), target.attempts) {
                    // An item that has a bookmark is marked when the parse
                    // said there is no text. If it was not asked, or did not
                    // answer, it may have one: a day more. If it answered
                    // with a failure, not for ever.
                    Decision::GiveUp if !asked && target.has_bookmark() => {
                        decide_unanswered(target.attempts, failed)
                    }
                    decision => decision,
                };
                match decision {
                    Decision::GiveUp => self.mark(&target, source, flags).await,
                    Decision::Retry(wait) => self.postpone(&target, wait, flags).await,
                }
            }
            Err(Failure::Api(error)) => {
                tracing::debug!(%error, "the parse failed");
                self.parse_failed(&target, account, &error, flags).await
            }
        }
    }

    /// What a failure of the parse that is not the item's comes to: the parse
    /// is left alone for the cycle, or for as long as a 429 asked. Says what
    /// the failure was.
    fn parse_left_alone(&self, account: Option<UserId>, error: &ApiError, flags: &Flags) -> Answer {
        let answer = answer(error);
        match answer {
            Answer::Stop(why) => flags.stop_parse(why),
            Answer::Pause(wait) => {
                let until = later(self.now(), wait);
                if let Some(account) = account {
                    self.session.pause(account, until);
                }
                flags.stop_parse(ParseStop::RateLimited { until });
            }
            // It counts for the run of silences, and no item's charge waits
            // for it: the page failed first, and the item is charged for the
            // page.
            Answer::Silence => {
                if let Quiet::Spared(ids) = flags.silent(None) {
                    self.session.keep_last(&ids);
                }
            }
            Answer::Count(_) => {}
        }
        answer
    }

    /// What the failure of the parse comes to.
    async fn parse_failed(
        &self,
        target: &Target,
        account: Option<UserId>,
        error: &ApiError,
        flags: &Flags,
    ) -> End {
        // No answer: the item's charge waits for what comes after.
        if answer(error) == Answer::Silence {
            return match flags.silent(Some(target)) {
                Quiet::Held => End::Held,
                Quiet::Spared(ids) => {
                    self.session.keep_last(&ids);
                    End::Left
                }
            };
        }
        match self.parse_left_alone(account, error, flags) {
            Answer::Stop(_) | Answer::Pause(_) | Answer::Silence => End::Left,
            Answer::Count(asked) => {
                let wait = backoff(target.attempts).max(asked.unwrap_or(SignedDuration::ZERO));
                self.postpone(target, wait, flags).await
            }
        }
    }

    async fn mark(&self, target: &Target, source: ContentSource, flags: &Flags) -> End {
        let act = Act::Mark(source, self.now());
        self.recorded(target, None, act, End::Marked, flags).await
    }

    async fn postpone(&self, target: &Target, wait: SignedDuration, flags: &Flags) -> End {
        let act = Act::Postpone(later(self.now(), wait));
        self.recorded(target, None, act, End::Postponed, flags)
            .await
    }

    /// Writes `act` for `target`, and says `done` when it was written.
    async fn recorded(
        &self,
        target: &Target,
        account: Option<UserId>,
        act: Act,
        done: End,
        flags: &Flags,
    ) -> End {
        match self.write(target, account, act).await {
            Ok(Check::Go) => done,
            Ok(Check::AccountOff) => {
                flags.stop_parse(ParseStop::AccountChanged);
                End::Left
            }
            Ok(Check::Gone | Check::Changed | Check::Had) => End::Left,
            Err(error) => End::Fatal(error),
        }
    }

    // --- One item, when it opens -----------------------------------------------

    /// Fetches the text of the item `id`, which the user opens and which has
    /// none, as one of the Archive that is not a favorite.
    ///
    /// The item may have a mark of unavailable: opening it is asking again.
    /// One that has a text, which may be what a login page or an error came
    /// out as, is [`Fetched::Had`], and stays: to fetch it again the caller
    /// takes the text away (`content::delete` in the library) and then calls
    /// this.
    /// It goes by the same road as a cycle, except that nothing is recorded
    /// for a failure, no wait and no mark: the error is the caller's to show,
    /// and a cycle that finds the item later (as a favorite) begins as for
    /// any other. A 429 does pause the parse, as it does in a cycle, and
    /// while it lasts this answers with it.
    ///
    /// The text is stored, so it is in the library when this answers; the
    /// images are the work of [`fetch_images`](Self::fetch_images), which the
    /// caller asks once it has shown the text.
    pub async fn fetch_text<A>(
        &self,
        id: ItemId,
        parse: Option<&Parse<A>>,
    ) -> Result<Fetched, SyncError>
    where
        A: BookmarksApi + 'static,
    {
        self.fetch_one(id, parse, false).await
    }

    /// The same for an item that may have a text: it stays until the new one
    /// takes its place, and stays if none comes.
    pub async fn fetch_text_again<A>(
        &self,
        id: ItemId,
        parse: Option<&Parse<A>>,
    ) -> Result<Fetched, SyncError>
    where
        A: BookmarksApi + 'static,
    {
        self.fetch_one(id, parse, true).await
    }

    async fn fetch_one<A>(
        &self,
        id: ItemId,
        parse: Option<&Parse<A>>,
        replace: bool,
    ) -> Result<Fetched, SyncError>
    where
        A: BookmarksApi + 'static,
    {
        let item = self
            .library
            .call(move |connection| items::get(connection, id))
            .await?;
        let target = Target {
            id,
            residence: item.residence,
            remote_id: item.remote_id,
            url: item.url,
            attempts: 0,
            replace,
        };
        let Some(route) = target.route(parse) else {
            return Ok(Fetched::Nowhere);
        };
        let account = route.account();
        match self.write(&target, account, Act::Look).await? {
            Check::Go => {}
            Check::Had => return Ok(Fetched::Had),
            Check::AccountOff => return Err(SyncError::NotConnected),
            Check::Gone | Check::Changed => return Ok(Fetched::Stale),
        }
        if let Some(account) = account {
            if let Some(until) = self.session.paused(account, self.now()) {
                let wait = until.duration_since(self.now());
                return Err(ApiError::RateLimited {
                    retry_after: wait.try_into().ok(),
                }
                .into());
            }
        }
        // The silences of the parse mean nothing for one item.
        let flags = Flags::default();
        match self.obtain(&target, route, &flags).await {
            Ok(Obtained::Text(content, titles)) => {
                self.stored(&target, account, content, titles).await
            }
            Ok(Obtained::NoText(_)) => Ok(Fetched::NoText),
            Err(Failure::Content { error, .. }) => Err(error.into()),
            Err(Failure::Api(error)) => match (answer(&error), target.url.as_deref()) {
                (Answer::Pause(wait), _) => {
                    if let Some(account) = account {
                        self.session.pause(account, later(self.now(), wait));
                    }
                    Err(error.into())
                }
                // The parse failed with this article, and the page may not.
                (Answer::Count(_) | Answer::Silence, Some(url)) => match self.page(url).await {
                    Ok((content, titles)) => self.stored(&target, None, content, titles).await,
                    Err(error) => Err(error.into()),
                },
                _ => Err(error.into()),
            },
        }
    }

    /// Stores the text of an item that opens, if it is still as it was.
    async fn stored(
        &self,
        target: &Target,
        account: Option<UserId>,
        content: Content,
        titles: Titles,
    ) -> Result<Fetched, SyncError> {
        let account = account.filter(|_| content.source == ContentSource::Instapaper);
        let act = Act::Store(content, titles);
        match self.write(target, account, act).await? {
            Check::Go => Ok(Fetched::Stored),
            Check::Had => Ok(Fetched::Had),
            Check::Gone | Check::Changed | Check::AccountOff => Ok(Fetched::Stale),
        }
    }

    /// Downloads the images of the item `id`: its cover and those of its
    /// text, and tells the library how it went, as a cycle does. The item may
    /// be anywhere, archived or not, and may be waiting for a later time.
    ///
    /// An item with nothing pending is [`Pictures::Done`] at once. A full
    /// disk is [`ContentError::Io`], and the library is not told.
    pub async fn fetch_images(&self, id: ItemId) -> Result<Pictures, SyncError> {
        // First: a cache that was lost makes the images pending, and the item
        // may be one of them.
        self.ensure_cache().await?;
        let Some(item) = self
            .library
            .call(move |connection| images::of_item(connection, id))
            .await?
        else {
            return Ok(Pictures::Done);
        };
        let flags = Flags::default();
        match self.pictures(item, &flags).await {
            pictures::End::Done | pictures::End::Left => Ok(Pictures::Done),
            pictures::End::Postponed => Ok(Pictures::Later),
            pictures::End::Stopped(kind) => Err(ContentError::Io(kind).into()),
            pictures::End::Fatal(error) => Err(error.into()),
        }
    }

    /// Removes the images that no item cites any more, and what a crash left
    /// half written. The caller does it before a sync starts, and never while
    /// a deletion can be undone, as [`ImageCache::retain`] says. Nor while
    /// [`run`](Self::run) or [`fetch_text`](Self::fetch_text) is in course:
    /// an item whose text was just stored cites images that the list read
    /// before does not have.
    ///
    /// A list that cannot be read is an error, and the cache is left alone:
    /// an empty list would empty it.
    pub async fn clean_cache(&self) -> Result<(), SyncError> {
        let cited = self
            .library
            .call(|connection| images::cited(connection))
            .await?;
        self.cache.retain(cited).await?;
        Ok(())
    }
}

/// `wait` after `now`, never more than [`content::LONGEST_WAIT`]: the library
/// takes a later time for one that a clock far ahead wrote.
fn later(now: Timestamp, wait: SignedDuration) -> Timestamp {
    now.checked_add(cap(wait)).unwrap_or(now)
}

/// Does the work for each of `items`, [`AT_ONCE`] at a time, and gives back
/// what each came to, in the order they finish, and the items whose task
/// ended without an answer (a panic, which is logged with nothing of the
/// item): the caller puts them off. One that is dropped with the future stops
/// at its next wait.
async fn concurrently<T, O, F, Fut>(items: Vec<T>, work: F) -> (Vec<O>, Vec<T>)
where
    T: Clone,
    O: Send + 'static,
    F: Fn(T) -> Fut,
    Fut: Future<Output = O> + Send + 'static,
{
    let mut waiting = items.into_iter();
    let mut running = JoinSet::new();
    // Whose each task is, for the one that is lost.
    let mut owners = HashMap::new();
    let (mut done, mut lost) = (Vec::new(), Vec::new());
    loop {
        while running.len() < AT_ONCE {
            let Some(item) = waiting.next() else { break };
            let task = running.spawn(work(item.clone()));
            owners.insert(task.id(), item);
        }
        match running.join_next_with_id().await {
            Some(Ok((_, end))) => done.push(end),
            // Nothing of the item, its address or its title is said.
            Some(Err(error)) => {
                lost.extend(owners.remove(&error.id()));
                tracing::error!("a task of the prefetch ended without an answer");
            }
            None => return (done, lost),
        }
    }
}
