// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! One cycle: the queue goes up, the changes come, the texts and the images
//! come, and the events say each step in the order it happens.
//!
//! **Every `Started` has exactly one end.** The [`Course`] guard is made as
//! the task begins; if the cycle is stopped (the network went away, an
//! account command, closing) its `Drop` ends it as `Ended` with
//! `interrupted`, and if the task panics, as `Failed(Internal)`. What a
//! cycle did before it was stopped stays in the library, and the next cycle
//! goes on from there.
//!
//! **What a cycle does depends on the account** ([`Mode`]): with a client
//! whose token works it pushes, pulls and downloads with the parse of
//! Instapaper; with the account connected and the switch on but no token that
//! works, it downloads only what lives in Lectern alone (the others would get
//! a text from their page that the parse would later replace); with no
//! account, or the switch off, it only downloads.
//!
//! The prefetch is the **one** [`Prefetcher`](crate::sync::prefetch::Prefetcher)
//! of the core, which remembers across cycles the articles that a stop of the
//! parse spared. It gives way to a push or a pull that is due (see the
//! scheduler): the cycle drops it and ends, and the texts it stored are in its
//! summary all the same.
//!
//! **What waits** is not written by the end of a cycle: the cycle reads it
//! from the library before it ends, and a change made while it ran is in the
//! count. **What a pull wrote** is told to the lists when the pull ends in any
//! way (whole, failed or stopped): [`Follow`] tells what it saw and had not
//! told when it is dropped.
//!
//! **The turn at the gate** is held by the [`Course`], and let go after the end
//! is said: the next cycle never says `Started` before this one says `Ended`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::super::app::{locked, Core};
use super::super::events::{Articles, Event, SyncEvent};
use super::super::locks::CycleTurn;
use super::super::notice::Notice;
use super::super::session::Client;
use super::super::state::{Activity, Problem, Pulled, SyncSummary, Token};
use super::Phase;
use crate::instapaper::{ApiConnector, ApiError, InstapaperApi};
use crate::library::connection::Library;
use crate::library::settings::INSTAPAPER_SYNC;
use crate::secrets::SecretStore;
use crate::sync::outbox::{self, Pushed, Stopped};
use crate::sync::prefetch::{Arrival, Arrived, Parse, ParseStop, Scope};
use crate::sync::pull;
use crate::sync::{account, SyncError};

/// How long a 429 that says nothing asks to wait: as the push has it.
const NO_RETRY_AFTER: jiff::SignedDuration = jiff::SignedDuration::from_mins(15);

/// The least that a 429 makes Lectern wait, whatever it asked: one that asks
/// for no wait would have the next cycle meet it again at once.
const LEAST_RETRY_AFTER: jiff::SignedDuration = jiff::SignedDuration::from_mins(1);

/// How often the status shows the progress of a pull, at the most.
const STATUS_EVERY: Duration = Duration::from_millis(250);

/// How often the lists are told that a pull is changing them, at the most.
const LISTS_EVERY: Duration = Duration::from_millis(500);

/// What a cycle asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Send, receive, download.
    Full,
    /// Send what was queued, and download: the changes of Instapaper wait for
    /// the next full cycle.
    Actions,
}

/// What the account lets this cycle do.
enum Mode<A> {
    /// A client whose token works, for the account that is connected with the
    /// switch on.
    Account(Client<A>),
    /// The account is connected with the switch on, and its token does not
    /// work (refused, or not readable), or it was disconnected and the
    /// disconnect can still be undone: nothing goes to Instapaper, and only
    /// what lives in Lectern alone downloads.
    Stopped,
    /// No account, or the switch is off.
    Alone,
}

/// The guard of a cycle: it ends it in the events, whatever happens to it.
///
/// It holds the cycle's turn at the gate too, and lets go of it **after** it
/// said the end, so that the next cycle never says `Started` before the one
/// that stopped said `Ended`: the fields of a struct drop after its `Drop`.
struct Course<C: ApiConnector, S> {
    core: Core<C, S>,
    id: u64,
    started: bool,
    ended: bool,
    sent: u64,
    pulled: Pulled,
    texts: u32,
    turn: Option<CycleTurn>,
}

