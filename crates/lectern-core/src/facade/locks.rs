// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The locks of the core, in one place, with their guards. Internal to the
//! core (`#[doc(hidden)]`; the items are `pub` only so that the compiler does
//! not call them dead until part B uses them).
//!
//! # The order
//!
//! A task takes locks only in increasing order, and the leaf mutexes
//! (`std::sync::Mutex`, held for a few instructions and never across an
//! `await`) last:
//!
//! ```text
//! life (read)  <  account  <  cycle gate  <  images gate  <  leaf mutexes
//!                  articles' queue: taken alone, for one call to the library
//!                  search gate: taken alone, before one call to the library
//! ```
//!
//! - **`life`** ([`Life`]): every command in flight is a reader; `close` is the
//!   writer. A reader is taken **in the method, on the thread that calls it**
//!   ([`Life::enter`], `try_read_owned`, which never waits), not in the task:
//!   a command called just before `close` is then either refused with
//!   `Closed` or counted, never lost in between. It is taken once per call: a
//!   second read behind a waiting writer would deadlock.
//! - **The account's queue** and **the articles' queue** are in
//!   [`order`](super::order): fair mutexes whose place is taken in the method.
//! - **The cycle gate** ([`Gates::cycle`]): one push, pull or prefetch cycle at
//!   a time, and `disconnect`'s last push.
//! - **The images gate** ([`Gates::images_read`], [`Gates::images_write`]):
//!   readers are whoever stores a text or an image; the writer is the cleaning
//!   of the cache, which must not run beside them.
//! - **The search gate** ([`SearchGate`]): one search at a time, and a search
//!   that the next one replaced does not run.
//!
//! The cycle never takes `life`, the account's queue or the articles' queue, so
//! a command that holds one of those and stops the cycle waits for something
//! that waits for nothing of its own. Nothing that holds a lock waits for the
//! user: the one wait with no limit is the keyring, called holding only the
//! account's place. The closures given to the library never take a lock.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{
    Mutex, OwnedMutexGuard, OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock, TryLockError,
};
use tokio::time::timeout;

use super::order::Turn;
use super::FacadeError;

// --- Life --------------------------------------------------------------------

/// Whether the core is alive: its readers are the commands in flight, and
/// `close` waits for them.
#[derive(Debug, Default)]
pub struct Life {
    lock: Arc<RwLock<()>>,
    closing: AtomicBool,
}

/// A command in flight. Dropping it says the command ended.
#[derive(Debug)]
#[must_use = "a command holds it until it ends"]
pub struct Alive {
    _guard: OwnedRwLockReadGuard<()>,
}

/// `close` holds it from the moment the commands ended (or its patience did)
/// until the core is gone.
#[derive(Debug)]
#[must_use = "close holds it to the end"]
pub struct Closing {
    _guard: OwnedRwLockWriteGuard<()>,
}

impl Life {
    pub fn new() -> Self {
        Self::default()
    }

    /// Counts a command in flight, or says the core is closed. Never waits.
    pub fn enter(&self) -> Result<Alive, FacadeError> {
        if self.is_closing() {
            return Err(FacadeError::Closed);
        }
        match Arc::clone(&self.lock).try_read_owned() {
            Ok(guard) => Ok(Alive { _guard: guard }),
            // A writer holds the lock or waits for it: `close` has begun.
            Err(TryLockError { .. }) => Err(FacadeError::Closed),
        }
    }

    /// Whether `close` has begun: every method answers `Closed`.
    pub fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    /// Begins closing: from now on [`enter`](Self::enter) refuses. There is no
    /// way back.
    pub fn begin_closing(&self) {
        self.closing.store(true, Ordering::SeqCst);
    }

    /// Waits for the commands in flight to end, for at most `patience`. A
    /// command that waits for the keyring may wait longer than any patience:
    /// after it the close goes on, since the process is about to end, and what
    /// such a command had not written the next opening repairs. The answer
    /// says whether they all ended.
    pub async fn close(&self, patience: Duration) -> (Option<Closing>, bool) {
        self.begin_closing();
        match timeout(patience, Arc::clone(&self.lock).write_owned()).await {
            Ok(guard) => (Some(Closing { _guard: guard }), true),
            Err(_) => (None, false),
        }
    }
}

