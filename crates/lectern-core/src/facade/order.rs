// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The order of the commands: they reach the library in the order they were
//! called, from one thread, without anyone waiting for anyone.
//!
//! A method of the core spawns its work on the runtime, and two tasks that are
//! spawned one after the other may start in either order: `set_liked(item,
//! true)` followed by `set_liked(item, false)` could leave the article liked.
//! So a command does not wait for its turn in its task: it **takes its place in
//! the queue inside the method**, on the thread that calls it, and only then
//! spawns. The task finishes the wait.
//!
//! The queue is a fair `tokio::sync::Mutex` (it hands the lock out in the
//! order it was asked for), and the place is taken by polling the `lock_owned`
//! future once with a waker that does nothing: that puts the command in the
//! line, and the first real poll, in the task, only replaces the waker. A
//! chain of `oneshot` channels, one command waiting for the one before, would
//! do the same until a command that waits is dropped: the ones after it would
//! then run before the one that was ahead of it. A place that is dropped leaves
//! the line and nobody behind it is let through early.
//!
//! There are two queues, with no lock between them held in the wrong order:
//!
//! - the **articles'**: held for one call to the library, with the entry of
//!   Undo that it makes and the events that it sends, so that the list of Undo
//!   and the stream of events are in the order of the changes;
//! - the **account's**: held by `connect`, `replace_account`, `disconnect`,
//!   `finish_disconnect`, `set_sync` and the undo of a disconnect, for as long
//!   as they run, keyring and network included.
//!
//! `undo` and `undo_last` take a place in both, because they do not know what
//! they undo until their turn comes: the entry may be the one that a command
//! ahead of them is about to make. They wait for the articles', look at the
//! entry, and then **let go of the articles' place before they wait for the
//! account's**, which they do only if the entry is a disconnect
//! ([`undo_turns`]); otherwise they let go of the account's place at once.
//! Nobody holds one queue while it waits for the other: an undo waiting for a
//! `connect` that waits for the keyring holds up the account's queue and
//! nothing else, and two undos that took their places apart cannot lock each
//! other. An undo of a disconnect then names the entry by its id, since the
//! last one may have changed while it waited.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio::task::unconstrained;

use super::undo::UndoId;

/// The two queues.
#[derive(Debug, Default)]
pub struct Order {
    articles: Arc<Mutex<()>>,
    account: Arc<Mutex<()>>,
}

type Waiting = Pin<Box<dyn Future<Output = OwnedMutexGuard<()>> + Send>>;

/// A place in a queue: a future that is ready when every place taken before it
/// has been let go, and that gives the guard to hold while the command runs.
///
/// It is taken on the calling thread and awaited in the task. Dropping it,
/// before or after it is ready, lets go of the place.
#[must_use = "a place in the queue is taken to be awaited, in the task of the command"]
pub struct Turn {
    ready: Option<OwnedMutexGuard<()>>,
    waiting: Waiting,
}

impl Turn {
    /// Takes a place in the line of `queue` now.
    pub(super) fn take(queue: &Arc<Mutex<()>>) -> Self {
        // `unconstrained` keeps this poll out of the budget of whatever task
        // runs it: the place is taken on any thread, tokio's or not.
        let mut waiting: Waiting = Box::pin(unconstrained(Arc::clone(queue).lock_owned()));
        let ready = match waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(guard) => Some(guard),
            Poll::Pending => None,
        };
        Self { ready, waiting }
    }
}

impl Future for Turn {
    type Output = OwnedMutexGuard<()>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        match self.ready.take() {
            Some(guard) => Poll::Ready(guard),
            None => self.waiting.as_mut().poll(context),
        }
    }
}

impl Order {
    pub fn new() -> Self {
        Self::default()
    }

    /// A place in the articles' queue, for a command that changes the library.
    pub fn articles(&self) -> Turn {
        Turn::take(&self.articles)
    }

    /// A place in the account's queue.
    pub fn account(&self) -> Turn {
        Turn::take(&self.account)
    }