impl<C: ApiConnector, S> Course<C, S> {
    fn new(core: Core<C, S>, id: u64) -> Self {
        Self {
            core,
            id,
            started: false,
            ended: false,
            sent: 0,
            pulled: Pulled::default(),
            texts: 0,
            turn: None,
        }
    }

    fn begin(&mut self) {
        self.started = true;
        self.core.publish(Event::Sync(SyncEvent::Started));
    }

    /// The cycle has come to `phase`.
    fn enter(&self, phase: Phase) {
        self.core.enter(self.id, phase);
    }

    /// What the cycle did and what waits now: the count is the library's, as
    /// the status has it, and not what it was when the cycle began.
    fn summary(&self, interrupted: bool, problem: Option<Problem>) -> SyncSummary {
        SyncSummary {
            sent: self.sent,
            waiting: locked(&self.core.inner.status).waiting,
            pulled: self.pulled,
            texts: self.texts,
            interrupted,
            problem,
        }
    }

    /// The end of a cycle that was not stopped: the status goes back to idle
    /// with what the cycle found, and the event says it. A bug of a task is
    /// not a problem of Instapaper, and only `Failed` says it; the status
    /// tells it too, for the screen that opens later, but only when the cycle
    /// found nothing more useful to say, such as a refused token. The next
    /// cycle that goes well takes it away.
    fn end(&mut self, problem: Option<Problem>, bug: bool) {
        self.ended = true;
        let found = problem.clone().or(bug.then_some(Problem::Internal));
        // The count that waits is not written: the cycle has just read it from
        // the library, and a change made meanwhile is in it.
        self.core.update_status(|status| {
            status.activity = Activity::Idle;
            status.problem = found;
        });
        let event = if bug {
            SyncEvent::Failed(Problem::Internal)
        } else {
            SyncEvent::Ended(self.summary(false, problem))
        };
        self.core.publish(Event::Sync(event));
    }
}

impl<C: ApiConnector, S> Drop for Course<C, S> {
    fn drop(&mut self) {
        if self.started && !self.ended {
            // A panic is a bug, and the status tells it as `end` does.
            let bug = std::thread::panicking();
            self.core.update_status(|status| {
                status.activity = Activity::Idle;
                if bug {
                    status.problem = Some(Problem::Internal);
                }
            });
            let event = if bug {
                SyncEvent::Failed(Problem::Internal)
            } else {
                SyncEvent::Ended(self.summary(true, None))
            };
            self.core.publish(Event::Sync(event));
        }
        let mut engine = locked(&self.core.inner.engine);
        if engine
            .cycle
            .as_ref()
            .is_some_and(|running| running.id == self.id)
        {
            engine.cycle = None;
        }
        drop(engine);
        self.core.inner.wake.notify_one();
    }
}

/// The task of a cycle.
pub(super) async fn run<C, S>(core: Core<C, S>, id: u64, kind: Kind, give_way: Arc<Notify>)
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    let mut course = Course::new(core.clone(), id);
    course.turn = Some(core.inner.gates.cycle().await);
    course.begin();
    let found = steps(&core, kind, &mut course, &give_way).await;
    // The account as the library has it now: the time of the last sync, the
    // count that waits.
    core.refresh_account().await;
    let bug = found.bug();
    if bug {
        tracing::error!(
            lost = found.lost,
            "a task of the cycle ended without an answer"
        );
    }
    course.end(found.problem, bug);
}

/// What the steps of a cycle found.
#[derive(Default)]
struct Found {
    /// The first thing that went wrong.
    problem: Option<Problem>,
    /// Tasks that panicked: a bug.
    lost: u32,
    /// The network or Instapaper failed: a full cycle tries again soon.
    flaky: bool,
}

impl Found {
    /// A task of the cycle ended without an answer: it panicked. The cycle
    /// ends as a failure of the core's, not as a problem of Instapaper: the
    /// event says `Failed`, and the status says `Internal` when nothing more
    /// useful was found.
    fn bug(&self) -> bool {
        self.lost > 0
    }

    fn said(&mut self, problem: Option<Problem>) {
        if self.problem.is_none() {
            self.problem = problem;
        }
    }
}