// --- The gates ---------------------------------------------------------------

/// One cycle, at its turn.
#[derive(Debug)]
#[must_use = "the cycle holds it until it ends"]
pub struct CycleTurn {
    _guard: OwnedMutexGuard<()>,
}

/// Something stores a text or an image.
#[derive(Debug)]
#[must_use = "held while the text or the image is stored"]
pub struct ImagesRead {
    _guard: OwnedRwLockReadGuard<()>,
}

/// The cleaning of the cache: nothing else stores a text or an image meanwhile.
#[derive(Debug)]
#[must_use = "held while the cache is cleaned"]
pub struct ImagesWrite {
    _guard: OwnedRwLockWriteGuard<()>,
}

/// The cycle gate and the images gate.
#[derive(Debug, Default)]
pub struct Gates {
    cycle: Arc<Mutex<()>>,
    images: Arc<RwLock<()>>,
}

impl Gates {
    pub fn new() -> Self {
        Self::default()
    }

    /// Waits for the cycle that runs. Fair: in the order asked.
    pub async fn cycle(&self) -> CycleTurn {
        CycleTurn {
            _guard: Arc::clone(&self.cycle).lock_owned().await,
        }
    }

    /// For anything that stores a text or an image.
    pub async fn images_read(&self) -> ImagesRead {
        ImagesRead {
            _guard: Arc::clone(&self.images).read_owned().await,
        }
    }

    /// For the cleaning of the cache. A writer that waits holds new readers
    /// back, and the old ones end.
    pub async fn images_write(&self) -> ImagesWrite {
        ImagesWrite {
            _guard: Arc::clone(&self.images).write_owned().await,
        }
    }
}

// --- The search gate ---------------------------------------------------------

/// One search at a time, and the last one wins: a search that the next one
/// replaced, while it waits for the gate or for the library, does not run.
///
/// The reviewer's trial of a gate whose guard stayed in the task found that
/// all eight searches of a burst ran: the guard must be **in the closure given
/// to the library**, and the closure must look at [`SearchGuard::is_current`]
/// before it does the work.
#[derive(Debug, Default)]
pub struct SearchGate {
    lock: Arc<Mutex<()>>,
    latest: Arc<AtomicU64>,
}

/// A search's place at the gate, taken in the method. A future that is ready
/// when the searches before it have let go; `None` if a newer search replaced
/// it meanwhile.
#[must_use = "a place at the gate is taken to be waited for, in the task of the search"]
pub struct SearchTurn {
    turn: Turn,
    mine: u64,
    latest: Arc<AtomicU64>,
}

/// Held by the closure of the library call for as long as it runs.
#[derive(Debug)]
#[must_use = "held by the closure of the search"]
pub struct SearchGuard {
    _guard: OwnedMutexGuard<()>,
    mine: u64,
    latest: Arc<AtomicU64>,
}

impl SearchGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes a place at the gate and makes every search before it stale.
    pub fn begin(&self) -> SearchTurn {
        let mine = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
        SearchTurn {
            turn: Turn::take(&self.lock),
            mine,
            latest: Arc::clone(&self.latest),
        }
    }
}

impl SearchTurn {
    /// Waits for the turn. `None` when a newer search replaced this one while
    /// it waited: it must not run, and its answer is of no use.
    pub async fn wait(self) -> Option<SearchGuard> {
        let guard = self.turn.await;
        let guard = SearchGuard {
            _guard: guard,
            mine: self.mine,
            latest: self.latest,
        };
        guard.is_current().then_some(guard)
    }
}