    /// A place in both queues, the articles' first, for `undo` and `undo_last`.
    pub fn both(&self) -> (Turn, Turn) {
        (self.articles(), self.account())
    }
}

/// What an undo holds once it knows what it undoes: the articles' place for
/// an entry of an article, the account's for the disconnect, never both.
pub struct Held {
    /// The articles' place: held while the entry is undone, and its events
    /// sent. `None` for the disconnect.
    pub articles: Option<OwnedMutexGuard<()>>,
    /// The account's place, only when the entry is the disconnect of the
    /// account.
    pub account: Option<OwnedMutexGuard<()>>,
    /// The disconnect that was the entry when the undo looked, with the
    /// articles' place in hand. The undo takes **that** entry by its id
    /// (`take_undo(Some(id))`), not the last one, which may have changed while
    /// the undo waited for the account's place; and if another undo took it
    /// meanwhile, there is nothing to undo. `None` for an entry of an article.
    pub disconnect: Option<UndoId>,
}

/// Waits for the turns of an undo: the articles' first; then, with `look` (the
/// look at the entry the undo is about to take, made with the articles' place
/// in hand, which answers the id of the entry if it is the disconnect of the
/// account), the account's, if there is one. Otherwise the account's place is
/// let go at once, and the commands of the account that were queued behind it
/// go on. For a disconnect the articles' place is let go **before** the
/// account's is waited for: the undo of a disconnect that waits for a
/// `connect` at the keyring holds no article command up.
pub async fn undo_turns(
    (articles, account): (Turn, Turn),
    look: impl FnOnce() -> Option<UndoId>,
) -> Held {
    let articles = articles.await;
    if let Some(id) = look() {
        drop(articles);
        Held {
            articles: None,
            account: Some(account.await),
            disconnect: Some(id),
        }
    } else {
        drop(account);
        Held {
            articles: Some(articles),
            account: None,
            disconnect: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex as Std;
    use std::time::Duration;

    use tokio::time::timeout;

    use super::*;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("a runtime")
    }

    #[test]
    fn places_taken_in_a_row_run_in_that_order_even_when_some_are_dropped_or_panic() {
        let runtime = runtime();
        let order = Order::new();
        let seen = Arc::new(Std::new(Vec::new()));
        let tasks: Vec<_> = (0..3_000_usize)
            .map(|n| {
                let place = order.articles();
                let seen = seen.clone();
                let task = runtime.spawn(async move {
                    let _held = place.await;
                    seen.lock().expect("the list").push(n);
                    tokio::task::yield_now().await;
                    assert!(n % 11 != 5, "a command that panics, with its place");
                });
                if n % 7 == 3 {
                    task.abort();
                }
                task
            })
            .collect();
        runtime.block_on(async {
            for task in tasks {
                let _ = task.await;
            }
        });
        let seen = seen.lock().expect("the list");
        assert!(
            seen.is_sorted(),
            "the commands ran out of the order of the calls"
        );
        assert!(
            (0..3_000).filter(|n| n % 7 != 3).all(|n| seen.contains(&n)),
            "a command that was not dropped did not run"
        );
    }

    #[test]
    fn two_commands_are_never_inside_the_queue_at_once() {
        let runtime = runtime();
        let order = Order::new();
        let inside = Arc::new(AtomicUsize::new(0));
        let overlaps = Arc::new(AtomicUsize::new(0));
        let tasks: Vec<_> = (0..2_000)
            .map(|_| {
                let place = order.articles();
                let (inside, overlaps) = (inside.clone(), overlaps.clone());
                runtime.spawn(async move {
                    let _held = place.await;
                    if inside.fetch_add(1, Ordering::SeqCst) > 0 {
                        overlaps.fetch_add(1, Ordering::SeqCst);
                    }
                    tokio::task::yield_now().await;
                    inside.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        runtime.block_on(async {
            for task in tasks {
                task.await.expect("a command");
            }
        });
        assert_eq!(overlaps.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn places_taken_inside_one_busy_task_keep_their_order() {
        // The calls are made from one task that has used its budget: the
        // place is taken all the same, and in the order of the calls.
        let runtime = runtime();
        let order = Order::new();
        let seen = Arc::new(Std::new(Vec::new()));
        runtime.block_on(async {
            let hold = order.articles().await;
            let tasks: Vec<_> = (0..1_000_usize)
                .map(|n| {
                    let (place, seen) = (order.articles(), seen.clone());
                    tokio::spawn(async move {
                        let _held = place.await;
                        seen.lock().expect("the list").push(n);
                    })
                })
                .collect();
            drop(hold);
            for task in tasks {
                task.await.expect("a command");
            }
        });
        assert!(seen.lock().expect("the list").is_sorted());
    }

    #[tokio::test]
    async fn a_place_that_is_dropped_leaves_the_line_and_the_ones_behind_it_go_on() {
        let order = Order::new();
        let first = order.articles().await;
        let second = order.articles();
        let third = order.articles();
        drop(second);
        let mut third = Box::pin(third);
        assert!(
            timeout(Duration::from_millis(30), &mut third)
                .await
                .is_err(),
            "the third waits for the first"
        );
        drop(first);
        timeout(Duration::from_secs(5), third)
            .await
            .expect("the third goes on once the first lets go");
    }

    #[tokio::test]
    async fn the_two_queues_do_not_wait_for_each_other() {
        let order = Order::new();
        let _articles = order.articles().await;
        timeout(Duration::from_secs(5), order.account())
            .await
            .expect("the account's queue is free while an article is held");
    }

    #[tokio::test]
    async fn an_undo_waits_for_the_commands_called_before_it() {
        let order = Order::new();
        let command = order.articles().await;
        let turns = order.both();
        let mut undo = Box::pin(undo_turns(turns, || None));
        assert!(
            timeout(Duration::from_millis(30), &mut undo).await.is_err(),
            "the undo waits for the command that was called first"
        );
        drop(command);
        let held = timeout(Duration::from_secs(5), undo)
            .await
            .expect("the undo goes on");
        assert!(held.account.is_none() && held.articles.is_some());
    }

    #[tokio::test]
    async fn an_undo_of_an_article_lets_the_account_commands_behind_it_go() {
        let order = Order::new();
        let turns = order.both();
        let later = order.account();
        let held = undo_turns(turns, || None).await;
        // The undo still holds the articles' queue, and the account's is free.
        assert!(held.account.is_none() && held.articles.is_some());
        timeout(Duration::from_secs(5), later)
            .await
            .expect("an account command behind an undo of an article goes on");
    }

    #[tokio::test]
    async fn an_undo_of_a_disconnect_holds_the_account_queue_until_it_is_done() {
        let order = Order::new();
        let turns = order.both();
        let later = order.account();
        let id = a_disconnect();
        let held = undo_turns(turns, || Some(id)).await;
        assert!(held.account.is_some() && held.articles.is_none());
        assert_eq!(held.disconnect, Some(id));
        let mut later = Box::pin(later);
        assert!(
            timeout(Duration::from_millis(30), &mut later)
                .await
                .is_err(),
            "the account command waits for the undo of the disconnect"
        );
        drop(held);
        timeout(Duration::from_secs(5), later)
            .await
            .expect("it goes on when the undo ends");
    }

    /// The id of an entry of a disconnect, as a list of Undo gives it.
    fn a_disconnect() -> UndoId {
        use crate::facade::undo::{Step, UndoKind, UndoList};
        UndoList::new()
            .push(UndoKind::Disconnect, Step::Disconnect)
            .id
    }

    #[tokio::test]
    async fn an_undo_of_a_disconnect_that_waits_for_the_keyring_holds_no_article_up() {
        // A `connect` waits for the keyring with the account's place; the undo
        // of the disconnect is pressed; an article is archived.
        let order = Order::new();
        let connect = order.account().await;
        let turns = order.both();
        let id = a_disconnect();
        let undo = tokio::spawn(async move {
            let held = undo_turns(turns, || Some(id)).await;
            held.disconnect
        });
        let archive = order.articles();
        timeout(Duration::from_secs(5), archive)
            .await
            .expect("an article command goes on while the account waits");
        assert!(!undo.is_finished(), "the undo waits for the connect");
        drop(connect);
        let undone = timeout(Duration::from_secs(5), undo)
            .await
            .expect("the undo goes on")
            .expect("a task");
        assert_eq!(undone, Some(id));
    }

    #[tokio::test]
    async fn two_undos_that_took_their_places_apart_do_not_lock_each_other() {
        // The first took its place in the articles' queue, the second took
        // both, and the first went on to the account's: the places are
        // crossed.
        let order = Order::new();
        let articles = order.articles();
        let other = order.both();
        let account = order.account();
        let id = a_disconnect();
        let one = tokio::spawn(async move {
            let _held = undo_turns((articles, account), || Some(id)).await;
        });
        let two = tokio::spawn(async move {
            let _held = undo_turns(other, || None).await;
        });
        timeout(Duration::from_secs(5), async {
            one.await.expect("a task");
            two.await.expect("a task");
        })
        .await
        .expect("both undos ended");
    }

    #[test]
    fn undos_that_take_their_places_from_two_threads_do_not_lock_each_other() {
        let runtime = runtime();
        let id = a_disconnect();
        for _ in 0..200 {
            let order = Arc::new(Order::new());
            let gate = Arc::new(std::sync::Barrier::new(2));
            let threads: Vec<_> = (0..2_usize)
                .map(|thread| {
                    let (order, gate, handle) =
                        (order.clone(), gate.clone(), runtime.handle().clone());
                    std::thread::spawn(move || {
                        gate.wait();
                        (0..20_usize)
                            .map(|n| {
                                let turns = order.both();
                                let disconnect = (n + thread) % 2 == 0;
                                handle.spawn(async move {
                                    let _held =
                                        undo_turns(turns, || disconnect.then_some(id)).await;
                                    tokio::task::yield_now().await;
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            let tasks: Vec<_> = threads
                .into_iter()
                .flat_map(|thread| thread.join().expect("a thread"))
                .collect();
            runtime
                .block_on(async {
                    timeout(Duration::from_secs(10), async {
                        for task in tasks {
                            task.await.expect("an undo");
                        }
                    })
                    .await
                })
                .expect("the undos ended: the places did not lock up");
        }
    }

    #[test]
    fn a_mix_of_commands_undos_and_account_commands_never_locks_up() {
        // Fixed pseudo-random mix: articles, account, undo of an article and
        // undo of a disconnect, some dropped before they run.
        let runtime = runtime();
        let order = Order::new();
        let done = Arc::new(AtomicUsize::new(0));
        let mut seed = 0x9e37_79b9_u32;
        let mut tasks = Vec::new();
        for n in 0..4_000_u32 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let done = done.clone();
            let task = match (seed >> 16) % 4 {
                0 => {
                    let place = order.articles();
                    runtime.spawn(async move {
                        let _held = place.await;
                        tokio::task::yield_now().await;
                        done.fetch_add(1, Ordering::SeqCst);
                    })
                }
                1 => {
                    let place = order.account();
                    runtime.spawn(async move {
                        let _held = place.await;
                        tokio::time::sleep(Duration::from_micros(50)).await;
                        done.fetch_add(1, Ordering::SeqCst);
                    })
                }
                kind => {
                    let turns = order.both();
                    let disconnect = (kind == 3).then(a_disconnect);
                    runtime.spawn(async move {
                        let _held = undo_turns(turns, || disconnect).await;
                        tokio::task::yield_now().await;
                        done.fetch_add(1, Ordering::SeqCst);
                    })
                }
            };
            if n % 9 == 4 {
                task.abort();
            }
            tasks.push(task);
        }
        let all = async {
            for task in tasks {
                let _ = task.await;
            }
        };
        runtime
            .block_on(async { timeout(Duration::from_secs(60), all).await })
            .expect("every command ended: the queues did not lock up");
        assert!(done.load(Ordering::SeqCst) > 3_000);
    }
}
