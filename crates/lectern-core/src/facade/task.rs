// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a command or a query hands back: the work is already on its way, on
//! the runtime that the core was given, and the answer is a future.
//!
//! Calling a method of the core never blocks and never needs a runtime on the
//! calling thread, so a screen calls it from the thread of GTK, in the handler
//! of a click. The work does not run on that thread, nor on whatever polls the
//! future: it began on the core's runtime when the method was called, and
//! polling the answer only waits for it. The answer is `Send`, so a screen can
//! hand it to whatever runs its futures.
//!
//! The two types differ in what dropping them does:
//!
//! - [`Task`] is a **command**: it runs to its end whatever happens to the
//!   handle. A screen that forgets to wait for an archive, a delete or a save
//!   still gets it done, and learns by the events.
//! - [`Attempt`] is a **query**, or an account attempt whose dialog may close:
//!   dropping it stops it, at its next wait. What a library call has begun
//!   still ends (the library cannot stop a call), but nothing waits for it.
//!
//! A work that panics, or that is stopped because the core was closed, is
//! [`FacadeError::Closed`].

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use super::FacadeError;

/// What the work answers.
type Answer<T> = Result<T, FacadeError>;

enum State<T> {
    Running(JoinHandle<Answer<T>>),
    Ready(Option<Answer<T>>),
}

/// The answer of a command, on its way. It runs to its end even if this is
/// dropped; see the [module](self).
#[must_use = "the answer says whether the command worked: await it, or `detach` it to say that nobody asks"]
pub struct Task<T> {
    state: State<T>,
}

// Nothing in it is pinned: the answer is only moved out once.
impl<T> Unpin for Task<T> {}

impl<T: Send + 'static> Task<T> {
    /// Starts `work` on `runtime`.
    pub(super) fn spawn(
        runtime: &Handle,
        work: impl Future<Output = Answer<T>> + Send + 'static,
    ) -> Self {
        Self {
            state: State::Running(runtime.spawn(work)),
        }
    }

    /// An answer that is known already: what a `Door` of a screen's own test
    /// gives back.
    pub fn ready(answer: Answer<T>) -> Self {
        Self {
            state: State::Ready(Some(answer)),
        }
    }

    /// Says that nobody waits for the answer: the command goes on, and the
    /// events tell what came of it.
    pub fn detach(self) {}
}

impl<T> Future for Task<T> {
    type Output = Answer<T>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        match &mut self.state {
            State::Running(join) => {
                let answer = std::task::ready!(Pin::new(join).poll(context));
                // A join handle polled again after its answer panics: this
                // one is answered, and a second poll finds nothing.
                self.state = State::Ready(None);
                Poll::Ready(answer.unwrap_or(Err(FacadeError::Closed)))
            }
            State::Ready(answer) => {
                // Polled again after the answer: it is the end of the core.
                Poll::Ready(answer.take().unwrap_or(Err(FacadeError::Closed)))
            }
        }
    }
}

impl<T> fmt::Debug for Task<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Task").finish_non_exhaustive()
    }
}

/// The answer of a query, or of an attempt to connect, on its way. Dropping it
/// stops the work; see the [module](self).
#[must_use = "dropping an `Attempt` stops it: await it"]
pub struct Attempt<T> {
    task: Task<T>,
}

impl<T> Unpin for Attempt<T> {}

impl<T: Send + 'static> Attempt<T> {
    /// Starts `work` on `runtime`.
    pub(super) fn spawn(
        runtime: &Handle,
        work: impl Future<Output = Answer<T>> + Send + 'static,
    ) -> Self {
        Self {
            task: Task::spawn(runtime, work),
        }
    }

    /// An answer that is known already: what a `Door` of a screen's own test
    /// gives back.
    pub fn ready(answer: Answer<T>) -> Self {
        Self {
            task: Task::ready(answer),
        }
    }
}

impl<T> Future for Attempt<T> {
    type Output = Answer<T>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.task).poll(context)
    }
}

impl<T> Drop for Attempt<T> {
    fn drop(&mut self) {
        if let State::Running(join) = &self.task.state {
            join.abort();
        }
    }
}

