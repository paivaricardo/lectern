// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A real core for the tests of an interface, on a fake Instapaper and a
//! keyring in memory. Compiled for this crate's tests and, with the `testing`
//! feature of `lectern-core`, for the tests of `lectern-gtk`.
//!
//! The feature only **adds** this file, the fake (`instapaper::fake`) and the
//! store in memory (`secrets::MemorySecretStore`): nothing that exists changes
//! with it on, so Cargo's unification of features cannot change what the app
//! does.
//!
//! The core is born **offline**: no cycle starts and nothing leaves the
//! machine, whatever the test does. It has a library that the test opened and
//! filled (in memory, or in a temporary folder), an Instapaper that is a
//! [`FakeInstapaper`] the test drives, and a [`MemorySecretStore`].

use std::path::PathBuf;
use std::sync::Arc;

use jiff::Timestamp;
use tokio::runtime::Handle;

use super::app::{AppCore, Clock, Core};
use super::paths::Paths;
use super::state::Network;
use super::FacadeError;
use crate::instapaper::fake::{FakeConnector, FakeInstapaper};
use crate::library::connection::Library;
use crate::secrets::MemorySecretStore;

/// A core under test, and what drives its surroundings.
pub struct Testing {
    /// What the interface holds.
    pub core: AppCore,
    /// The Instapaper behind it: seed it, make it fail, read its calls.
    pub fake: FakeInstapaper,
    /// The keyring behind it.
    pub secrets: Arc<MemorySecretStore>,
}

impl AppCore {
    /// A core on `library` (already opened, and filled as the test needs),
    /// born offline, with the system clock. `images` is the folder of the
    /// cache of images, in a temporary folder of the test.
    pub async fn for_testing(
        library: Library,
        runtime: Handle,
        images: impl Into<PathBuf>,
    ) -> Result<Testing, FacadeError> {
        Self::for_testing_with_clock(library, runtime, images, Arc::new(Timestamp::now)).await
    }

    /// The same, with a clock the test moves.
    pub async fn for_testing_with_clock(
        library: Library,
        runtime: Handle,
        images: impl Into<PathBuf>,
        clock: Clock,
    ) -> Result<Testing, FacadeError> {
        let fake = FakeInstapaper::new();
        let secrets = Arc::new(MemorySecretStore::default());
        let core = Core::<FakeConnector, MemorySecretStore>::from_library(
            library,
            Paths::in_memory(images),
            runtime,
            fake.connector(),
            Arc::clone(&secrets),
            clock,
            Network::Offline,
        )
        .await?;
        Ok(Testing {
            core: Self::from_door(Arc::new(core)),
            fake,
            secrets,
        })
    }
}

/// A core on an empty library in memory, born offline, for the tests of the
/// files of this folder; and the fake behind it. Offline, so that the engine,
/// which starts with the core, makes no cycle and no event of its own: the
/// tests of the engine say when the network is there.
#[cfg(test)]
pub(super) async fn test_core() -> (Core<FakeConnector, MemorySecretStore>, FakeInstapaper) {
    let fake = FakeInstapaper::new();
    let core = Core::from_library(
        Library::open_in_memory().await.expect("a library"),
        Paths::in_memory("/nonexistent/images"),
        Handle::current(),
        fake.connector(),
        Arc::new(MemorySecretStore::default()),
        Arc::new(Timestamp::now),
        Network::Offline,
    )
    .await
    .expect("a core");
    (core, fake)
}

/// What a screen's test needs and the core does not give: questions it asks
/// of the person, made by hand, and an answer that waits until the test says.
pub use aids::{other_account, unsynced, Release};

mod aids {
    use tokio::runtime::Handle;
    use tokio::sync::oneshot;

    use crate::facade::account::{Question, Unsynced};
    use crate::facade::task::{Attempt, Task};
    use crate::facade::FacadeError;
    use crate::library::types::ItemId;
    use crate::sync::account::OtherAccount;

    /// The question that `connect` and `set_sync` ask of the person about the
    /// articles that live only in Lectern: `None` for no article, as the core
    /// does. The core is the only one that makes it, and a test of a screen
    /// needs one to hand back.
    #[must_use]
    pub fn unsynced(items: Vec<ItemId>) -> Option<Unsynced> {
        Unsynced::of(items)
    }

    /// The question that `connect` asks when the token is of another account
    /// than the one whose articles are in the library, with what a screen
    /// words it with. The token is fake: a test never uses a real one.
    pub fn other_account(token: &str, username: &str, articles: u64, changes: u64) -> Question {
        Question::from(OtherAccount::made_for_a_test(
            token, username, articles, changes,
        ))
    }