/// The steps, in order.
async fn steps<C, S>(
    core: &Core<C, S>,
    kind: Kind,
    course: &mut Course<C, S>,
    give_way: &Notify,
) -> Found
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    let mut found = Found::default();
    let Ok(library) = core.library() else {
        return found;
    };
    let mode = match core.mode(&library).await {
        Ok(mode) => mode,
        Err(error) => {
            found.said(Problem::of_error(&error, core.now()));
            return found;
        }
    };
    let mut goes_on = true;
    // Until when a 429 asks Lectern to leave Instapaper alone: no request of
    // the cycle goes there before, the pull and the texts of its parse
    // included.
    let mut paused = None;
    if let Mode::Account(client) = &mode {
        course.enter(Phase::Sending);
        core.update_status(|status| status.activity = Activity::Sending);
        match push(core, &library, client).await {
            Ok(pushed) => {
                course.sent += pushed.sent;
                core.update_status(|status| status.waiting = pushed.waiting);
                if let Some(next) = pushed.next {
                    core.retry_at(next);
                }
                if let Some(stopped) = pushed.stopped {
                    if stopped == Stopped::RateLimited {
                        // A 429 that asked for no wait leaves Instapaper alone
                        // for a minute: the pause is read just below.
                        let until = pushed.next.unwrap_or_else(|| core.now());
                        let until = core.at_least_a_minute_ahead(until);
                        core.limit_until(&library, until).await;
                    }
                    found.said(Problem::of_push(stopped));
                    if stopped == Stopped::TokenRefused {
                        core.refuse(client.generation);
                    }
                    found.flaky |= stopped == Stopped::Offline;
                    goes_on = pulls_after(stopped);
                }
            }
            Err(error) => {
                found.said(Problem::of_error(&error, core.now()));
                core.refuse_if_unauthorized(&error, client.generation);
                found.flaky |= is_flaky(&error);
                goes_on = false;
            }
        }
        match account::rate_limited_until(&library, core.now()).await {
            Ok(until) => paused = until,
            Err(error) => {
                found.said(Some(Problem::Storage(error)));
                goes_on = false;
            }
        }
        if kind == Kind::Full {
            match paused {
                // The pull waits for the end of the pause, whatever else
                // stopped the push.
                Some(until) => core.pull_again_at(until),
                None if goes_on => {
                    course.enter(Phase::Receiving);
                    paused = pull(core, &library, client, course, &mut found).await;
                }
                None => {}
            }
        }
        if found.flaky {
            core.try_again_later();
        }
        if let Some(until) = paused {
            core.retry_at(until);
            // The problem says until when.
            if let Some(Problem::RateLimited { until: said }) = &mut found.problem {
                said.get_or_insert(until);
            }
        }
    }
    // The downloads may take long: what the push and the pull found, the time
    // of the last sync and the problem, is told before them and not after.
    if matches!(mode, Mode::Account(_)) {
        core.refresh_account().await;
        let said = found.problem.clone();
        core.update_status(|status| status.problem = said);
    }
    course.enter(Phase::Downloading);
    download(core, &library, &mode, paused, course, give_way, &mut found).await;
    found
}

/// Whether an error is the network's or a failing Instapaper's: what a laptop
/// that wakes up meets, and what is better tried again soon than at the next
/// interval.
fn is_flaky(error: &SyncError) -> bool {
    matches!(
        error,
        SyncError::Api(ApiError::Network(_) | ApiError::Server { .. })
    )
}

/// Whether the pull follows a push that stopped for `stopped`. A push that found
/// Instapaper failing may still be followed by a pull, which has its own
/// answer; for the others the pull would only meet the same: the network is
/// away, the token is refused, the account is suspended, the requests are
/// limited, or the switch is off.
fn pulls_after(stopped: Stopped) -> bool {
    match stopped {
        Stopped::Failing => true,
        Stopped::NotSyncing
        | Stopped::Offline
        | Stopped::TokenRefused
        | Stopped::Suspended
        | Stopped::RateLimited => false,
    }
}

