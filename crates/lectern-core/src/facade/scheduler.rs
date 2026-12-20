// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The engine: the scheduler task that decides when a cycle runs, the state
//! that it and the commands share, and what pauses and stops it. The cycle
//! itself is in [`cycle`].
//!
//! # The scheduler
//!
//! One task, started by the startup task once the account is read. It holds
//! the core **weakly** and lets go of it while it sleeps, so a core that
//! nobody holds any more is not kept alive by it. It wakes when told
//! ([`Core::queued`], an account command ending, the network coming back, a
//! sync asked for) or when the next thing is due (the interval, the debounce
//! of the actions, the retry of a push that was put off), and then
//! [`Core::consider`] either starts a cycle or says when to look again.
//!
//! A cycle is a task of its own, so that stopping it does not stop the
//! scheduler. Its handle is registered **in the same critical section** of the
//! engine's mutex that looks at [`Engine::paused`], so a cycle never starts
//! after an account command raised the pause and before it stopped what ran.
//!
//! # Giving way
//!
//! The downloads are the long part of a cycle: on a first connection they
//! are thousands of texts. A cycle that is downloading ([`Phase::Downloading`])
//! gives way to what becomes due, a push (the debounce of a change, the retry
//! of what was put off) or a pull (a sync asked for, the interval, a pause
//! that ended): the scheduler tells it ([`Decision::GiveWay`]), the cycle
//! drops the downloads, which the prefetch allows at any point, and ends as
//! any cycle does, with what it stored said in its summary. The next cycle
//! starts what is due, and its downloads go on with what is left. A text or an
//! image in flight is thrown away, but for an extraction that cannot be
//! stopped, which ends by itself.
//!
//! A pull is what the user asked for, or what the interval and the end of a
//! pause bring, and the downloads give way to it at once. A push does not: a
//! person who reads sends a place every few seconds, and each would stop the
//! downloads. A push cuts only downloads that had [`LONGEST_DEBOUNCE`], thirty
//! seconds, since they began, so that a change waits no longer than that plus
//! its own debounce, and the downloads go on at least that long between two
//! pushes.
//!
//! A cycle that sends or receives is never told to give way: it ends, and the
//! scheduler is woken when it does, and when the downloads begin.
//!
//! # Stopping a cycle for a command
//!
//! A command of the account stops the cycle ([`Core::stop_cycle`]) and gives
//! back what it was for: a full cycle is asked for again, and a cycle of
//! actions has its push asked for. The command holds the pause, so the cycle
//! begins when the command ends, and sees the account as the command left it;
//! a command that changes nothing (a token that does not work, a question
//! answered with Cancel) has not made the push or the pull any less due.
//!
//! # Locks
//!
//! The engine's mutex is taken before the session's, never the other way: the
//! scheduler reads the network and the life of the core with the engine
//! locked, so that a cycle it registers is found by [`Core::set_network`] and
//! by `close`, which change the one and the other first and then take the
//! engine to stop what runs.
//!
//! # Pausing
//!
//! An account command raises [`Engine::paused`] **in the method, when it is
//! called**, not after it takes the account's place: with the keyring waiting
//! for a password a cycle could otherwise still send what the user just chose
//! not to send. The [`Paused`] guard lowers it, and wakes the scheduler, when
//! the command ends or is dropped.

pub(super) mod cycle;

use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::{timeout_at, Instant};

use self::cycle::Kind;
use super::app::{locked, Core, Inner};
use super::lifecycle::PATIENCE;
use super::state::Network;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::settings::SyncInterval;
use crate::secrets::SecretStore;
use crate::sync::account;

/// How long after the last change a push waits, so that a burst of changes
/// goes up together.
const DEBOUNCE: Duration = Duration::from_secs(2);

/// The longest a burst of changes puts the push off, counted from the first.
const LONGEST_DEBOUNCE: Duration = Duration::from_secs(30);

/// How long the last push of a disconnect may take, unless a test says less.
const PUSH_LIMIT: Duration = Duration::from_secs(8);

/// How long after a failure of the network or of Instapaper a full cycle tries
/// again, one wait for each failure in a row. After the last, the interval is
/// what is left, as for a cycle that ran clean.
const RETRIES: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_mins(5),
    Duration::from_mins(15),
];

/// How far a cycle has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    /// It has not begun to send.
    Starting,
    /// The queue goes up.
    Sending,
    /// The changes come.
    Receiving,
    /// The texts and the images come: the only part that gives way to
    /// another cycle.
    Downloading,
}

/// The cycle that runs.
#[derive(Debug)]
pub struct Running {
    /// Which cycle it is: the one that ends only clears its own entry.
    pub id: u64,
    pub kind: Kind,
    pub phase: Phase,
    /// Told to a cycle in its downloads when something else is due.
    pub give_way: Arc<Notify>,
    /// It was told to give way, and has not ended yet.
    pub giving_way: bool,
    /// When its downloads began: a push waits until they had their while.
    pub since: Option<Instant>,
    pub handle: JoinHandle<()>,
}

impl Running {
    /// A cycle of `kind` that has not begun to send.
    pub fn new(id: u64, kind: Kind, give_way: Arc<Notify>, handle: JoinHandle<()>) -> Self {
        Self {
            id,
            kind,
            phase: Phase::Starting,
            give_way,
            giving_way: false,
            since: None,
            handle,
        }
    }
}

