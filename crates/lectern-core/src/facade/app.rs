// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! [`AppCore`], the one value an interface holds, and [`Core`], what is
//! behind it.
//!
//! # `AppCore` has no generic type
//!
//! [`Core`] is generic over the connector to Instapaper and the store of
//! secrets, so that its tests run with a fake server and a store in memory.
//! The interface never writes those parameters: [`AppCore`] is a concrete
//! struct that holds an `Arc<dyn Door>` and derefs to it, so
//! `core.move_to(...)` is a call on a trait object, with no import of the
//! trait and no generic anywhere. A test of a screen builds one with
//! [`AppCore::for_testing`] (the `testing` feature of the crate), or gives it a
//! [`Door`] of its own with [`AppCore::from_door`].
//!
//! # What this file holds
//!
//! [`Core`] and [`Inner`], with **every field** that part B needs, so that two
//! executors write the two halves of part B and neither edits this file; the
//! plumbing they share (the events, the status, the list of Undo, the
//! library); `open_with`; and the safe drop. The commands are in the other
//! files (see the [module](super)), the queries that only read the library in
//! `queries.rs`.
//!
//! # The runtime
//!
//! The core holds the [`Handle`] of the runtime it was given, and every
//! method that waits for something starts its work there before it returns.
//! A method never blocks the thread that calls it and never needs a runtime
//! on it, so the thread of GTK calls them all. [`AppCore`] and [`Core`] are
//! `Clone`, `Send` and `Sync`: every clone is the same core.
//!
//! # Closing
//!
//! The last copy of the [`Library`] waits for its thread to end, which waits
//! for the calls that were queued. The core therefore never drops it on the
//! thread that drops the core: [`Drop`] hands it to the blocking threads of
//! the runtime. The interface closes the core (`Door::close`) before it
//! stops the runtime, so that the library is closed when the app returns.

use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::Timestamp;
use rusqlite::Connection;
use tokio::runtime::Handle;
use tokio::sync::Notify;

use super::door::Door;
use super::events::{Event, Hub};
use super::lifecycle;
use super::locks::{Alive, Gates, Life, SearchGate};
use super::order::Order;
use super::paths::{LibraryPlace, Paths};
use super::reader::{Pages, ReaderDoor};
use super::scheduler::Engine;
use super::session::Session;
use super::state::{Account, Network, Status};
use super::task::Attempt;
use super::undo::{Step, Taken, UndoId, UndoKind, UndoList};
use super::FacadeError;
use crate::content::images::ImageCache;
use crate::instapaper::{client, ApiConnector, InstapaperApi};
use crate::library::connection::Library;
use crate::library::LibraryError;
use crate::reader::lookup;
use crate::secrets::keyring::KeyringStore;
use crate::secrets::SecretStore;
use crate::sync::account;
use crate::sync::prefetch::Prefetcher;

/// The clock of the core: the time of a reading position, of a hold-back, of a
/// cycle. A test gives one that it moves.
pub type Clock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

// --- What an interface holds -------------------------------------------------

/// The core of Lectern, as an interface holds it: a clone is a pointer, and
/// every clone is the same core. It has no generic type; see the
/// [module](self).
///
/// It holds two doors: [`Door`], which it derefs to, and [`ReaderDoor`], which
/// it implements (a screen of the reader imports the trait). Opened, both are
/// the same [`Core`].
#[derive(Clone)]
pub struct AppCore {
    door: Arc<dyn Door>,
    reader: Arc<dyn ReaderDoor>,
}

impl AppCore {
    /// Opens the core of the app: the real API, the keyring of the desktop and
    /// the folders of the user. The articles are readable when the answer
    /// comes; the keyring, the clean-up of the cache and the first cycle go on
    /// in the background and are announced by events. `runtime` runs all the
    /// work of the core. `network` is what the interface knows of the network
    /// when it opens the core: a start with no network begins no cycle, which
    /// a later `set_network(Offline)` would be too late to stop.
    ///
    /// May answer [`FacadeError::Paths`], [`FacadeError::Io`] or the library's
    /// errors.
    pub fn open(paths: Paths, runtime: Handle, network: Network) -> Attempt<Self> {
        let handle = runtime.clone();
        Attempt::spawn(&handle, async move {
            let core = Core::open_with(
                paths,
                runtime,
                client::Connector::new()?,
                KeyringStore::new(),
                Arc::new(Timestamp::now),
                network,
            )
            .await?;
            Ok(Self::from_core(core))
        })
    }