impl SearchGuard {
    /// Whether no newer search was asked for since this one. The closure of
    /// the library call looks at it first and does nothing when it is false.
    pub fn is_current(&self) -> bool {
        self.latest.load(Ordering::SeqCst) == self.mine
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use tokio::time::timeout;

    use super::*;

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn a_command_is_counted_in_the_method_and_refused_once_closing_begins() {
        let life = Life::new();
        let alive = life.enter().expect("an open core");
        life.begin_closing();
        assert!(life.is_closing());
        assert_eq!(life.enter().unwrap_err(), FacadeError::Closed);
        drop(alive);
        assert_eq!(life.enter().unwrap_err(), FacadeError::Closed);
    }

    #[tokio::test]
    async fn closing_waits_for_the_commands_in_flight() {
        let life = Arc::new(Life::new());
        let alive = life.enter().expect("an open core");
        let closing = tokio::spawn({
            let life = Arc::clone(&life);
            async move { life.close(LONG).await }
        });
        // A command called while `close` waits is refused, not lost: the
        // writer waits, and `try_read` never queues behind it.
        tokio::time::sleep(SHORT).await;
        assert_eq!(life.enter().unwrap_err(), FacadeError::Closed);
        assert!(!closing.is_finished(), "close waits for the command");
        drop(alive);
        let (guard, all_ended) = closing.await.expect("the close");
        assert!(guard.is_some() && all_ended);
    }

    #[tokio::test]
    async fn closing_goes_on_after_its_patience() {
        let life = Life::new();
        let _stuck = life.enter().expect("an open core");
        let (guard, all_ended) = life.close(SHORT).await;
        assert!(guard.is_none() && !all_ended);
        assert!(life.is_closing());
    }

    #[tokio::test]
    async fn one_cycle_at_a_time_in_the_order_asked() {
        let gates = Arc::new(Gates::new());
        let first = gates.cycle().await;
        let order = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut tasks = Vec::new();
        for n in 0..3 {
            let (gates, order) = (Arc::clone(&gates), Arc::clone(&order));
            tasks.push(tokio::spawn(async move {
                let _turn = gates.cycle().await;
                order.lock().expect("the list").push(n);
            }));
            // Each is in the line before the next is asked for.
            tokio::task::yield_now().await;
        }
        assert!(order.lock().expect("the list").is_empty());
        drop(first);
        for task in tasks {
            task.await.expect("a cycle");
        }
        assert_eq!(*order.lock().expect("the list"), [0, 1, 2]);
    }

    #[tokio::test]
    async fn the_cleaning_of_the_cache_waits_for_the_readers_and_holds_new_ones_back() {
        let gates = Arc::new(Gates::new());
        let reader = gates.images_read().await;
        // Two readers are fine together.
        let second = timeout(LONG, gates.images_read())
            .await
            .expect("a second reader");
        drop(second);
        let cleaning = tokio::spawn({
            let gates = Arc::clone(&gates);
            async move { gates.images_write().await }
        });
        tokio::time::sleep(SHORT).await;
        assert!(!cleaning.is_finished(), "the writer waits for the reader");
        // A reader that comes after the writer waits for it.
        let mut late = Box::pin(gates.images_read());
        assert!(timeout(SHORT, &mut late).await.is_err());
        drop(reader);
        let writer = timeout(LONG, cleaning)
            .await
            .expect("the writer went on")
            .expect("the task");
        assert!(
            timeout(SHORT, &mut late).await.is_err(),
            "the writer holds it"
        );
        drop(writer);
        let _late = timeout(LONG, late).await.expect("the reader goes on");
    }

    #[tokio::test]
    async fn a_burst_of_searches_runs_only_the_last_and_the_one_that_began() {
        let gate = SearchGate::new();
        let ran = Arc::new(AtomicUsize::new(0));
        let mut tasks = Vec::new();
        // The first search is under way when the others are asked for.
        let first = gate.begin();
        let first_guard = first.wait().await.expect("the first goes at once");
        for _ in 0..8 {
            let turn = gate.begin();
            let ran = Arc::clone(&ran);
            tasks.push(tokio::spawn(async move {
                let guard = turn.wait().await?;
                // What the closure of the library call does.
                guard
                    .is_current()
                    .then(|| ran.fetch_add(1, Ordering::SeqCst))
            }));
        }
        // The first one had begun: it is stale now, and its closure says so.
        assert!(!first_guard.is_current());
        drop(first_guard);
        for task in tasks {
            let _ = task.await.expect("a search");
        }
        assert_eq!(ran.load(Ordering::SeqCst), 1, "only the last of eight ran");
    }

    #[tokio::test]
    async fn a_search_dropped_while_it_waits_leaves_the_line() {
        let gate = SearchGate::new();
        let running = gate.begin().wait().await;
        let queued = gate.begin();
        drop(queued);
        drop(running);
        let next = timeout(LONG, gate.begin().wait())
            .await
            .expect("the line is free")
            .expect("and it is the current one");
        assert!(next.is_current());
    }
}