/// What the scheduler has been asked for and has not done yet.
#[derive(Debug, Default)]
pub struct Wants {
    /// A full cycle: the start, a sync asked for, the network back, the switch
    /// turned on.
    pub full: bool,
    /// When to send what the commands queued (the debounce ends).
    pub actions_at: Option<Instant>,
    /// When the first change of the burst that `actions_at` waits for was
    /// queued: the debounce is counted from the last, but never ends later
    /// than [`LONGEST_DEBOUNCE`] after this.
    pub actions_first: Option<Instant>,
    /// When to try again what the outbox put off, or what a 429 held back:
    /// the push and the downloads, with no pull.
    pub retry_at: Option<Instant>,
    /// When to pull again, after a pause that held the pull back: a full cycle.
    pub full_at: Option<Instant>,
}

/// The tasks that the engine started and the reasons not to start a cycle.
#[derive(Debug)]
pub struct Engine {
    /// The one task that decides when a cycle runs.
    pub scheduler: Option<JoinHandle<()>>,
    /// The cycle that runs, if one does.
    pub cycle: Option<Running>,
    /// The queries and the downloads still running, which `close` aborts.
    pub queries: Vec<AbortHandle>,
    /// How many account commands are called and not ended: while above zero,
    /// no cycle starts. The check of it and the registration of a new cycle's
    /// handle are one critical section of the mutex that holds this.
    pub paused: u32,
    /// When the scheduler will wake next without being told.
    pub next_due: Option<Instant>,
    pub wants: Wants,
    /// "Check for New Items", as the settings have it.
    pub interval: SyncInterval,
    /// When the last cycle that asked for everything began.
    pub last_start: Option<Instant>,
    /// How many cycles were started: the id of the next.
    pub started: u64,
    /// How long the last push of a disconnect may take. It is shorter than the
    /// patience of `close`, so that closing the app cuts it and the disconnect
    /// still ends. A field for the tests, which do not wait eight seconds.
    pub push_limit: Duration,
    /// The most that `close` takes to wait for the commands in flight, for the
    /// token of a disconnect and for the library, all three together. A field
    /// for the tests, which do not wait ten seconds.
    pub close_patience: Duration,
    /// How many pulls in a row failed for the network or for Instapaper.
    pub pull_failures: usize,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            scheduler: None,
            cycle: None,
            queries: Vec::new(),
            paused: 0,
            next_due: None,
            wants: Wants::default(),
            interval: SyncInterval::HalfHour,
            last_start: None,
            started: 0,
            push_limit: PUSH_LIMIT,
            close_patience: PATIENCE,
            pull_failures: 0,
        }
    }
}

/// What the scheduler does when it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// A cycle of this kind starts now, and [`Engine::started`] is its id.
    Start(Kind),
    /// The cycle that runs is downloading, and something else is due: it is
    /// told to stop what it does and end, and the next look starts what is due.
    GiveWay,
    /// None starts: look again at this time, or when told.
    Wait(Option<Instant>),
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    /// What is due at `now`. `blocked`: the network is away or the core
    /// closes. Starting a cycle takes what was asked for, and the caller
    /// registers the cycle's handle before it lets go of the engine.
    ///
    /// A pull that a pause held back stays asked for unless this cycle pulls:
    /// a cycle with no pull does not take it away.
    pub fn decide(&mut self, now: Instant, blocked: bool) -> Decision {
        // A cycle that was stopped before it began has no end of its own.
        if self
            .cycle
            .as_ref()
            .is_some_and(|running| running.handle.is_finished())
        {
            self.cycle = None;
        }
        if self.paused > 0 || blocked {
            return Decision::Wait(None);
        }
        let interval_due = self
            .interval
            .duration()
            .zip(self.last_start)
            .map(|(every, last)| last + every);
        let full = self.wants.full
            || [interval_due, self.wants.full_at]
                .into_iter()
                .flatten()
                .any(|at| at <= now);
        let actions = [self.wants.actions_at, self.wants.retry_at]
            .into_iter()
            .flatten()
            .any(|at| at <= now);
        if let Some(running) = &mut self.cycle {
            // A cycle that sends or receives is not interrupted: it ends, and
            // whoever lifts what holds the next back wakes the scheduler. The
            // downloads give way to what is due, and the scheduler looks again
            // when the next thing is.
            if running.phase != Phase::Downloading || running.giving_way {
                return Decision::Wait(None);
            }
            // A pull is what the user asked for, or what the interval or a pause
            // that ended brings, and the downloads give way to it at once. A
            // push waits until they had [`LONGEST_DEBOUNCE`], so that a person
            // who reads, and sends a place every few seconds, does not stop
            // them all.
            let turn = running.since.map_or(now, |since| since + LONGEST_DEBOUNCE);
            if full || (actions && turn <= now) {
                running.giving_way = true;
                return Decision::GiveWay;
            }
            let waits = [
                interval_due,
                self.wants.actions_at.map(|at| at.max(turn)),
                self.wants.retry_at.map(|at| at.max(turn)),
                self.wants.full_at,
            ]
            .into_iter()
            .flatten()
            .min();
            self.next_due = waits;
            return Decision::Wait(waits);
        }
        let kind = if full {
            self.last_start = Some(now);
            Kind::Full
        } else if actions {
            Kind::Actions
        } else {
            let waits = [
                interval_due,
                self.wants.actions_at,
                self.wants.retry_at,
                self.wants.full_at,
            ]
            .into_iter()
            .flatten()
            .min();
            self.next_due = waits;
            return Decision::Wait(waits);
        };
        self.wants = Wants {
            full_at: self.wants.full_at.filter(|_| !full),
            ..Wants::default()
        };
        self.started += 1;
        self.next_due = None;
        Decision::Start(kind)
    }

    /// Whether an account command stands in the way of a cycle.
    pub fn is_paused(&self) -> bool {
        self.paused > 0
    }

    /// A command queued a change for Instapaper at `now`. The push waits for
    /// [`DEBOUNCE`] after the last change of a burst, and never for more than
    /// [`LONGEST_DEBOUNCE`] after the first.
    pub fn queue_at(&mut self, now: Instant) {
        let first = *self.wants.actions_first.get_or_insert(now);
        self.wants.actions_at = Some((now + DEBOUNCE).min(first + LONGEST_DEBOUNCE));
    }

    /// A cycle of `kind` was stopped before it could end, by a command that
    /// went on to change nothing, maybe: what it was for is asked for again.
    pub fn give_back(&mut self, kind: Kind, now: Instant) {
        match kind {
            Kind::Full => self.wants.full = true,
            Kind::Actions => self.wants.retry_at = Some(now),
        }
    }

    /// How long a full cycle waits to try again, after a pull or a push that
    /// met no network or a failing Instapaper; `None` when it has tried often
    /// enough, and the interval is what is left.
    pub fn retry_wait(&mut self) -> Option<Duration> {
        let wait = RETRIES.get(self.pull_failures).copied();
        self.pull_failures = self.pull_failures.saturating_add(1);
        wait
    }

    /// Keeps `query` to be aborted by `close`, and forgets the ones that
    /// ended.
    pub fn track(&mut self, query: AbortHandle) {
        self.queries.retain(|other| !other.is_finished());
        self.queries.push(query);
    }

    /// Aborts the scheduler, the cycle and the queries, and hands back the
    /// two handles to wait for. Nothing is left to start again.
    pub fn stop_all(&mut self) -> Vec<JoinHandle<()>> {
        for query in self.queries.drain(..) {
            query.abort();
        }
        let mut handles = Vec::new();
        let cycle = self.cycle.take().map(|running| running.handle);
        for handle in [self.scheduler.take(), cycle].into_iter().flatten() {
            handle.abort();
            handles.push(handle);
        }
        handles
    }
}