    /// A core that is a door of the caller's own: a screen's test gives it
    /// the answers it needs, with none of the machinery. Its reader answers
    /// [`ReaderError::NotBuilt`](crate::reader::ReaderError::NotBuilt) to
    /// everything; [`from_doors`](Self::from_doors) gives one of its own.
    pub fn from_door(door: Arc<dyn Door>) -> Self {
        Self::from_doors(door, Self::no_reader())
    }

    /// A core made of two doors of the caller's own: the one of the
    /// library and the one of the reader.
    pub fn from_doors(door: Arc<dyn Door>, reader: Arc<dyn ReaderDoor>) -> Self {
        Self { door, reader }
    }

    /// The core that is both doors.
    pub(super) fn from_core<C, S>(core: Core<C, S>) -> Self
    where
        C: ApiConnector + 'static,
        C::Api: InstapaperApi,
        S: SecretStore + 'static,
    {
        Self::from_doors(Arc::new(core.clone()), Arc::new(core))
    }

    /// The door of the reader, for the implementation of [`ReaderDoor`].
    pub(super) fn reader_door(&self) -> &dyn ReaderDoor {
        &*self.reader
    }
}

impl Deref for AppCore {
    type Target = dyn Door;

    fn deref(&self) -> &Self::Target {
        &*self.door
    }
}

impl std::fmt::Debug for AppCore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppCore").finish_non_exhaustive()
    }
}

// --- What is behind it -------------------------------------------------------

/// The core, with its connector to Instapaper and its store of secrets.
///
/// `C` builds the client of Instapaper from a token, and `S` keeps the token.
pub struct Core<C: ApiConnector, S> {
    pub(super) inner: Arc<Inner<C, S>>,
}

impl<C: ApiConnector, S> Clone for Core<C, S> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

/// The text and the images: built off the thread of GTK, since they block,
/// and taken out at `close`.
pub struct Heavy {
    pub prefetcher: Prefetcher,
    pub images: ImageCache,
}

/// What every copy of the core shares. Every field is here at once, with the
/// locks in the order of [`locks`](super::locks), so that the two halves of
/// part B do not edit this file.
///
/// A `Mutex` that is a plain `std` one is a leaf: held for a few instructions,
/// never across an `await`, and never while taking a lock that is not a leaf.
/// The one leaf taken under another is the hub's, by `publish`.
#[doc(hidden)]
pub struct Inner<C: ApiConnector, S> {
    /// The runtime of the app. Every method that waits starts its work with
    /// `runtime.spawn` before it returns.
    pub runtime: Handle,
    /// Where the library and the cache of images are.
    pub paths: Paths,
    /// `None` once the core is closed. Never held across a wait: it is taken
    /// to be cloned.
    pub library: Mutex<Option<Library>>,
    pub events: Hub,
    /// What can be undone; published under its lock, so that the events are
    /// in the order of the list.
    pub undo: Mutex<UndoList>,
    /// The last [`Status`]; published under its lock.
    pub status: Mutex<Status>,
    pub clock: Clock,
    /// Builds the client from a token.
    pub connector: C,
    /// The keyring: only the account's functions and `close` call it, holding
    /// the account's place in the queue, with no timeout.
    pub secrets: Arc<S>,
    /// The two queues that keep the commands in the order they were called
    /// in: the articles' and the account's.
    pub order: Order,
    /// Commands in flight, and `close`.
    pub life: Life,
    /// The cycle gate and the images gate.
    pub gates: Gates,
    /// One search at a time, the last one wins.
    pub search: SearchGate,
    /// The client, the token, the network.
    pub session: Mutex<Session<C::Api>>,
    /// The scheduler, the cycle and what stops them. Shared with the guards
    /// that pause it.
    pub engine: Arc<Mutex<Engine>>,
    /// Wakes the scheduler: a command queued something, the network came back,
    /// the interval changed, a sync was asked for.
    pub wake: Arc<Notify>,
    /// `None` until the startup task has built them, and after `close`.
    pub heavy: Mutex<Option<Heavy>>,
    /// The client of the lookups (TAR-095): one request at a time, and what
    /// `Retry-After` said. It builds nothing until the first request.
    pub lookups: lookup::Client,
    /// The page of the article that `open_article` was **asked for** last (not
    /// the one that ended last), which `resolve` serves at
    /// `lectern://reader/article/<id>`. Any other article is a 404, so a page
    /// that was not opened cannot be read (TAR-088). A leaf: held to number a
    /// call, to swap or to clone an `Arc`.
    pub last_page: Mutex<Pages>,
}

impl<C: ApiConnector, S> Drop for Inner<C, S> {
    fn drop(&mut self) {
        self.events.close();
        let engine = self
            .engine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stop_all();
        drop(engine);
        let library = self
            .library
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let heavy = self
            .heavy
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if library.is_some() || heavy.is_some() {
            // The last copy joins the thread of the database as it drops, and
            // the thread that drops the core may be the one of GTK. The
            // prefetcher holds a copy of the library too.
            drop(self.runtime.spawn_blocking(move || {
                drop(heavy);
                drop(library);
            }));
        }
    }
}