impl<T> fmt::Debug for Attempt<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attempt").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::sync::oneshot;
    use tokio::time::timeout;

    use super::*;

    fn is_send_and_unpin<T: Send + Unpin>() {}

    #[test]
    fn the_handles_cross_threads_and_need_no_pinning() {
        is_send_and_unpin::<Task<Vec<u8>>>();
        is_send_and_unpin::<Attempt<Vec<u8>>>();
    }

    /// Sets a flag when it is dropped: the sign that a work was stopped.
    struct Dropped(Arc<AtomicBool>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn the_work_of_a_task_begins_before_anyone_waits_for_it() {
        let (started, begun) = oneshot::channel();
        let task = Task::spawn(&Handle::current(), async move {
            let _ = started.send(());
            Ok(7)
        });
        // Not polled yet, and the work is running.
        timeout(Duration::from_secs(5), begun)
            .await
            .expect("the work began")
            .expect("it said so");
        assert_eq!(task.await, Ok(7));
    }

    #[test]
    fn a_task_can_be_called_from_a_thread_that_has_no_runtime() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime");
        let (told, answer) = std::sync::mpsc::channel();
        // This test thread has no runtime: as the thread of GTK has none.
        let task = Task::spawn(runtime.handle(), async move {
            let _ = told.send("it ran");
            Ok(())
        });
        assert_eq!(answer.recv_timeout(Duration::from_secs(5)), Ok("it ran"));
        runtime.block_on(async { assert_eq!(task.await, Ok(())) });
    }

    #[tokio::test]
    async fn a_dropped_task_still_does_its_work() {
        let (done, finished) = oneshot::channel();
        let task = Task::spawn(&Handle::current(), async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let _ = done.send(());
            Ok(())
        });
        drop(task);
        timeout(Duration::from_secs(5), finished)
            .await
            .expect("the command ended")
            .expect("it said so");
    }

    #[tokio::test]
    async fn a_detached_task_does_its_work_too() {
        let (done, finished) = oneshot::channel();
        Task::spawn(&Handle::current(), async move {
            let _ = done.send(());
            Ok(())
        })
        .detach();
        timeout(Duration::from_secs(5), finished)
            .await
            .expect("the command ended")
            .expect("it said so");
    }

    #[tokio::test]
    async fn a_dropped_attempt_stops_its_work() {
        let stopped = Arc::new(AtomicBool::new(false));
        let guard = Dropped(Arc::clone(&stopped));
        let (started, begun) = oneshot::channel();
        let attempt: Attempt<()> = Attempt::spawn(&Handle::current(), async move {
            let _guard = guard;
            let _ = started.send(());
            tokio::time::sleep(Duration::from_secs(3600)).await;
            Ok(())
        });
        begun.await.expect("the work began");
        drop(attempt);
        for _ in 0..500 {
            if stopped.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the work of a dropped attempt went on");
    }

    #[tokio::test]
    async fn an_attempt_that_is_waited_for_answers() {
        let attempt = Attempt::spawn(&Handle::current(), async { Ok("answer") });
        assert_eq!(attempt.await, Ok("answer"));
    }

    #[tokio::test]
    async fn the_error_of_the_work_is_the_answer() {
        let task: Task<()> = Task::spawn(&Handle::current(), async { Err(FacadeError::Offline) });
        assert_eq!(task.await, Err(FacadeError::Offline));
    }

    #[tokio::test]
    async fn a_work_that_panics_answers_closed() {
        let task: Task<()> = Task::spawn(&Handle::current(), async {
            panic!("a test of a work that panics");
        });
        assert_eq!(task.await, Err(FacadeError::Closed));
    }

    #[tokio::test]
    async fn an_answer_known_in_advance_needs_no_runtime_work() {
        assert_eq!(Task::ready(Ok(1)).await, Ok(1));
        assert_eq!(
            Attempt::<()>::ready(Err(FacadeError::Closed)).await,
            Err(FacadeError::Closed)
        );
    }

    #[tokio::test]
    async fn a_task_polled_again_after_its_answer_does_not_panic() {
        let runtime = Handle::current();
        let mut task = Task::spawn(&runtime, async { Ok(7) });
        assert_eq!((&mut task).await, Ok(7));
        // As a `select` that polls both of its arms once more would.
        assert_eq!((&mut task).await, Err(FacadeError::Closed));
        let mut attempt = Attempt::spawn(&runtime, async { Ok(8) });
        assert_eq!((&mut attempt).await, Ok(8));
        assert_eq!((&mut attempt).await, Err(FacadeError::Closed));
        // And one whose answer was known in advance.
        let mut ready = Task::ready(Ok(9));
        assert_eq!((&mut ready).await, Ok(9));
        assert_eq!((&mut ready).await, Err(FacadeError::Closed));
    }
}