/// An account command that is called and has not ended: no cycle starts while
/// it lives, and the scheduler is woken when it ends.
#[derive(Debug)]
#[must_use = "the cycle is held back while this lives"]
pub struct Paused {
    engine: Arc<Mutex<Engine>>,
    wake: Arc<Notify>,
}

impl Paused {
    /// Raises the count of [`Engine::paused`]. Does not wait.
    pub fn new(engine: &Arc<Mutex<Engine>>, wake: &Arc<Notify>) -> Self {
        locked(engine).paused += 1;
        Self {
            engine: Arc::clone(engine),
            wake: Arc::clone(wake),
        }
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        let mut engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        engine.paused = engine.paused.saturating_sub(1);
        drop(engine);
        self.wake.notify_one();
    }
}

#[doc(hidden)]
impl<C: ApiConnector, S> Core<C, S> {
    /// Pauses the cycle until the returned guard is dropped. An account
    /// command calls it in its method.
    pub fn pause(&self) -> Paused {
        Paused::new(&self.inner.engine, &self.inner.wake)
    }

    /// Keeps `query` to be aborted when the core closes. Nothing is kept for
    /// a core that is closing: the one that asks aborts it itself.
    pub fn track(&self, query: AbortHandle) {
        if self.inner.life.is_closing() {
            query.abort();
        } else {
            locked(&self.inner.engine).track(query);
        }
    }

    /// Asks for a full cycle, and wakes the scheduler.
    pub fn want_full(&self) {
        locked(&self.inner.engine).wants.full = true;
        self.inner.wake.notify_one();
    }

    /// A sync that the user asked for: a full cycle, unless the one that runs
    /// is full and has yet to pull, which will bring what the user wants. A
    /// cycle that only sends, or one that pulled already, does not.
    pub fn want_full_unless_pulling(&self) {
        let mut engine = locked(&self.inner.engine);
        let will_pull = engine.cycle.as_ref().is_some_and(|running| {
            !running.handle.is_finished()
                && running.kind == Kind::Full
                && running.phase < Phase::Receiving
        });
        if !will_pull {
            engine.wants.full = true;
        }
        drop(engine);
        self.inner.wake.notify_one();
    }

    /// The cycle `id` has come to `phase`. The scheduler looks again when the
    /// downloads begin: something may have become due meanwhile.
    pub(super) fn enter(&self, id: u64, phase: Phase) {
        let mut engine = locked(&self.inner.engine);
        let Some(running) = engine.cycle.as_mut().filter(|running| running.id == id) else {
            return;
        };
        running.phase = phase;
        running.since = (phase == Phase::Downloading).then(Instant::now);
        drop(engine);
        if phase == Phase::Downloading {
            self.inner.wake.notify_one();
        }
    }