/// A lock that a panic elsewhere did not make unusable: what these locks
/// guard is whole at every step.
pub(super) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    /// Opens the core: creates the folders, opens the library (with no
    /// deadline: the first opening of a large file may take a while, and a
    /// short one would give up on it), reads the account and starts the
    /// startup task ([`lifecycle::start`]). `runtime` is the one that runs all
    /// its work. `network` is the first value of the network, which the
    /// interface says again when it changes.
    ///
    /// Fails with [`FacadeError::Io`] when a folder cannot be created, and
    /// with the library's own errors.
    pub fn open_with(
        paths: Paths,
        runtime: Handle,
        connector: C,
        secrets: S,
        clock: Clock,
        network: Network,
    ) -> Attempt<Self> {
        let handle = runtime.clone();
        Attempt::spawn(&handle, async move {
            let library = open_library(&paths, &runtime).await?;
            Self::from_library(
                library,
                paths,
                runtime,
                connector,
                Arc::new(secrets),
                clock,
                network,
            )
            .await
        })
    }

    /// The core of a library that is open: reads the account and starts the
    /// startup task. What `open_with` does after it opens the file, and what a
    /// test does with a library it filled.
    pub async fn from_library(
        library: Library,
        paths: Paths,
        runtime: Handle,
        connector: C,
        secrets: Arc<S>,
        clock: Clock,
        network: Network,
    ) -> Result<Self, FacadeError> {
        let account = library
            .call(|connection| account::status(connection))
            .await?;
        let status = Status {
            account: Account::from_library(account),
            network,
            ..Status::nothing()
        };
        let mut session = Session::new();
        session.set_network(network);
        let core = Self {
            inner: Arc::new(Inner {
                runtime,
                paths,
                library: Mutex::new(Some(library)),
                events: Hub::new(),
                undo: Mutex::new(UndoList::new()),
                status: Mutex::new(status),
                clock,
                connector,
                secrets,
                order: Order::new(),
                life: Life::new(),
                gates: Gates::new(),
                search: SearchGate::new(),
                session: Mutex::new(session),
                engine: Arc::new(Mutex::new(Engine::new())),
                wake: Arc::new(Notify::new()),
                heavy: Mutex::new(None),
                lookups: lookup::Client::new(),
                last_page: Mutex::new(Pages::default()),
            }),
        };
        lifecycle::start(&core).await;
        Ok(core)
    }
}

/// Creates the folder of the library and opens it.
async fn open_library(paths: &Paths, runtime: &Handle) -> Result<Library, FacadeError> {
    match &paths.library {
        LibraryPlace::Memory => Ok(Library::open_in_memory().await?),
        LibraryPlace::File(file) => {
            if let Some(folder) = file.parent().map(std::path::Path::to_owned) {
                runtime
                    .spawn_blocking(move || std::fs::create_dir_all(folder))
                    .await
                    .map_err(|_| FacadeError::Closed)?
                    .map_err(|error| FacadeError::Io(error.kind()))?;
            }
            Ok(Library::open(file).await?)
        }
    }
}

// --- The plumbing that both halves of part B share ---------------------------

/// Hidden from the documentation: the commands and queries of the other files
/// use these, and no interface does. They are `pub` only so that the compiler
/// does not call them dead before part B uses them.
#[doc(hidden)]
impl<C: ApiConnector, S> Core<C, S> {
    /// Counts a command in flight, or says the core is closed. A command calls
    /// it **in the method**, before it spawns, and moves the answer into the
    /// task: `close` waits for it, and a command called after `close` began
    /// is refused, never lost in between.
    pub fn alive(&self) -> Result<Alive, FacadeError> {
        self.inner.life.enter()
    }

    /// A copy of the library, or [`FacadeError::Closed`] once `close` took it.
    ///
    /// It does **not** refuse when `close` has only begun: a command that
    /// [`alive`](Self::alive) already counted runs to its end, and `close`
    /// waits for it, so the last reading position is written when the window
    /// closes. A query that begins after `close` did ([`read`](Self::read))
    /// is refused there.
    pub fn library(&self) -> Result<Library, FacadeError> {
        locked(&self.inner.library)
            .clone()
            .ok_or(FacadeError::Closed)
    }