/// The queue goes up. The notices come as events as they happen, and the
/// articles that changed are told.
pub(in super::super) async fn push<C, S>(
    core: &Core<C, S>,
    library: &Library,
    client: &Client<C::Api>,
) -> Result<Pushed, SyncError>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    let clock = Arc::clone(&core.inner.clock);
    let heard = core.clone();
    let pushed = outbox::push(
        library,
        &*client.api,
        client.account,
        move || clock(),
        move |notice| heard.tell(&notice),
    )
    .await?;
    if pushed.named {
        core.publish(Event::Articles(Articles::Unknown));
    }
    Ok(pushed)
}

/// The changes come. A 429 leaves Instapaper alone for as long as it asked, for
/// the push and the texts too, and says until when.
async fn pull<C, S>(
    core: &Core<C, S>,
    library: &Library,
    client: &Client<C::Api>,
    course: &mut Course<C, S>,
    found: &mut Found,
) -> Option<Timestamp>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    core.update_status(|status| status.activity = Activity::Receiving { read: 0, total: 0 });
    let clock = Arc::clone(&core.inner.clock);
    let mut follow = Follow::new(core.clone());
    let pulled = pull::pull(
        library,
        &*client.api,
        client.account,
        move || clock(),
        |report| {
            follow.progress(report);
        },
    )
    .await;
    match pulled {
        Ok(report) => {
            course.pulled = Pulled::from(&report);
            core.tries_over();
            // What came after the lists were told last.
            follow.finish(&report);
            for notice in &report.notices {
                core.tell(notice);
            }
            None
        }
        // Whatever the pull wrote before it failed is told when `follow` ends.
        Err(SyncError::Api(ApiError::RateLimited { retry_after })) => {
            let until = core.limit(library, retry_after).await;
            found.said(Some(Problem::RateLimited { until: Some(until) }));
            core.pull_again_at(until);
            Some(until)
        }
        Err(error) => {
            found.said(Problem::of_error(&error, core.now()));
            core.refuse_if_unauthorized(&error, client.generation);
            found.flaky |= is_flaky(&error);
            None
        }
    }
}

/// What the screens are told while a pull runs, so that they are not told at
/// every transaction: the status at most four times a second, the lists at
/// most twice. What the pull wrote and the lists were not told of is told when
/// this ends, however the pull does: whole, failed, or stopped.
struct Follow<C: ApiConnector, S> {
    core: Core<C, S>,
    status: Option<Instant>,
    lists: Option<Instant>,
    /// What the lists were told of: items, folders and tags.
    told: [pull::Changes; 3],
    /// What the pull has written so far, of the same.
    seen: [pull::Changes; 3],
}

impl<C: ApiConnector, S> Follow<C, S> {
    fn new(core: Core<C, S>) -> Self {
        Self {
            core,
            status: None,
            lists: None,
            told: [pull::Changes::default(); 3],
            seen: [pull::Changes::default(); 3],
        }
    }

    /// Whether the turn that `last` keeps has come, and takes it if so.
    fn due(last: &mut Option<Instant>, every: Duration) -> bool {
        let now = Instant::now();
        if last.is_some_and(|before| now.duration_since(before) < every) {
            return false;
        }
        *last = Some(now);
        true
    }

    fn progress(&mut self, report: &pull::Report) {
        self.seen = [report.items, report.folders, report.tags];
        if Self::due(&mut self.status, STATUS_EVERY) {
            let (read, total) = (report.read, report.total);
            self.core
                .update_status(|status| status.activity = Activity::Receiving { read, total });
        }
        // The turn is spent only on something to say.
        if self.seen != self.told && Self::due(&mut self.lists, LISTS_EVERY) {
            self.tell();
        }
    }

    /// The pull ended whole, with what it wrote in all.
    fn finish(&mut self, report: &pull::Report) {
        self.seen = [report.items, report.folders, report.tags];
        self.tell();
    }

    /// Tells the lists what changed since they were told last.
    fn tell(&mut self) {
        let events = [
            Event::Articles(Articles::Unknown),
            Event::Folders,
            Event::Tags,
        ];
        for ((seen, told), event) in self.seen.into_iter().zip(&mut self.told).zip(events) {
            if seen != *told {
                *told = seen;
                self.core.publish(event);
            }
        }
    }
}

impl<C: ApiConnector, S> Drop for Follow<C, S> {
    fn drop(&mut self) {
        self.tell();
    }
}