    /// A pull or a push met no network, or an Instapaper that fails: a full
    /// cycle tries again in a minute, then in five, then in fifteen, and then
    /// the interval is what is left, unless a change waits in the queue: it
    /// goes on trying every fifteen minutes, whatever the interval says, with
    /// `Manual` that has none. With nothing waiting the tries stop.
    pub(super) fn try_again_later(&self) {
        let waits = locked(&self.inner.status).waiting > 0;
        let mut engine = locked(&self.inner.engine);
        let last = waits.then_some(RETRIES[RETRIES.len() - 1]);
        let Some(wait) = engine.retry_wait().or(last) else {
            return;
        };
        let at = Instant::now() + wait;
        engine.wants.full_at = Some(engine.wants.full_at.map_or(at, |before| before.min(at)));
        drop(engine);
        self.inner.wake.notify_one();
    }

    /// A pull came to its end: the next failure is the first again.
    pub(super) fn tries_over(&self) {
        locked(&self.inner.engine).pull_failures = 0;
    }

    /// A command queued something for Instapaper: the scheduler looks at the
    /// outbox when the debounce ends, and `Status.waiting` says how many
    /// changes wait. Does not wait: the count is read on the runtime, and
    /// published as a change of status.
    pub fn queued(&self)
    where
        C: 'static,
        S: Send + Sync + 'static,
    {
        locked(&self.inner.engine).queue_at(Instant::now());
        self.inner.wake.notify_one();
        let Ok(library) = self.library() else {
            return;
        };
        let core = self.clone();
        drop(self.inner.runtime.spawn(async move {
            if let Ok(waiting) = library
                .call(|connection| account::waiting(connection))
                .await
            {
                core.update_status(|status| status.waiting = waiting);
            }
        }));
    }

    /// What the interface tells the core about the network. Does not wait.
    /// Going away stops the cycle that runs, and coming back asks for a full
    /// one.
    pub(super) fn set_network(&self, network: Network) {
        if self.inner.life.is_closing() {
            return;
        }
        let changed = locked(&self.inner.session).set_network(network);
        self.update_status(|status| status.network = network);
        if !changed {
            return;
        }
        match network {
            Network::Offline => {
                // Not awaited: the cycle ends by itself, and says so.
                if let Some(running) = locked(&self.inner.engine).cycle.take() {
                    running.handle.abort();
                }
            }
            Network::Online => {
                let mut engine = locked(&self.inner.engine);
                engine.wants.full = true;
                // A network that comes back is a new chance.
                engine.pull_failures = 0;
            }
        }
        self.inner.wake.notify_one();
    }

    /// Asks for the cycle that runs to stop, and waits for it to be gone. An
    /// account command calls it after it took its place, with the pause
    /// raised, so that no other begins.
    ///
    /// What the cycle was for is asked for again: a command that ends without
    /// changing the account (a token that does not work, a question that is
    /// answered with Cancel) has not made it any less due. The cycle that
    /// follows the command sees the account as the command left it.
    pub async fn stop_cycle(&self) {
        let running = {
            let mut engine = locked(&self.inner.engine);
            let running = engine.cycle.take();
            if let Some(running) = &running {
                engine.give_back(running.kind, Instant::now());
            }
            running
        };
        if let Some(running) = running {
            running.handle.abort();
            // It is gone when this answers: what it held is let go.
            let _ = running.handle.await;
        }
    }

    /// Whether a cycle runs now.
    pub fn is_cycling(&self) -> bool {
        locked(&self.inner.engine)
            .cycle
            .as_ref()
            .is_some_and(|running| !running.handle.is_finished())
    }
}

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    /// Starts the scheduler. Once, by the startup task.
    pub(super) fn start_scheduler(&self) {
        let (weak, wake) = (Arc::downgrade(&self.inner), Arc::clone(&self.inner.wake));
        let handle = self.inner.runtime.spawn(schedule(weak, wake));
        if let Some(old) = locked(&self.inner.engine).scheduler.replace(handle) {
            old.abort();
        }
    }

    /// Starts the cycle that is due, if one is and nothing stands in its way,
    /// and says when to look again.
    ///
    /// Nothing stands in the way of a cycle but an account command (the pause),
    /// a cycle that runs, the network that is away, and a core that closes: in
    /// each case whoever lifts it wakes the scheduler, so there is nothing to
    /// wait for and the answer is `None`.
    fn consider(&self) -> Option<Instant> {
        // The network and the life of the core are read with the engine
        // locked: `set_network` and `close` change them first and then take
        // the engine to stop what runs, so a cycle that is registered here
        // either sees the change or is found and stopped by them.
        let mut engine = locked(&self.inner.engine);
        let blocked = locked(&self.inner.session).network() == Network::Offline
            || self.inner.life.is_closing();
        match engine.decide(Instant::now(), blocked) {
            Decision::Start(kind) => {
                // The handle is registered before the lock is let go: a
                // command that raises the pause finds the cycle to stop.
                let id = engine.started;
                let give_way = Arc::new(Notify::new());
                let handle = self.inner.runtime.spawn(cycle::run(
                    self.clone(),
                    id,
                    kind,
                    Arc::clone(&give_way),
                ));
                engine.cycle = Some(Running::new(id, kind, give_way, handle));
                None
            }
            Decision::GiveWay => {
                if let Some(running) = &engine.cycle {
                    running.give_way.notify_one();
                }
                None
            }
            Decision::Wait(until) => until,
        }
    }
}