    /// Runs `read` on the library's thread, on the runtime. Dropping the
    /// answer gives up waiting; what the library has begun still ends.
    pub fn read<T, F>(&self, read: F) -> Attempt<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, LibraryError> + Send + 'static,
    {
        if self.inner.life.is_closing() {
            return Attempt::ready(Err(FacadeError::Closed));
        }
        match self.library() {
            Ok(library) => Attempt::spawn(&self.inner.runtime, async move {
                Ok(library.call(move |connection| read(connection)).await?)
            }),
            Err(error) => Attempt::ready(Err(error)),
        }
    }

    /// Tells the subscribers.
    pub fn publish(&self, event: Event) {
        self.inner.events.publish(event);
    }

    /// Changes the status and, if it changed, publishes it **with the lock
    /// held**: two changes from two threads reach the subscribers in the order
    /// they reached the state, so the last event is the last state (the
    /// reviewer saw 7 of 3,000 end different when the two were apart).
    /// Returns whether it changed.
    pub fn update_status(&self, change: impl FnOnce(&mut Status)) -> bool {
        let mut status = locked(&self.inner.status);
        let before = status.clone();
        change(&mut status);
        if *status == before {
            return false;
        }
        self.inner.events.publish(Event::Status(status.clone()));
        true
    }

    // --- The list of Undo, with its events in the order of the list ---------

    /// Adds an entry, the newest, and tells: `UndoGone` for the oldest if it
    /// left because the list was full, and `Undo` with what Ctrl+Z does now.
    pub fn push_undo(&self, kind: UndoKind, step: Step) -> UndoId {
        let mut list = locked(&self.inner.undo);
        let pushed = list.push(kind, step);
        if let Some(evicted) = pushed.evicted {
            self.inner.events.publish(Event::UndoGone(evicted));
        }
        self.inner
            .events
            .publish(Event::Undo(list.last().map(|(_, kind)| kind)));
        pushed.id
    }

    /// Takes the entry `id`, or the last one for `None`, out of the list to
    /// undo it. The toast that offered it goes (`UndoGone`), and `Undo` says
    /// what Ctrl+Z does now. `None` when there is no such entry.
    pub fn take_undo(&self, id: Option<UndoId>) -> Option<Taken> {
        let mut list = locked(&self.inner.undo);
        let taken = match id {
            Some(id) => list.take(id),
            None => list.take_last(),
        }?;
        self.inner.events.publish(Event::UndoGone(taken.entry.id));
        self.inner
            .events
            .publish(Event::Undo(list.last().map(|(_, kind)| kind)));
        Some(taken)
    }

    /// Puts back an entry whose undo failed, where it was.
    pub fn put_back_undo(&self, taken: Taken) {
        let mut list = locked(&self.inner.undo);
        list.put_back(taken);
        self.inner
            .events
            .publish(Event::Undo(list.last().map(|(_, kind)| kind)));
    }

    /// Drops the entry `id` (the disconnect that cannot be undone any more),
    /// and tells. Whether it was there.
    pub fn forget_undo(&self, id: UndoId) -> bool {
        let mut list = locked(&self.inner.undo);
        let forgot = list.forget(id);
        if forgot {
            self.inner.events.publish(Event::UndoGone(id));
            self.inner
                .events
                .publish(Event::Undo(list.last().map(|(_, kind)| kind)));
        }
        forgot
    }