/// The texts and the images come.
async fn download<C, S>(
    core: &Core<C, S>,
    library: &Library,
    mode: &Mode<C::Api>,
    paused: Option<Timestamp>,
    course: &mut Course<C, S>,
    give_way: &Notify,
    found: &mut Found,
) where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    let Some(prefetcher) = locked(&core.inner.heavy)
        .as_ref()
        .map(|heavy| heavy.prefetcher.clone())
    else {
        // Only a set-up that failed leaves none.
        found.said(Some(Problem::Internal));
        return;
    };
    core.update_status(|status| status.activity = Activity::Downloading);
    let heard = core.clone();
    // The texts are counted as they come: a cycle that gives way does not
    // have a report to count them in.
    let texts = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&texts);
    let arrived: Arrived = Arc::new(move |item, what| {
        if what == Arrival::Text {
            counted.fetch_add(1, Ordering::Relaxed);
        }
        heard.publish(Event::Downloaded {
            item,
            came: what.into(),
        });
    });
    // Nothing is cleaned while a text or an image is stored.
    let _storing = core.inner.gates.images_read().await;
    let work = async {
        match mode {
            // The parse waits for the end of the pause, and what lives only here
            // does not need it.
            Mode::Account(_) if paused.is_some() => {
                prefetcher
                    .run_with(None::<Parse<C::Api>>, Scope::OnlyHere, Some(arrived))
                    .await
            }
            Mode::Account(client) => {
                let parse = Parse {
                    api: Arc::clone(&client.api),
                    account: client.account,
                };
                prefetcher
                    .run_with(Some(parse), Scope::All, Some(arrived))
                    .await
            }
            Mode::Stopped => {
                prefetcher
                    .run_with(None::<Parse<C::Api>>, Scope::OnlyHere, Some(arrived))
                    .await
            }
            Mode::Alone => {
                prefetcher
                    .run_with(None::<Parse<C::Api>>, Scope::All, Some(arrived))
                    .await
            }
        }
    };
    // When a push or a pull is due, the downloads give way: the work in
    // flight is dropped with the future, as the prefetch allows at any point,
    // and the next cycle goes on from what is left.
    let report = tokio::select! {
        report = work => report,
        () = give_way.notified() => {
            course.texts += texts.load(Ordering::Relaxed);
            return;
        }
    };
    course.texts += texts.load(Ordering::Relaxed);
    found.lost += report.tasks_lost;
    if let Some(stop) = report.parse_stopped {
        // A 429 that asked for no wait waits a minute, as the pull's does.
        let stop = match stop {
            ParseStop::RateLimited { until } => ParseStop::RateLimited {
                until: core.at_least_a_minute_ahead(until),
            },
            other => other,
        };
        match (stop, mode) {
            (ParseStop::Unauthorized, Mode::Account(client)) => core.refuse(client.generation),
            // A 429 of the parse leaves the push alone as well.
            (ParseStop::RateLimited { until }, Mode::Account(_)) => {
                core.limit_until(library, until).await;
                core.retry_at(until);
            }
            _ => {}
        }
        found.said(Problem::of_parse(stop));
    }
    if let Some(stop) = report.stopped {
        found.said(Some(Problem::of_downloads(stop)));
    }
}

