// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The engine's state: the scheduler, the cycle, and what pauses them; and the
//! calls that tell the engine something happened.
//!
//! **Written by the engine's executor** (part B, with `lifecycle`, `accounts`
//! and `session`): the scheduler task, the cycle and `set_network`'s stopping
//! of it. What is here is the state that `Inner` holds, with its tests, so
//! that the other half of part B can call [`Core::queued`] and the account
//! commands can pause the cycle.
//!
//! # Pausing
//!
//! An account command raises [`Engine::paused`] **in the method, when it is
//! called**, not after it takes the account's place: with the keyring waiting
//! for a password a cycle could otherwise still send what the user just chose
//! not to send. The [`Paused`] guard lowers it, and wakes the scheduler, when
//! the command ends or is dropped.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::Notify;
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::Instant;

use super::app::{locked, Core};
use super::state::Network;
use crate::instapaper::ApiConnector;
use crate::sync::account;

/// The tasks that the engine started and the reasons not to start a cycle.
#[derive(Debug, Default)]
pub struct Engine {
    /// The one task that decides when a cycle runs.
    pub scheduler: Option<JoinHandle<()>>,
    /// The cycle that runs, if one does.
    pub cycle: Option<JoinHandle<()>>,
    /// The queries and the downloads still running, which `close` aborts.
    pub queries: Vec<AbortHandle>,
    /// How many account commands are called and not ended: while above zero,
    /// no cycle starts. The check of it and the registration of a new cycle's
    /// handle are one critical section of the mutex that holds this.
    pub paused: u32,
    /// When the scheduler will wake next without being told.
    pub next_due: Option<Instant>,
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether an account command stands in the way of a cycle.
    pub fn is_paused(&self) -> bool {
        self.paused > 0
    }

    /// Aborts the scheduler, the cycle and the queries, and hands back the
    /// two handles to wait for. Nothing is left to start again.
    pub fn stop_all(&mut self) -> Vec<JoinHandle<()>> {
        for query in self.queries.drain(..) {
            query.abort();
        }
        let mut handles = Vec::new();
        for handle in [self.scheduler.take(), self.cycle.take()]
            .into_iter()
            .flatten()
        {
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

    /// A command queued something for Instapaper: the scheduler looks at the
    /// outbox after its debounce, and `Status.waiting` says how many changes
    /// wait. Does not wait: the count is read on the runtime, and published as
    /// a change of status.
    pub fn queued(&self)
    where
        C: 'static,
        S: Send + Sync + 'static,
    {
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
    /// The state and its event are written; stopping the cycle when the
    /// network goes away, and starting one when it comes back, are the
    /// scheduler's (part B).
    pub(super) fn set_network(&self, network: Network) {
        if self.inner.life.is_closing() {
            return;
        }
        let changed = locked(&self.inner.session).set_network(network);
        self.update_status(|status| status.network = network);
        if changed {
            self.inner.wake.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facade::testing::test_core;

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
        tokio::time::timeout(std::time::Duration::from_secs(5), wake.notified())
            .await
            .expect("woken");
    }

    #[tokio::test]
    async fn stopping_everything_aborts_what_runs_and_leaves_nothing_to_start() {
        let mut engine = Engine::new();
        let forever = || tokio::spawn(std::future::pending::<()>());
        engine.scheduler = Some(forever());
        engine.cycle = Some(forever());
        let query = forever();
        engine.queries.push(query.abort_handle());
        let handles = engine.stop_all();
        assert_eq!(handles.len(), 2);
        for handle in handles {
            assert!(handle.await.unwrap_err().is_cancelled());
        }
        assert!(query.await.unwrap_err().is_cancelled());
        assert!(engine.scheduler.is_none() && engine.cycle.is_none());
        assert!(engine.queries.is_empty());
    }

    #[tokio::test]
    async fn a_command_that_queues_updates_the_count_that_waits_and_wakes_the_scheduler() {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(
            events.next().await,
            Some(crate::facade::events::Event::Reload)
        );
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
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            core.inner.wake.notified(),
        )
        .await
        .expect("the scheduler is woken");
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.next())
            .await
            .expect("an event");
        assert!(
            matches!(event, Some(crate::facade::events::Event::Status(status)) if status.waiting == 1)
        );
        assert_eq!(core.status().waiting, 1);
    }

    #[tokio::test]
    async fn the_network_is_not_changed_in_a_closing_core() {
        let (core, _fake) = test_core().await;
        core.inner.life.begin_closing();
        core.set_network(Network::Offline);
        assert_eq!(core.status().network, Network::Online);
    }
}