    /// Drops every entry (another account took the place of the first), and
    /// tells: `UndoGone` for each, and `Undo(None)`.
    pub fn clear_undo(&self) {
        let mut list = locked(&self.inner.undo);
        let gone = list.clear();
        for id in &gone {
            self.inner.events.publish(Event::UndoGone(*id));
        }
        if !gone.is_empty() {
            self.inner.events.publish(Event::Undo(None));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::*;
    use crate::facade::events::{Event, Events, SyncEvent};
    use crate::facade::input::Address;
    use crate::facade::state::{Problem, Standing, Token};
    use crate::instapaper::fake::{FakeConnector, FakeInstapaper};
    use crate::library::items;
    use crate::library::settings::{SyncInterval, SYNC_INTERVAL};
    use crate::library::types::ItemId;
    use crate::library::types::{Origin, Residence};
    use crate::library::{folders, tags};
    use crate::secrets::MemorySecretStore;

    type TestCore = Core<FakeConnector, MemorySecretStore>;

    fn is_send_and_sync<T: Send + Sync + 'static>() {}

    fn clock() -> Clock {
        Arc::new(|| Timestamp::from_second(1_000_000).expect("a time"))
    }

    /// A core with a library in memory and a fake Instapaper nobody calls. It
    /// is offline, so that the engine, which starts with it, makes no cycle
    /// and no event of its own: the tests of the engine say when the network
    /// is there.
    async fn core() -> (TestCore, FakeInstapaper) {
        let fake = FakeInstapaper::new();
        let core = TestCore::open_with(
            Paths::in_memory("/nonexistent/images"),
            Handle::current(),
            fake.connector(),
            MemorySecretStore::default(),
            clock(),
            Network::Offline,
        )
        .await
        .expect("a core");
        (core, fake)
    }

    #[tokio::test]
    async fn a_new_core_has_no_account_and_nothing_running() {
        let (core, fake) = core().await;
        let status = core.status();
        assert_eq!(
            status,
            Status {
                network: Network::Offline,
                ..Status::nothing()
            }
        );
        assert_eq!(status.standing(), Standing::NoAccount);
        assert_eq!(core.last_undo(), None);
        assert_eq!(fake.calls().len(), 0, "opening never calls Instapaper");
    }

    #[tokio::test]
    async fn a_core_opened_on_a_connected_library_has_a_token_nobody_has_checked() {
        use crate::library::settings::{InstapaperLink, INSTAPAPER_LINK, INSTAPAPER_SYNC};
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("data").join("library.sqlite");
        let paths = Paths::at(&file, folder.path().join("images"));
        // The folder of the library is not there: the core creates it.
        assert!(!file.exists());
        let first = TestCore::open_with(
            paths.clone(),
            Handle::current(),
            FakeInstapaper::new().connector(),
            MemorySecretStore::default(),
            clock(),
            Network::Online,
        )
        .await
        .expect("a core");
        assert_eq!(first.status().account, Account::None);
        first
            .library()
            .expect("a library")
            .call(|connection| {
                connection.execute(
                    "INSERT INTO sync_state (service, account_id) VALUES ('instapaper', 7)
                     ON CONFLICT (service) DO UPDATE SET account_id = 7",
                    [],
                )?;
                INSTAPAPER_LINK.write(connection, &InstapaperLink::Connected)?;
                INSTAPAPER_SYNC.write(connection, &true)
            })
            .await
            .expect("a connected account");
        drop(first);
        // The next opening finds the file, perhaps still closing.
        let mut second = None;
        for _ in 0..100 {
            let opening = TestCore::open_with(
                paths.clone(),
                Handle::current(),
                FakeInstapaper::new().connector(),
                MemorySecretStore::default(),
                clock(),
                Network::Online,
            );
            if let Ok(core) = opening.await {
                second = Some(core);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let second = second.expect("a core on the same library");
        let account = second.status().account;
        let Account::Connected { sync, token, .. } = account else {
            panic!("the account is connected, not {account:?}");
        };
        assert!(sync);
        assert_eq!(token, Token::Checking);
    }

    #[tokio::test]
    async fn the_first_event_is_a_reload_and_a_dropped_core_ends_the_stream() {
        let (core, _fake) = core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        core.publish(Event::Folders);
        assert_eq!(events.next().await, Some(Event::Folders));
        drop(core);
        let ended = timeout(Duration::from_secs(5), events.next())
            .await
            .expect("the stream ended");
        assert_eq!(ended, None);
    }

    #[tokio::test]
    async fn every_copy_is_the_same_core() {
        let (core, _fake) = core().await;
        let copy = core.clone();
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        copy.publish(Event::Tags);
        assert_eq!(events.next().await, Some(Event::Tags));
        is_send_and_sync::<TestCore>();
        is_send_and_sync::<AppCore>();
    }

    #[tokio::test]
    async fn the_sidebar_and_the_folders_come_from_the_library() {
        let (core, _fake) = core().await;
        let library = core.library().expect("a library");
        library
            .call(|connection| {
                folders::create(connection, "Reads", Residence::Local)?;
                tags::create(connection, "rust")?;
                let mut new = items::NewItem::new(
                    Origin::Url,
                    Residence::Local,
                    Timestamp::from_second(5).expect("a time"),
                );
                new.url = Some("https://example.org/a".to_owned());
                items::upsert(connection, &new)?;
                Ok(())
            })
            .await
            .expect("a library with something in it");
        let sidebar = core.sidebar(10, None).await.expect("the sidebar");
        assert_eq!(sidebar.inbox, 1);
        assert_eq!(sidebar.folders.len(), 1);
        // The tag has no article: the sidebar does not count it, and the field
        // that adds a tag still finds it.
        assert_eq!(sidebar.tags_total, 0);
        let entries = core.folder_entries().await.expect("the folders");
        assert_eq!(entries, sidebar.folders);
        let plain = core.folders().await.expect("the folders");
        assert_eq!(plain[0].title, "Reads");
        let tags = core.tags("RU".to_owned(), 5).await.expect("the tags");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].tag.name, "rust");
        let none = core.tags("go".to_owned(), 5).await.expect("the tags");
        assert!(none.is_empty());
    }

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).expect("a time")
    }