/// The task of the scheduler: look, start what is due, sleep until the next
/// thing or until told. The core is let go while it sleeps.
async fn schedule<C, S>(core: Weak<Inner<C, S>>, wake: Arc<Notify>)
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    loop {
        let until = {
            let Some(inner) = core.upgrade() else {
                return;
            };
            if inner.life.is_closing() {
                return;
            }
            Core { inner }.consider()
        };
        match until {
            Some(at) => {
                // Woken or due: either way it looks again.
                let _ = timeout_at(at, wake.notified()).await;
            }
            None => wake.notified().await,
        }
    }
}

#[cfg(test)]
mod behavior;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facade::events::Event;
    use crate::facade::testing::test_core;

    const SECOND: Duration = Duration::from_secs(1);
    const MINUTE: Duration = Duration::from_secs(60);

    fn engine() -> (Engine, Instant) {
        (Engine::new(), Instant::now())
    }

    #[test]
    fn a_cycle_is_held_back_while_an_account_command_is_called() {
        let engine = Arc::new(Mutex::new(Engine::new()));
        let wake = Arc::new(Notify::new());
        assert!(!locked(&engine).is_paused());
        let first = Paused::new(&engine, &wake);
        let second = Paused::new(&engine, &wake);
        assert_eq!(locked(&engine).paused, 2);
        drop(first);
        assert!(locked(&engine).is_paused(), "one command is still there");
        drop(second);
        assert!(!locked(&engine).is_paused());
    }

    #[tokio::test]
    async fn the_scheduler_is_woken_when_a_command_ends() {
        let engine = Arc::new(Mutex::new(Engine::new()));
        let wake = Arc::new(Notify::new());
        let paused = Paused::new(&engine, &wake);
        drop(paused);
        tokio::time::timeout(Duration::from_secs(5), wake.notified())
            .await
            .expect("woken");
    }

    #[tokio::test]
    async fn stopping_everything_aborts_what_runs_and_leaves_nothing_to_start() {
        let mut engine = Engine::new();
        let forever = || tokio::spawn(std::future::pending::<()>());
        engine.scheduler = Some(forever());
        engine.cycle = Some(Running::new(
            1,
            Kind::Full,
            Arc::new(Notify::new()),
            forever(),
        ));
        let query = forever();
        engine.queries.push(query.abort_handle());
        let handles = engine.stop_all();
        assert_eq!(handles.len(), 2);
        for handle in handles {
            assert!(handle.await.unwrap_err().is_cancelled());
        }
        let query = tokio::time::timeout(Duration::from_secs(5), query)
            .await
            .expect("the query was aborted");
        assert!(query.unwrap_err().is_cancelled());
        assert!(engine.scheduler.is_none() && engine.cycle.is_none());
        assert!(engine.queries.is_empty());
    }

    #[tokio::test]
    async fn a_query_that_comes_to_a_core_that_closes_is_aborted_at_once() {
        let (core, _fake) = test_core().await;
        let query = tokio::spawn(std::future::pending::<()>());
        core.track(query.abort_handle());
        assert_eq!(locked(&core.inner.engine).queries.len(), 2, "kept to close");
        let late = tokio::spawn(std::future::pending::<()>());
        core.inner.life.begin_closing();
        core.track(late.abort_handle());
        let late = tokio::time::timeout(Duration::from_secs(5), late)
            .await
            .expect("the late query was aborted");
        assert!(late.unwrap_err().is_cancelled());
        assert_eq!(locked(&core.inner.engine).queries.len(), 2, "not kept");
        query.abort();
    }

    fn running(phase: Phase) -> Running {
        let handle = tokio::spawn(std::future::pending::<()>());
        let mut running = Running::new(1, Kind::Full, Arc::new(Notify::new()), handle);
        running.phase = phase;
        running
    }

    #[tokio::test]
    async fn only_the_downloads_give_way_and_only_to_what_is_due() {
        let (mut engine, now) = engine();
        // A cycle that sends or receives is not interrupted, whatever is due.
        for phase in [Phase::Starting, Phase::Sending, Phase::Receiving] {
            engine.cycle = Some(running(phase));
            engine.wants.full = true;
            assert_eq!(engine.decide(now, false), Decision::Wait(None), "{phase:?}");
        }
        // The downloads wait for what is due later, and the scheduler wakes
        // for it.
        engine.wants = Wants::default();
        engine.cycle = Some(running(Phase::Downloading));
        engine.wants.actions_at = Some(now + 2 * SECOND);
        engine.wants.retry_at = Some(now + 5 * SECOND);
        assert_eq!(
            engine.decide(now, false),
            Decision::Wait(Some(now + 2 * SECOND))
        );
        // What is due makes them give way, once, and takes nothing away.
        assert_eq!(engine.decide(now + 2 * SECOND, false), Decision::GiveWay);
        assert_eq!(engine.decide(now + 2 * SECOND, false), Decision::Wait(None));
        assert_eq!(engine.wants.actions_at, Some(now + 2 * SECOND));
        assert_eq!(engine.started, 0, "no cycle starts while the other ends");
        // A pause or no network holds everything, the downloads included.
        engine.cycle = Some(running(Phase::Downloading));
        engine.paused = 1;
        assert_eq!(engine.decide(now + 3 * SECOND, false), Decision::Wait(None));
        engine.paused = 0;
        assert_eq!(engine.decide(now + 3 * SECOND, true), Decision::Wait(None));
        // The ask for a sync that came while it downloaded.
        engine.wants.full = true;
        assert_eq!(engine.decide(now + 3 * SECOND, false), Decision::GiveWay);
    }

    /// A cycle that has been downloading since `since`.
    fn downloading_since(since: Instant) -> Running {
        let mut running = running(Phase::Downloading);
        running.since = Some(since);
        running
    }

    #[tokio::test]
    async fn a_push_cuts_only_the_downloads_that_had_thirty_seconds_and_a_pull_cuts_at_once() {
        let (mut engine, start) = engine();
        // A change, at three seconds, whose debounce ends at five.
        engine.cycle = Some(downloading_since(start));
        engine.queue_at(start + 3 * SECOND);
        let turn = start + LONGEST_DEBOUNCE;
        assert_eq!(
            engine.decide(start + 5 * SECOND, false),
            Decision::Wait(Some(turn)),
            "the debounce is over, and the downloads are not"
        );
        assert_eq!(
            engine.decide(turn - Duration::from_millis(1), false),
            Decision::Wait(Some(turn))
        );
        assert_eq!(engine.decide(turn, false), Decision::GiveWay);
        // What a push that was put off waits the same.
        let (mut engine, start) = engine_downloading();
        engine.wants.retry_at = Some(start + 10 * SECOND);
        assert_eq!(
            engine.decide(start + 10 * SECOND, false),
            Decision::Wait(Some(start + LONGEST_DEBOUNCE))
        );
        assert_eq!(
            engine.decide(start + LONGEST_DEBOUNCE, false),
            Decision::GiveWay
        );
        // A sync asked for, the interval and the end of a pause do not.
        let (mut engine, start) = engine_downloading();
        engine.wants.full = true;
        assert_eq!(engine.decide(start + SECOND, false), Decision::GiveWay);
        let (mut engine, start) = engine_downloading();
        engine.wants.full_at = Some(start + 5 * SECOND);
        assert_eq!(
            engine.decide(start + SECOND, false),
            Decision::Wait(Some(start + 5 * SECOND))
        );
        assert_eq!(engine.decide(start + 5 * SECOND, false), Decision::GiveWay);
        let (mut engine, start) = engine_downloading();
        engine.last_start = Some(start);
        assert_eq!(
            engine.decide(start + 30 * MINUTE - SECOND, false),
            Decision::Wait(Some(start + 30 * MINUTE))
        );
        assert_eq!(engine.decide(start + 30 * MINUTE, false), Decision::GiveWay);
    }

    fn engine_downloading() -> (Engine, Instant) {
        let (mut engine, start) = engine();
        engine.cycle = Some(downloading_since(start));
        (engine, start)
    }

    #[tokio::test]
    async fn a_change_waits_for_the_downloads_no_more_than_thirty_seconds_and_its_own_delay() {
        for queued in [0_u32, 1, 5, 28, 29, 30, 31, 45, 120] {
            let (mut engine, start) = engine_downloading();
            let queued_at = start + queued * SECOND;
            engine.queue_at(queued_at);
            let cut = (queued..=queued + 40)
                .find(|second| engine.decide(start + *second * SECOND, false) == Decision::GiveWay)
                .expect("the downloads give way");
            // Its debounce, or the turn of the downloads: the later.
            assert_eq!(cut, (queued + 2).max(30), "queued at {queued}");
            assert!(
                cut - queued <= 30 + 2,
                "queued at {queued}: waited {}",
                cut - queued
            );
        }
        // A burst that goes on for two minutes is cut at thirty seconds.
        let (mut engine, start) = engine_downloading();
        for tick in 0..120 {
            engine.queue_at(start + tick * SECOND);
        }
        assert_eq!(
            engine.decide(start + 29 * SECOND, false),
            Decision::Wait(Some(start + 30 * SECOND))
        );
        assert_eq!(engine.decide(start + 30 * SECOND, false), Decision::GiveWay);
    }

    #[tokio::test]
    async fn the_downloads_know_when_they_began_and_the_other_phases_do_not() {
        let (core, _fake) = test_core().await;
        locked(&core.inner.engine).cycle = Some(running(Phase::Starting));
        let since = || {
            locked(&core.inner.engine)
                .cycle
                .as_ref()
                .and_then(|c| c.since)
        };
        core.enter(1, Phase::Sending);
        assert_eq!(since(), None);
        core.enter(1, Phase::Downloading);
        let began = since().expect("they began");
        assert!(began.elapsed() < Duration::from_secs(5));
        // Another cycle's phase is no business of this one.
        core.enter(2, Phase::Receiving);
        assert_eq!(since(), Some(began));
    }

    #[tokio::test]
    async fn a_sync_asked_for_is_excused_only_by_a_full_cycle_that_has_yet_to_pull() {
        let (core, _fake) = test_core().await;
        let ask = |kind, phase| {
            let mut engine = locked(&core.inner.engine);
            engine.wants.full = false;
            let handle = tokio::spawn(std::future::pending::<()>());
            let mut running = Running::new(1, kind, Arc::new(Notify::new()), handle);
            running.phase = phase;
            engine.cycle = Some(running);
            drop(engine);
            core.want_full_unless_pulling();
            locked(&core.inner.engine).wants.full
        };
        assert!(!ask(Kind::Full, Phase::Starting), "it will pull");
        assert!(!ask(Kind::Full, Phase::Sending), "it will pull");
        assert!(ask(Kind::Full, Phase::Receiving), "it pulled already");
        assert!(ask(Kind::Full, Phase::Downloading), "it pulled already");
        assert!(ask(Kind::Actions, Phase::Sending), "it never pulls");
        locked(&core.inner.engine).cycle = None;
        core.want_full_unless_pulling();
        assert!(locked(&core.inner.engine).wants.full, "no cycle runs");
    }

    #[tokio::test]
    async fn a_cycle_that_was_stopped_is_asked_for_again_as_what_it_was() {
        let (core, _fake) = test_core().await;
        locked(&core.inner.engine).cycle = Some(running(Phase::Sending));
        core.stop_cycle().await;
        assert!(locked(&core.inner.engine).wants.full);
        let mut engine = Engine::new();
        let now = Instant::now();
        engine.give_back(Kind::Actions, now);
        assert!(!engine.wants.full);
        assert_eq!(engine.decide(now, false), Decision::Start(Kind::Actions));
        // Nothing to give back when no cycle ran.
        locked(&core.inner.engine).wants = Wants::default();
        core.stop_cycle().await;
        assert!(!locked(&core.inner.engine).wants.full);
    }

    #[test]
    fn a_burst_of_changes_puts_the_push_off_by_the_debounce_and_by_no_more_than_thirty_seconds() {
        let (mut engine, start) = engine();
        engine.queue_at(start);
        assert_eq!(engine.wants.actions_at, Some(start + 2 * SECOND));
        engine.queue_at(start + SECOND);
        assert_eq!(engine.wants.actions_at, Some(start + 3 * SECOND));
        for tick in 2..80 {
            engine.queue_at(start + SECOND * tick);
        }
        assert_eq!(engine.wants.actions_at, Some(start + 30 * SECOND));
        // The push that goes up takes the burst away, and the next is a new one.
        engine.wants = Wants::default();
        engine.queue_at(start + 100 * SECOND);
        assert_eq!(engine.wants.actions_at, Some(start + 102 * SECOND));
    }

    #[test]
    fn a_failure_is_tried_again_after_a_minute_then_five_then_fifteen_and_then_not() {
        let mut engine = Engine::new();
        assert_eq!(engine.retry_wait(), Some(MINUTE));
        assert_eq!(engine.retry_wait(), Some(5 * MINUTE));
        assert_eq!(engine.retry_wait(), Some(15 * MINUTE));
        assert_eq!(engine.retry_wait(), None, "the interval is what is left");
        assert_eq!(engine.retry_wait(), None);
        engine.pull_failures = 0;
        assert_eq!(engine.retry_wait(), Some(MINUTE));
    }

    #[tokio::test]
    async fn the_core_asks_for_a_full_cycle_for_each_wait_and_forgets_them_when_a_pull_ends() {
        let (core, _fake) = test_core().await;
        let wait = || {
            locked(&core.inner.engine)
                .wants
                .full_at
                .take()
                .map(|at| at.saturating_duration_since(Instant::now()))
        };
        core.try_again_later();
        assert!(wait().expect("a try") > Duration::from_secs(55));
        core.try_again_later();
        assert!(wait().expect("a second try") > Duration::from_mins(4));
        core.tries_over();
        core.try_again_later();
        assert!(wait().expect("the first again") <= MINUTE);
        // The network that comes back is a new chance, too.
        core.try_again_later();
        core.try_again_later();
        core.try_again_later();
        assert_eq!(locked(&core.inner.engine).pull_failures, 4);
        core.set_network(Network::Online);
        assert_eq!(locked(&core.inner.engine).pull_failures, 0);
    }

    #[test]
    fn nothing_starts_until_something_is_asked() {
        let (mut engine, now) = engine();
        assert_eq!(engine.decide(now, false), Decision::Wait(None));
        assert_eq!(engine.started, 0);
    }

    #[test]
    fn a_full_cycle_that_was_asked_for_starts_once() {
        let (mut engine, now) = engine();
        engine.wants.full = true;
        assert_eq!(engine.decide(now, false), Decision::Start(Kind::Full));
        assert_eq!(engine.started, 1);
        assert_eq!(engine.last_start, Some(now));
        assert!(!engine.wants.full, "what was asked for is taken");
        // Nothing runs yet, but nothing more was asked: the interval waits.
        assert_eq!(
            engine.decide(now, false),
            Decision::Wait(Some(now + 30 * MINUTE))
        );
    }

    #[test]
    fn the_interval_starts_a_full_cycle_when_it_is_over() {
        let (mut engine, now) = engine();
        engine.wants.full = true;
        assert_eq!(engine.decide(now, false), Decision::Start(Kind::Full));
        let almost = now + 30 * MINUTE - SECOND;
        assert_eq!(
            engine.decide(almost, false),
            Decision::Wait(Some(now + 30 * MINUTE))
        );
        assert_eq!(
            engine.decide(now + 30 * MINUTE, false),
            Decision::Start(Kind::Full)
        );
        assert_eq!(engine.last_start, Some(now + 30 * MINUTE));
    }

    #[test]
    fn a_new_interval_counts_from_the_last_start() {
        let (mut engine, now) = engine();
        engine.wants.full = true;
        engine.decide(now, false);
        engine.interval = SyncInterval::QuarterHour;
        assert_eq!(
            engine.decide(now + 15 * MINUTE, false),
            Decision::Start(Kind::Full)
        );
        engine.interval = SyncInterval::Day;
        assert_eq!(
            engine.decide(now + 16 * MINUTE, false),
            Decision::Wait(Some(now + 15 * MINUTE + 24 * 60 * MINUTE))
        );
    }

    #[test]
    fn with_the_interval_manual_only_what_is_asked_for_starts() {
        let (mut engine, now) = engine();
        engine.interval = SyncInterval::Manual;
        engine.wants.full = true;
        assert_eq!(engine.decide(now, false), Decision::Start(Kind::Full));
        let far = now + 1000 * 60 * MINUTE;
        assert_eq!(engine.decide(far, false), Decision::Wait(None));
        engine.wants.full = true;
        assert_eq!(engine.decide(far, false), Decision::Start(Kind::Full));
    }

    #[tokio::test]
    async fn a_command_the_network_or_a_cycle_that_runs_holds_everything_back() {
        let (mut engine, now) = engine();
        engine.wants.full = true;
        engine.wants.actions_at = Some(now);
        assert_eq!(engine.decide(now, true), Decision::Wait(None), "no network");
        engine.paused = 1;
        assert_eq!(engine.decide(now, false), Decision::Wait(None), "a command");
        engine.paused = 0;
        let running = tokio::spawn(std::future::pending::<()>());
        engine.cycle = Some(Running::new(
            1,
            Kind::Full,
            Arc::new(Notify::new()),
            running,
        ));
        assert_eq!(engine.decide(now, false), Decision::Wait(None), "a cycle");
        assert_eq!(engine.started, 0);
        // What was asked for is still there when the way is clear.
        let running = engine.cycle.take().expect("a cycle").handle;
        running.abort();
        assert_eq!(engine.decide(now, false), Decision::Start(Kind::Full));
    }

    #[tokio::test]
    async fn a_cycle_that_was_stopped_before_it_began_does_not_hold_the_scheduler() {
        let (mut engine, now) = engine();
        let never = tokio::spawn(std::future::pending::<()>());
        never.abort();
        let _ = never.abort_handle();
        engine.cycle = Some(Running::new(1, Kind::Full, Arc::new(Notify::new()), never));
        engine.wants.full = true;
        // The abort takes effect on the next turn of the runtime.
        tokio::task::yield_now().await;
        assert_eq!(engine.decide(now, false), Decision::Start(Kind::Full));
    }

    #[test]
    fn the_changes_that_were_queued_go_up_after_the_debounce() {
        let (mut engine, now) = engine();
        engine.wants.actions_at = Some(now + DEBOUNCE);
        assert_eq!(
            engine.decide(now, false),
            Decision::Wait(Some(now + DEBOUNCE))
        );
        assert_eq!(
            engine.decide(now + DEBOUNCE, false),
            Decision::Start(Kind::Actions)
        );
        assert_eq!(engine.last_start, None, "the interval is not restarted");
        assert_eq!(engine.wants.actions_at, None);
    }

    #[test]
    fn a_retry_of_the_outbox_starts_a_cycle_with_no_pull() {
        let (mut engine, now) = engine();
        engine.wants.retry_at = Some(now + 60 * SECOND);
        assert_eq!(
            engine.decide(now, false),
            Decision::Wait(Some(now + 60 * SECOND))
        );
        assert_eq!(
            engine.decide(now + 60 * SECOND, false),
            Decision::Start(Kind::Actions)
        );
    }

    #[test]
    fn a_cycle_with_no_pull_leaves_the_pull_that_a_pause_held_back() {
        let (mut engine, now) = engine();
        engine.wants.full_at = Some(now + 10 * SECOND);
        engine.wants.actions_at = Some(now);
        assert_eq!(engine.decide(now, false), Decision::Start(Kind::Actions));
        assert_eq!(engine.wants.full_at, Some(now + 10 * SECOND));
        assert_eq!(
            engine.decide(now + 5 * SECOND, false),
            Decision::Wait(Some(now + 10 * SECOND))
        );
        assert_eq!(
            engine.decide(now + 10 * SECOND, false),
            Decision::Start(Kind::Full)
        );
        assert_eq!(engine.wants.full_at, None, "a cycle that pulls takes it");
    }

    #[tokio::test]
    async fn a_command_that_queues_updates_the_count_that_waits_and_asks_for_a_push() {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        core.library()
            .expect("a library")
            .call(|connection| {
                connection.execute_batch(
                    "INSERT INTO outbox (id, item_id, remote_id, action, created_at)
                     VALUES (1, NULL, 509, 'delete', 100)",
                )?;
                Ok(())
            })
            .await
            .expect("a change in the queue");
        core.queued();
        assert!(locked(&core.inner.engine).wants.actions_at.is_some());
        let event = tokio::time::timeout(Duration::from_secs(5), events.next())
            .await
            .expect("an event");
        assert!(matches!(event, Some(Event::Status(status)) if status.waiting == 1));
        assert_eq!(core.status().waiting, 1);
    }

    #[tokio::test]
    async fn the_network_is_not_changed_in_a_closing_core() {
        let (core, _fake) = test_core().await;
        core.inner.life.begin_closing();
        core.set_network(Network::Online);
        assert_eq!(core.status().network, Network::Offline);
    }
}