#[doc(hidden)]
impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    /// What the account lets a cycle do now.
    async fn mode(
        &self,
        library: &crate::library::connection::Library,
    ) -> Result<Mode<C::Api>, SyncError> {
        let (connected, sync) = library
            .call(|connection| {
                Ok((
                    account::connected(connection)?,
                    INSTAPAPER_SYNC.read(connection)?,
                ))
            })
            .await?;
        // A disconnect that can still be undone: the articles of Instapaper
        // wait for its parse, which the undo brings back, and not for their
        // pages. Nothing else of the account is known to the core: what lives
        // only here is all that downloads. When the toast ends or the app
        // closes, the entry is gone, and `finish_disconnect` asks for the
        // cycle that brings the pages.
        if connected.is_none() && locked(&self.inner.undo).disconnect().is_some() {
            return Ok(Mode::Stopped);
        }
        let (Some(account), true) = (connected, sync) else {
            return Ok(Mode::Alone);
        };
        let session = locked(&self.inner.session);
        Ok(match session.client() {
            Some(client) if client.account == account && session.token() == Token::Working => {
                Mode::Account(client)
            }
            _ => Mode::Stopped,
        })
    }

    /// The time of the core's clock.
    fn now(&self) -> Timestamp {
        (self.inner.clock)()
    }

    /// Tells a notice of the outbox or the pull, and what it says changed.
    fn tell(&self, notice: &outbox::Notice) {
        let notice = Notice::from(notice.clone());
        self.publish(Event::Notice(notice));
        match notice {
            Notice::FolderOnlyHere { .. } => self.publish(Event::Folders),
            Notice::TagOnlyHere { .. } => self.publish(Event::Tags),
            Notice::Merged { .. }
            | Notice::OnlyHere { .. }
            | Notice::Refused { .. }
            | Notice::Unreadable => {}
        }
        self.publish(Event::Articles(Articles::Unknown));
    }

    /// The token of the client of `generation` was refused. Ignored when that
    /// client is not the current one.
    fn refuse(&self, generation: u64) {
        if locked(&self.inner.session).refuse(generation) {
            tracing::warn!("Instapaper refused the token");
        }
    }

    fn refuse_if_unauthorized(&self, error: &SyncError, generation: u64) {
        if matches!(
            error,
            SyncError::InvalidToken | SyncError::Api(ApiError::Unauthorized)
        ) {
            self.refuse(generation);
        }
    }

    /// The moment, on the clock the scheduler sleeps by, of a time of the
    /// core's clock: at least a second ahead, so that a cycle never starts
    /// again before what it waits for is over.
    fn moment(&self, time: Timestamp) -> Instant {
        let wait = time
            .duration_since(self.now())
            .max(jiff::SignedDuration::from_secs(1));
        Instant::now() + Duration::try_from(wait).unwrap_or(Duration::from_secs(1))
    }

    /// Asks for a cycle with no pull at `time`, or earlier if one is asked
    /// for: what the outbox put off, or what a 429 held back.
    fn retry_at(&self, time: Timestamp) {
        let at = self.moment(time);
        let mut engine = locked(&self.inner.engine);
        engine.wants.retry_at = Some(engine.wants.retry_at.map_or(at, |before| before.min(at)));
        drop(engine);
        self.inner.wake.notify_one();
    }

    /// Asks for a full cycle at `time`: the pull that a pause held back.
    fn pull_again_at(&self, time: Timestamp) {
        let at = self.moment(time);
        let mut engine = locked(&self.inner.engine);
        engine.wants.full_at = Some(engine.wants.full_at.map_or(at, |before| before.min(at)));
        drop(engine);
        self.inner.wake.notify_one();
    }

    /// A 429 of the pull: Instapaper is left alone for as long as it asked, or
    /// for as long as the push waits when it did not say. Returns until when.
    async fn limit(&self, library: &Library, retry_after: Option<Duration>) -> Timestamp {
        let wait = retry_after
            .and_then(|wait| jiff::SignedDuration::try_from(wait).ok())
            .unwrap_or(NO_RETRY_AFTER);
        let until = self.now().checked_add(wait).unwrap_or_else(|_| self.now());
        let until = self.at_least_a_minute_ahead(until);
        self.limit_until(library, until).await;
        until
    }

    /// `time`, or a minute from now if that is sooner: what a 429 that asked
    /// for little makes Lectern wait.
    fn at_least_a_minute_ahead(&self, time: Timestamp) -> Timestamp {
        let least = self.now().checked_add(LEAST_RETRY_AFTER).unwrap_or(time);
        time.max(least)
    }

    /// Writes the pause, so that the push and the next cycles find it. A pause
    /// that cannot be written still holds for this run: the scheduler does not
    /// start a cycle before `until`.
    async fn limit_until(&self, library: &Library, until: Timestamp) {
        if let Err(error) = account::rate_limit(library, until, self.now()).await {
            tracing::warn!(%error, "a 429 could not be kept in the library");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facade::testing::test_core;

    /// What was published after `events` was made, but for the status.
    async fn published(events: &mut crate::facade::events::Events) -> Vec<Event> {
        let mut seen = Vec::new();
        while let Ok(Some(event)) =
            tokio::time::timeout(Duration::from_millis(30), events.next()).await
        {
            if !matches!(event, Event::Status(_)) {
                seen.push(event);
            }
        }
        seen
    }

    #[tokio::test(start_paused = true)]
    async fn a_step_is_shown_at_most_as_often_as_it_is_said_to_be() {
        let mut last = None;
        assert!(Follow::<crate::instapaper::fake::FakeConnector, ()>::due(
            &mut last,
            STATUS_EVERY
        ));
        let again = |last: &mut Option<Instant>| {
            Follow::<crate::instapaper::fake::FakeConnector, ()>::due(last, STATUS_EVERY)
        };
        assert!(!again(&mut last));
        tokio::time::advance(Duration::from_millis(249)).await;
        assert!(!again(&mut last));
        tokio::time::advance(Duration::from_millis(1)).await;
        assert!(again(&mut last));
        assert!(!again(&mut last), "counted from the one that was shown");
    }

    #[tokio::test]
    async fn the_lists_are_told_what_changed_since_they_were_told_last() {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let mut follow = Follow::new(core.clone());
        let mut report = pull::Report::default();
        follow.finish(&report);
        assert!(published(&mut events).await.is_empty(), "nothing changed");
        report.items.added = 3;
        follow.finish(&report);
        follow.finish(&report);
        assert_eq!(
            published(&mut events).await,
            [Event::Articles(Articles::Unknown)],
            "once for what changed"
        );
        report.items.added = 5;
        report.tags.changed = 1;
        follow.finish(&report);
        assert_eq!(
            published(&mut events).await,
            [Event::Articles(Articles::Unknown), Event::Tags],
            "again for what came after"
        );
    }

    #[tokio::test]
    async fn a_pull_that_says_nothing_does_not_spend_the_turn_of_the_lists() {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let mut follow = Follow::new(core.clone());
        let mut report = pull::Report::default();
        follow.progress(&report);
        report.items.added = 1;
        follow.progress(&report);
        assert_eq!(
            published(&mut events).await,
            [Event::Articles(Articles::Unknown)],
            "what came first was told at once"
        );
    }

    #[tokio::test]
    async fn what_a_pull_wrote_and_the_lists_were_not_told_is_told_when_it_ends_in_any_way() {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let mut follow = Follow::new(core.clone());
        let mut report = pull::Report::default();
        follow.progress(&report);
        report.items.added = 500;
        report.folders.added = 2;
        // Within the turn that was spent: not told now.
        follow.progress(&report);
        follow.progress(&report);
        assert_eq!(
            published(&mut events).await,
            [Event::Articles(Articles::Unknown), Event::Folders]
        );
        report.items.added = 700;
        follow.progress(&report);
        assert!(
            published(&mut events).await.is_empty(),
            "held back by the turn"
        );
        // The pull failed, or was stopped: the follow is dropped.
        drop(follow);
        assert_eq!(
            published(&mut events).await,
            [Event::Articles(Articles::Unknown)]
        );
    }

    #[test]
    fn only_a_push_that_found_instapaper_failing_is_followed_by_a_pull() {
        assert!(pulls_after(Stopped::Failing));
        for stopped in [
            Stopped::NotSyncing,
            Stopped::Offline,
            Stopped::TokenRefused,
            Stopped::Suspended,
            Stopped::RateLimited,
        ] {
            assert!(!pulls_after(stopped), "{stopped:?}");
        }
    }

    #[tokio::test]
    async fn a_cycle_that_ends_clears_only_its_own_entry_of_the_engine() {
        let (core, _fake) = test_core().await;
        let entry = |id| {
            crate::facade::scheduler::Running::new(
                id,
                Kind::Full,
                Arc::new(Notify::new()),
                tokio::spawn(std::future::pending::<()>()),
            )
        };
        locked(&core.inner.engine).cycle = Some(entry(2));
        drop(Course::new(core.clone(), 1));
        assert!(
            locked(&core.inner.engine).cycle.is_some(),
            "the entry of a newer cycle stays"
        );
        drop(Course::new(core.clone(), 2));
        assert!(locked(&core.inner.engine).cycle.is_none());
    }

    #[tokio::test]
    async fn what_waits_for_a_time_that_has_come_waits_a_second() {
        let (core, _fake) = test_core().await;
        let before = Instant::now();
        let at = core.moment(core.now());
        assert!(at >= before + Duration::from_secs(1));
        let later = core.moment(
            core.now()
                .checked_add(jiff::SignedDuration::from_mins(2))
                .expect("a time"),
        );
        assert!(later >= before + Duration::from_secs(120));
    }

    #[test]
    fn a_task_that_was_lost_is_a_bug_and_a_problem_is_not() {
        let mut found = Found::default();
        assert!(!found.bug());
        found.said(Some(Problem::Offline));
        found.said(Some(Problem::ServerFailing));
        assert!(!found.bug());
        assert_eq!(found.problem, Some(Problem::Offline), "the first stays");
        found.lost = 1;
        assert!(found.bug());
    }

    /// The events of the cycle that a test of `Course` saw.
    fn syncs_of(seen: &[Event]) -> Vec<&SyncEvent> {
        seen.iter()
            .filter_map(|event| match event {
                Event::Sync(sync) => Some(sync),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn a_cycle_that_ends_by_a_bug_says_failed_and_the_status_says_internal() {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let mut course = Course::new(core.clone(), 1);
        course.begin();
        course.end(None, true);
        drop(course);
        let seen = published(&mut events).await;
        assert_eq!(
            syncs_of(&seen),
            [&SyncEvent::Started, &SyncEvent::Failed(Problem::Internal)],
            "one end, and the drop adds none"
        );
        assert_eq!(
            core.status().problem,
            Some(Problem::Internal),
            "for the screen that opens later"
        );
        // The next cycle that goes well takes it away.
        let mut course = Course::new(core.clone(), 2);
        course.begin();
        course.end(None, false);
        assert_eq!(core.status().problem, None);
    }

    #[tokio::test]
    async fn a_bug_does_not_hide_a_refused_token_that_the_cycle_found() {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let mut course = Course::new(core.clone(), 1);
        course.begin();
        course.end(Some(Problem::TokenRefused), true);
        drop(course);
        let seen = published(&mut events).await;
        assert_eq!(
            syncs_of(&seen),
            [&SyncEvent::Started, &SyncEvent::Failed(Problem::Internal)]
        );
        assert_eq!(core.status().problem, Some(Problem::TokenRefused));
    }

    #[tokio::test]
    async fn a_later_try_does_not_take_the_place_of_an_earlier_one() {
        let (core, _fake) = test_core().await;
        let in_minutes = |minutes| {
            core.now()
                .checked_add(jiff::SignedDuration::from_mins(minutes))
                .expect("a time")
        };
        let asked = || {
            let engine = locked(&core.inner.engine);
            (engine.wants.retry_at, engine.wants.full_at)
        };
        core.retry_at(in_minutes(10));
        core.pull_again_at(in_minutes(10));
        let (retry, full) = asked();
        let (retry, full) = (retry.expect("a try"), full.expect("a pull"));
        core.retry_at(in_minutes(20));
        core.pull_again_at(in_minutes(20));
        assert_eq!(asked(), (Some(retry), Some(full)), "the later waits");
        core.retry_at(in_minutes(5));
        core.pull_again_at(in_minutes(5));
        let (sooner_retry, sooner_full) = asked();
        assert!(sooner_retry < Some(retry) && sooner_full < Some(full));
    }

    #[tokio::test]
    async fn a_cycle_that_is_dropped_before_its_end_says_interrupted_once() {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let mut course = Course::new(core.clone(), 1);
        course.begin();
        course.sent = 2;
        drop(course);
        let seen = published(&mut events).await;
        let ends: Vec<_> = seen
            .iter()
            .filter_map(|event| match event {
                Event::Sync(SyncEvent::Ended(summary)) => Some(summary),
                _ => None,
            })
            .collect();
        assert_eq!(ends.len(), 1);
        assert!(ends[0].interrupted && ends[0].sent == 2 && ends[0].problem.is_none());
        // A cycle that never began says nothing.
        let course = Course::new(core.clone(), 2);
        drop(course);
        assert!(published(&mut events).await.is_empty());
    }
}