    /// A bookmark of Instapaper with its place at `percentage`, as of `second`.
    fn saved(percentage: f64, second: i64) -> items::NewItem {
        let mut new = items::NewItem::new(Origin::Instapaper, Residence::Instapaper, at(5));
        new.remote_id = Some(crate::instapaper::types::BookmarkId(41));
        new.url = Some("https://example.org/a".to_owned());
        new.progress = Some(crate::library::types::Progress {
            percentage,
            timestamp: at(second),
        });
        new
    }

    #[tokio::test]
    async fn an_article_finished_here_and_begun_again_elsewhere_is_no_longer_finished_in_the_list()
    {
        use crate::facade::row::Reading;
        let (core, _fake) = core().await;
        let library = core.library().expect("a library");
        let id = library
            .call(|connection| Ok(items::upsert(connection, &saved(1.0, 100))?.0))
            .await
            .expect("an article");
        // The phone begins it again, later: the pull brings the newer place.
        library
            .call(|connection| items::upsert(connection, &saved(0.05, 200)).map(|_| ()))
            .await
            .expect("the pull");
        // What the row of the list shows is read from the item as it is now
        // (the list itself is the library side's).
        let item = library
            .call(move |connection| items::get(connection, id))
            .await
            .expect("the article");
        let row = crate::facade::row::Row {
            item,
            tags: vec![],
            text: crate::facade::row::TextState::Ready { words: None },
            folder: None,
        };
        assert!(
            matches!(row.reading(), Reading::Started { progress, .. } if progress < 0.1),
            "{:?}",
            row.reading()
        );
    }

    #[tokio::test]
    async fn an_article_is_found_by_the_address_a_save_writes() {
        let (core, _fake) = core().await;
        let address = Address::parse("Example.org/a#top").expect("an address");
        assert_eq!(core.item_for_address(&address).await, Ok(None));
        let library = core.library().expect("a library");
        let url = address.as_str().to_owned();
        let id = library
            .call(move |connection| {
                let mut new = items::NewItem::new(
                    Origin::Url,
                    Residence::Local,
                    Timestamp::from_second(5).expect("a time"),
                );
                new.url = Some(url);
                Ok(items::upsert(connection, &new)?.0)
            })
            .await
            .expect("an article");
        let found = core.item_for_address(&address).await.expect("a lookup");
        assert_eq!(found.map(|item| item.id), Some(id));
        let again = Address::parse("https://example.org/a").expect("an address");
        assert_eq!(
            core.item_for_address(&again)
                .await
                .map(|item| item.is_some()),
            Ok(true),
            "two spellings of one page are one address"
        );
    }

    #[tokio::test]
    async fn the_settings_start_at_their_defaults_and_follow_the_library() {
        let (core, _fake) = core().await;
        let before = core.settings().await.expect("the settings");
        let library = core.library().expect("a library");
        library
            .call(|connection| SYNC_INTERVAL.write(connection, &SyncInterval::Manual))
            .await
            .expect("a setting");
        let after = core.settings().await.expect("the settings");
        assert_eq!(after.sync_interval, SyncInterval::Manual);
        assert_ne!(before.sync_interval, after.sync_interval);
    }