    /// The end that answers a [`Task`] or an [`Attempt`] made by `held`, when
    /// the test decides. Dropping it unanswered is the end of the core: the
    /// asker gets `Closed`.
    #[derive(Debug)]
    pub struct Release<T>(oneshot::Sender<Result<T, FacadeError>>);

    impl<T> Release<T> {
        /// Gives the answer. It says whether the answer found somebody
        /// waiting for it: the receiving side of an [`Attempt`] that was
        /// dropped is stopped a moment after the drop, and until then this
        /// still says yes; `is_dropped` is the one that waits for it.
        pub fn answer(self, answer: Result<T, FacadeError>) -> bool {
            self.0.send(answer).is_ok()
        }

        /// Whether the asker is gone: the [`Attempt`] was dropped, and its
        /// work stopped, before it was answered. A [`Task`] is never dropped
        /// in this sense, since it runs on whatever happens to the handle.
        #[must_use]
        pub fn is_dropped(&self) -> bool {
            self.0.is_closed()
        }
    }

    impl<T: Send + 'static> Task<T> {
        /// A command that waits for `Release::answer`, on `runtime`: what a
        /// test uses to see the screen while "Saving..." is still on.
        pub fn held(runtime: &Handle) -> (Self, Release<T>) {
            let (sender, receiver) = oneshot::channel();
            let task = Self::spawn(runtime, async move {
                receiver.await.unwrap_or(Err(FacadeError::Closed))
            });
            (task, Release(sender))
        }
    }

    impl<T: Send + 'static> Attempt<T> {
        /// A query that waits for `Release::answer`, on `runtime`. Dropping it
        /// stops the wait, as it stops the real work: `Release::is_dropped`
        /// tells.
        pub fn held(runtime: &Handle) -> (Self, Release<T>) {
            let (sender, receiver) = oneshot::channel();
            let attempt = Self::spawn(runtime, async move {
                receiver.await.unwrap_or(Err(FacadeError::Closed))
            });
            (attempt, Release(sender))
        }
    }

    #[cfg(test)]
    mod tests {
        use std::time::Duration;

        use super::*;

        async fn dropped(release: &Release<u8>) -> bool {
            for _ in 0..200 {
                if release.is_dropped() {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            false
        }

        #[test]
        fn a_question_about_no_article_is_no_question() {
            assert_eq!(unsynced(Vec::new()), None);
            let question = unsynced(vec![ItemId(4), ItemId(2)]).expect("a question");
            assert_eq!(question.items(), [ItemId(4), ItemId(2)]);
        }

        #[test]
        fn a_question_about_another_account_says_what_it_was_made_with() {
            let question = other_account("a-fake-token", "ana.souza", 12, 3);
            assert_eq!(question.username(), Some("ana.souza"));
            assert_eq!((question.articles(), question.changes()), (12, 3));
        }

        #[tokio::test]
        async fn a_held_task_waits_for_its_answer_and_gets_it() {
            let (task, release) = Task::<u8>::held(&Handle::current());
            assert!(!release.is_dropped());
            assert!(release.answer(Ok(7)));
            assert_eq!(task.await, Ok(7));
        }

        #[tokio::test]
        async fn a_held_task_that_is_dropped_still_has_somebody_to_answer() {
            let (task, release) = Task::<u8>::held(&Handle::current());
            drop(task);
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(!release.is_dropped(), "a command runs on");
            assert!(release.answer(Ok(1)));
        }

        #[tokio::test]
        async fn a_held_attempt_that_is_dropped_before_its_answer_is_seen_dropped() {
            let (attempt, release) = Attempt::<u8>::held(&Handle::current());
            assert!(!release.is_dropped());
            drop(attempt);
            assert!(dropped(&release).await);
            assert!(!release.answer(Ok(1)), "nobody was waiting for it");
        }

        #[tokio::test]
        async fn an_answer_that_is_a_failure_is_a_failure() {
            let (attempt, release) = Attempt::<u8>::held(&Handle::current());
            assert!(release.answer(Err(FacadeError::Offline)));
            assert_eq!(attempt.await, Err(FacadeError::Offline));
        }

        #[tokio::test]
        async fn a_release_dropped_with_no_answer_is_the_end_of_the_core() {
            let (task, release) = Task::<u8>::held(&Handle::current());
            drop(release);
            assert_eq!(task.await, Err(FacadeError::Closed));
            let (attempt, release) = Attempt::<u8>::held(&Handle::current());
            drop(release);
            assert_eq!(attempt.await, Err(FacadeError::Closed));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::facade::events::Event;
    use crate::facade::row::Sidebar;
    use crate::facade::state::{Standing, Status};
    use crate::library::items::{self, NewItem};
    use crate::library::types::{Origin, Residence};

    fn is_send_sync_clone<T: Send + Sync + Clone + 'static>() {}

    /// What a screen's function is: it never imports the trait.
    mod screen {
        use super::*;

        pub fn standing(core: &AppCore) -> Standing {
            core.status().standing()
        }

        pub async fn inbox(core: &AppCore) -> u64 {
            core.sidebar(5, None)
                .await
                .map_or(0, |sidebar| sidebar.inbox)
        }
    }

    async fn filled() -> Library {
        let library = Library::open_in_memory().await.expect("a library");
        library
            .call(|connection| {
                let mut new = NewItem::new(
                    Origin::Url,
                    Residence::Local,
                    Timestamp::from_second(5).expect("a time"),
                );
                new.url = Some("https://example.org/a".to_owned());
                items::upsert(connection, &new)?;
                Ok(())
            })
            .await
            .expect("an article");
        library
    }

    #[tokio::test]
    async fn a_core_for_a_test_is_born_offline_on_the_library_it_was_given() {
        let folder = tempfile::tempdir().expect("a folder");
        let testing = AppCore::for_testing(filled().await, Handle::current(), folder.path())
            .await
            .expect("a core");
        let status = testing.core.status();
        assert_eq!(status.network, Network::Offline);
        assert_eq!(status.account, Status::nothing().account);
        assert_eq!(screen::inbox(&testing.core).await, 1);
        assert_eq!(testing.fake.calls().len(), 0);
        let mut events = testing.core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
    }

    #[tokio::test]
    async fn a_screen_calls_the_core_without_importing_the_door() {
        let folder = tempfile::tempdir().expect("a folder");
        let testing = AppCore::for_testing(filled().await, Handle::current(), folder.path())
            .await
            .expect("a core");
        assert_eq!(screen::standing(&testing.core), Standing::NoAccount);
        // A command, through the same deref: it answers, whatever it says.
        let answer = testing
            .core
            .set_liked(crate::library::types::ItemId(1), true)
            .await;
        assert!(answer.is_ok(), "{answer:?}");
    }

    #[tokio::test]
    async fn the_app_core_is_one_value_that_every_thread_holds() {
        is_send_sync_clone::<AppCore>();
        let folder = tempfile::tempdir().expect("a folder");
        let testing = AppCore::for_testing(filled().await, Handle::current(), folder.path())
            .await
            .expect("a core");
        let copy = testing.core.clone();
        let mut events = testing.core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        // Offline, a change to the network is a change of status for both.
        copy.set_network(Network::Online);
        assert_eq!(testing.core.status().network, Network::Online);
        assert!(matches!(events.next().await, Some(Event::Status(_))));
    }

    #[tokio::test]
    async fn a_door_of_the_tests_own_can_stand_for_the_core() {
        // The same door, wrapped by hand: what a screen's test does with its own.
        let core = Core::<FakeConnector, MemorySecretStore>::from_library(
            filled().await,
            Paths::in_memory("/nonexistent/images"),
            Handle::current(),
            FakeInstapaper::new().connector(),
            Arc::new(MemorySecretStore::default()),
            Arc::new(Timestamp::now),
            Network::Offline,
        )
        .await
        .expect("a core");
        let other = AppCore::from_door(Arc::new(core));
        assert_eq!(screen::inbox(&other).await, 1);
    }

    #[test]
    fn a_core_that_outlives_its_runtime_answers_closed_and_drops_in_peace() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime");
        let folder = tempfile::tempdir().expect("a folder");
        let testing = runtime
            .block_on(async {
                let library = Library::open_in_memory().await.expect("a library");
                AppCore::for_testing(library, Handle::current(), folder.path()).await
            })
            .expect("a core");
        runtime.shutdown_timeout(Duration::from_secs(5));
        // The runtime is gone: a query is Closed, not a panic, and so is the drop.
        let waiting = std::thread::spawn(move || {
            let answer = futures_lite_block(testing.core.sidebar(1, None));
            assert_eq!(
                answer.map(|sidebar: Sidebar| sidebar.inbox),
                Err(FacadeError::Closed)
            );
            drop(testing);
        });
        waiting.join().expect("no panic");
    }

    /// Polls a future to its end on this thread, with no runtime.
    fn futures_lite_block<T>(future: impl std::future::Future<Output = T>) -> T {
        use std::task::{Context, Poll, Waker};
        let mut future = Box::pin(future);
        let mut context = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
                return value;
            }
            std::thread::yield_now();
        }
    }
}