    #[tokio::test]
    async fn a_move_for_an_article_that_is_not_there_is_not_found() {
        let (core, _fake) = core().await;
        assert_eq!(
            core.move_choices(ItemId(404)).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
    }

    #[tokio::test]
    async fn a_closed_core_answers_closed_to_a_query() {
        let (core, _fake) = core().await;
        // What part B's `close` does to the library.
        let library = locked(&core.inner.library).take().expect("a library");
        assert_eq!(core.sidebar(3, None).await, Err(FacadeError::Closed));
        drop(library);
    }

    #[tokio::test]
    async fn dropping_the_core_closes_the_file_of_the_library() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("library.sqlite");
        let paths = Paths::at(&file, folder.path().join("images"));
        let fake = FakeInstapaper::new();
        let core = TestCore::open_with(
            paths,
            Handle::current(),
            fake.connector(),
            MemorySecretStore::default(),
            clock(),
            Network::Online,
        )
        .await
        .expect("a core");
        core.sidebar(1, None).await.expect("a query");
        drop(core);
        // The library is closed by a blocking thread, so a new opening may
        // find the old one still there for a moment.
        let mut reopened = None;
        for _ in 0..100 {
            match Library::open(&file).await {
                Ok(library) => {
                    reopened = Some(library);
                    break;
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
        assert!(reopened.is_some(), "the library did not close");
    }

    #[test]
    fn a_core_can_be_opened_from_a_thread_that_has_no_runtime() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime");
        let fake = FakeInstapaper::new();
        // As the thread of GTK does: the call returns at once, and the
        // answer is awaited elsewhere.
        let opening = TestCore::open_with(
            Paths::in_memory("/nonexistent/images"),
            runtime.handle().clone(),
            fake.connector(),
            MemorySecretStore::default(),
            clock(),
            Network::Online,
        );
        let core = runtime.block_on(opening).expect("a core");
        let query = core.sidebar(1, None);
        let sidebar = runtime.block_on(query).expect("the sidebar");
        assert_eq!(sidebar.inbox, 0);
        drop(core);
        runtime.shutdown_timeout(Duration::from_secs(5));
    }

    // --- The plumbing that part B's two halves share -------------------------

    fn like(item: i64) -> (UndoKind, Step) {
        (
            UndoKind::Like(true),
            Step::Like {
                item: ItemId(item),
                before: false,
                trace: None,
            },
        )
    }

    /// Every event that is waiting in `events`, in order.
    async fn drained(events: &mut Events) -> Vec<Event> {
        let mut seen = Vec::new();
        while let Ok(Some(event)) = timeout(Duration::from_millis(30), events.next()).await {
            seen.push(event);
        }
        seen
    }

    #[tokio::test]
    async fn the_list_of_undo_tells_what_ctrl_z_does_after_every_change() {
        let (core, _fake) = core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let (kind, step) = like(1);
        let first = core.push_undo(kind, step);
        let (kind, step) = like(2);
        let second = core.push_undo(kind, step);
        assert!(core.can_undo(first) && core.can_undo(second));
        assert_eq!(core.last_undo(), Some(UndoKind::Like(true)));
        let taken = core.take_undo(None).expect("the last entry");
        assert_eq!(taken.entry.id, second);
        assert!(
            !core.can_undo(second),
            "an entry that is being undone is out"
        );
        core.put_back_undo(taken);
        assert!(core.can_undo(second));
        assert!(core.forget_undo(first));
        assert!(!core.forget_undo(first));
        core.clear_undo();
        assert_eq!(core.last_undo(), None);
        assert_eq!(
            drained(&mut events).await,
            [
                Event::Undo(Some(UndoKind::Like(true))),
                Event::Undo(Some(UndoKind::Like(true))),
                // Taken: the toast goes, and what is left is the first.
                Event::UndoGone(second),
                Event::Undo(Some(UndoKind::Like(true))),
                // Put back.
                Event::Undo(Some(UndoKind::Like(true))),
                // Forgotten.
                Event::UndoGone(first),
                Event::Undo(Some(UndoKind::Like(true))),
                // Cleared: the one that is left goes, and nothing is left.
                Event::UndoGone(second),
                Event::Undo(None),
            ]
        );
        // Nothing to clear says nothing.
        core.clear_undo();
        assert_eq!(drained(&mut events).await, []);
        assert!(core.take_undo(Some(first)).is_none());
    }

    #[tokio::test]
    async fn the_entry_that_leaves_a_full_list_is_announced() {
        let (core, _fake) = core().await;
        let oldest = {
            let (kind, step) = like(0);
            core.push_undo(kind, step)
        };
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        for n in 1..=i64::try_from(crate::facade::undo::CAPACITY).expect("a small number") {
            let (kind, step) = like(n);
            core.push_undo(kind, step);
        }
        let seen = drained(&mut events).await;
        assert!(seen.contains(&Event::UndoGone(oldest)));
        assert!(!core.can_undo(oldest));
    }

    /// The next event that is already there, without waiting.
    fn ready(events: &mut Events) -> Option<Event> {
        use std::future::Future;
        use std::task::{Context, Poll, Waker};
        // Out of the budget of the task: a test that never awaits would
        // otherwise find the stream empty after a hundred events.
        let mut next = std::pin::pin!(tokio::task::unconstrained(events.next()));
        match next.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(event) => event,
            Poll::Pending => None,
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_last_status_event_and_the_last_undo_event_are_the_last_state() {
        // Three threads change the status and the list of Undo at the same
        // moment, again and again; after each round the last event of each
        // kind is the state the round ended in. Publishing outside the lock
        // would let one that changed first tell it last, in some of the
        // rounds (the reviewer's trial saw it in 7 of 3,000 commands).
        let (core, _fake) = core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let barrier = std::sync::Barrier::new(3);
        for round in 0..4_000_u64 {
            std::thread::scope(|scope| {
                for thread in 0..3_u64 {
                    let (core, barrier) = (&core, &barrier);
                    scope.spawn(move || {
                        barrier.wait();
                        core.update_status(|status| status.waiting = round * 10 + thread + 1);
                        core.push_undo(
                            UndoKind::Like(thread % 2 == 0),
                            Step::Like {
                                item: ItemId(1),
                                before: false,
                                trace: None,
                            },
                        );
                    });
                }
            });
            let (mut status, mut undo) = (None, None);
            while let Some(event) = ready(&mut events) {
                match event {
                    Event::Status(seen) => status = Some(seen),
                    Event::Undo(kind) => undo = Some(kind),
                    Event::Reload => panic!("the reader lagged in round {round}"),
                    _ => {}
                }
            }
            assert_eq!(
                status,
                Some(core.status()),
                "the last Status, round {round}"
            );
            assert_eq!(undo, Some(core.last_undo()), "the last Undo, round {round}");
        }
    }

    #[tokio::test]
    async fn a_status_that_did_not_change_is_not_published() {
        let (core, _fake) = core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        // Not `waiting`: the startup task reads that from the library.
        assert!(core.update_status(|status| status.problem = Some(Problem::Offline)));
        assert!(!core.update_status(|status| status.problem = Some(Problem::Offline)));
        assert_eq!(drained(&mut events).await.len(), 1);
        assert_eq!(core.status().problem, Some(Problem::Offline));
    }

    #[tokio::test]
    async fn the_network_is_told_to_the_status_and_to_the_stream() {
        let (core, _fake) = core().await;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        // Coming back starts a cycle, which says how it went; wait for its end.
        core.set_network(Network::Online);
        loop {
            let event = timeout(Duration::from_secs(10), events.next())
                .await
                .expect("an event");
            if matches!(event, Some(Event::Sync(SyncEvent::Ended(_)))) {
                break;
            }
        }
        drained(&mut events).await;
        core.set_network(Network::Offline);
        core.set_network(Network::Offline);
        assert_eq!(core.status().network, Network::Offline);
        let seen = drained(&mut events).await;
        assert_eq!(seen.len(), 1, "only a change is told");
        assert!(matches!(&seen[0], Event::Status(status) if status.network == Network::Offline));
    }

    #[tokio::test]
    async fn a_closing_core_answers_closed_to_what_is_not_there_and_to_the_library() {
        let (core, _fake) = core().await;
        assert_eq!(
            core.set_liked(ItemId(1), true).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        core.inner.life.begin_closing();
        assert_eq!(
            core.set_liked(ItemId(1), true).await,
            Err(FacadeError::Closed)
        );
        assert_eq!(core.folders().await, Err(FacadeError::Closed));
        assert_eq!(core.alive().unwrap_err(), FacadeError::Closed);
    }

    #[tokio::test]
    async fn a_core_opened_with_no_network_is_offline_from_the_first_status() {
        let core = TestCore::open_with(
            Paths::in_memory("/nonexistent/images"),
            Handle::current(),
            FakeInstapaper::new().connector(),
            MemorySecretStore::default(),
            clock(),
            Network::Offline,
        )
        .await
        .expect("a core");
        assert_eq!(core.status().network, Network::Offline);
        assert_eq!(locked(&core.inner.session).network(), Network::Offline);
    }

    #[tokio::test]
    async fn a_command_counted_in_before_close_began_still_has_the_library() {
        // The last reading position, when the window closes: the command was
        // counted in, `close` waits for it, and its task asks for the library
        // after `close` began.
        let (core, _fake) = core().await;
        let alive = core.alive().expect("counted in");
        core.inner.life.begin_closing();
        assert!(core.library().is_ok());
        drop(alive);
        // A query that begins after `close` did is refused.
        assert_eq!(core.folders().await, Err(FacadeError::Closed));
    }

    #[test]
    fn dropping_the_core_does_not_wait_for_the_library_that_is_busy() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        let fake = FakeInstapaper::new();
        let core = runtime
            .block_on(TestCore::open_with(
                Paths::in_memory("/nonexistent/images"),
                runtime.handle().clone(),
                fake.connector(),
                MemorySecretStore::default(),
                clock(),
                Network::Online,
            ))
            .expect("a core");
        // A slow call that nobody waits for: submitted, and its answer dropped.
        // The library cannot stop it, so the thread of the database is busy
        // for a while, and whoever drops the last copy waits for it.
        let library = core.library().expect("a library");
        {
            use std::future::Future;
            use std::task::{Context, Waker};
            let mut slow = Box::pin(library.call(|_| {
                std::thread::sleep(Duration::from_millis(1_500));
                Ok(())
            }));
            let _ = slow.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        }
        drop(library);
        let started = std::time::Instant::now();
        drop(core);
        assert!(
            started.elapsed() < Duration::from_millis(700),
            "the thread that dropped the core waited for the library: {:?}",
            started.elapsed()
        );
        runtime.shutdown_timeout(Duration::from_secs(10));
    }
}
