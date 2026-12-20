// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `move_to`, `set_liked`, `add_tag`, `remove_tag`, `delete` and
//! `record_progress`: the commands on one article, and [`Core::command`], the
//! runner that every command of the library side uses.
//!
//! # How a command is made
//!
//! A command does five things, in this order:
//!
//! 1. **In the method**, on the thread that calls it: it counts itself in
//!    (`alive`, so that a command called just before `close` is done or
//!    refused, never lost), takes its place in the articles' queue (so that
//!    commands reach the library in the order they were called) and gets the
//!    library.
//! 2. **In its task**, it waits for its turn.
//! 3. It does **one transaction**, on the library's thread, in which it also
//!    reads what the thing was before: the entry of Undo is made from that,
//!    never from what a screen believed.
//! 4. Still holding its turn, it pushes the **entry of Undo** (which sends
//!    `Undo`), and then
//! 5. sends **its events**: what an event says is already true when it
//!    arrives, and the events of two commands are in the order of the
//!    commands.
//!
//! A command that fails in step 3 changes nothing, pushes nothing and sends
//! nothing. A command whose answer is dropped goes on, and one that panics
//! gives up its place in the queue.

use jiff::Timestamp;
use rusqlite::{Connection, Transaction};

use super::app::Core;
use super::events::{Articles, Event};
use super::input::{later_than, Destination, Fraction, Name};
use super::row::Placed;
use super::task::Task;
use super::undo::{Step, UndoId, UndoKind, HOLD_BACK};
use super::FacadeError;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::types::{Item, ItemId, Progress, TagId};
use crate::library::{folders, items, tags, LibraryError};
use crate::reader::ReaderError;
use crate::secrets::SecretStore;
use crate::sync::outbox::{self, Thing};

/// The time before which an action that Undo may take back is not sent.
pub(super) fn hold_back(now: Timestamp) -> Option<Timestamp> {
    now.checked_add(HOLD_BACK).ok()
}

/// Where an article goes, as the outbox says it.
pub(super) fn outbox_destination(to: Destination) -> outbox::Destination {
    match to {
        Destination::Inbox => outbox::Destination::Inbox,
        Destination::Archive => outbox::Destination::Archive,
        Destination::Folder(folder) => outbox::Destination::Folder(folder),
    }
}

/// Moves the article, unless it is there, and makes the step that undoes the
/// move. The commands do their work in these functions, in the transaction, and
/// the tests of the outbox make the same steps to meet the undo.
pub(crate) fn queue_move(
    transaction: &Transaction<'_>,
    item: ItemId,
    to: Destination,
    now: Timestamp,
) -> Result<Option<Step>, LibraryError> {
    let stored = items::get(transaction, item)?;
    if Destination::of_item(&stored) == to {
        return Ok(None);
    }
    let trace = outbox::trace(transaction, item, Thing::Place)?;
    let before = outbox::move_item(transaction, item, outbox_destination(to), now)?;
    Ok(Some(Step::Move {
        item,
        to,
        before,
        trace: Some(outbox::traced(transaction, trace)?),
    }))
}

/// Likes the article or takes it out of Favorites, unless it is as asked.
pub(crate) fn queue_like(
    transaction: &Transaction<'_>,
    item: ItemId,
    liked: bool,
    now: Timestamp,
) -> Result<Option<Step>, LibraryError> {
    let before = items::get(transaction, item)?.liked;
    if before == liked {
        return Ok(None);
    }
    let trace = outbox::trace(transaction, item, Thing::Like)?;
    outbox::like(transaction, item, liked, now)?;
    Ok(Some(Step::Like {
        item,
        before,
        trace: Some(outbox::traced(transaction, trace)?),
    }))
}

/// Puts the tag on the article. `created` says that the command made the tag.
pub(crate) fn queue_tag(
    transaction: &Transaction<'_>,
    item: ItemId,
    tag: TagId,
    created: bool,
    now: Timestamp,
) -> Result<Step, LibraryError> {
    let trace = outbox::trace(transaction, item, Thing::Tag(tag))?;
    outbox::add_tag(transaction, item, tag, now)?;
    Ok(Step::AddedTag {
        item,
        tag,
        created,
        trace: Some(outbox::traced(transaction, trace)?),
    })
}

/// Takes the tag off the article, which has it.
pub(crate) fn queue_untag(
    transaction: &Transaction<'_>,
    item: ItemId,
    tag: TagId,
    now: Timestamp,
) -> Result<Step, LibraryError> {
    let name = tags::get(transaction, tag)?.name;
    let trace = outbox::trace(transaction, item, Thing::Tag(tag))?;
    outbox::remove_tag(transaction, item, tag, now)?;
    Ok(Step::RemovedTag {
        item,
        tag,
        name,
        trace: Some(outbox::traced(transaction, trace)?),
    })
}

/// Where the article is, with the title of its folder.
pub(super) fn placed(connection: &Connection, item: &Item) -> Result<Placed, LibraryError> {
    let folder = match item.folder_id {
        Some(folder) => Some(folders::get(connection, folder)?.title),
        None => None,
    };
    Ok(Placed {
        destination: Destination::of_item(item),
        folder,
    })
}

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    /// A command of the articles' queue; see the [module](self).
    ///
    /// `change` runs inside the transaction, with the time of the command, and
    /// answers what `after` needs. `after` runs holding the turn, once the
    /// transaction is committed: it pushes the entry of Undo, sends the events
    /// and makes the answer.
    pub(super) fn command<R, T>(
        &self,
        change: impl FnOnce(&Transaction<'_>, Timestamp) -> Result<R, LibraryError> + Send + 'static,
        after: impl FnOnce(&Self, R) -> T + Send + 'static,
    ) -> Task<T>
    where
        R: Send + 'static,
        T: Send + 'static,
    {
        self.command_with(
            false,
            |_| (),
            move |transaction, now, ()| change(transaction, now),
            after,
        )
    }

    /// A command that has work to do before it changes anything, and not on the
    /// thread of the library, which every other call waits for: `prepare` runs
    /// holding the turn, on a thread for blocking work, and what it makes goes
    /// to `change`. The place in the queue is taken in the method, as for any
    /// command, so the order of the calls is kept.
    pub(super) fn command_prepared<P, R, T>(
        &self,
        prepare: impl FnOnce(Timestamp) -> P + Send + 'static,
        change: impl FnOnce(&Transaction<'_>, Timestamp, P) -> Result<R, LibraryError> + Send + 'static,
        after: impl FnOnce(&Self, R) -> T + Send + 'static,
    ) -> Task<T>
    where
        P: Send + 'static,
        R: Send + 'static,
        T: Send + 'static,
    {
        self.command_with(true, prepare, change, after)
    }

    fn command_with<P, R, T, E>(
        &self,
        blocking: bool,
        prepare: impl FnOnce(Timestamp) -> P + Send + 'static,
        change: impl FnOnce(&Transaction<'_>, Timestamp, P) -> Result<R, E> + Send + 'static,
        after: impl FnOnce(&Self, R) -> T + Send + 'static,
    ) -> Task<T>
    where
        P: Send + 'static,
        R: Send + 'static,
        T: Send + 'static,
        E: Into<FacadeError> + Send + 'static,
    {
        let alive = match self.alive() {
            Ok(alive) => alive,
            Err(error) => return Task::ready(Err(error)),
        };
        let turn = self.inner.order.articles();
        let library = match self.library() {
            Ok(library) => library,
            Err(error) => return Task::ready(Err(error)),
        };
        let core = self.clone();
        Task::spawn(&self.inner.runtime, async move {
            let _alive = alive;
            let _turn = turn.await;
            let now = (core.inner.clock)();
            let prepared = if blocking {
                core.inner
                    .runtime
                    .spawn_blocking(move || prepare(now))
                    .await
                    .map_err(|_| FacadeError::Closed)?
            } else {
                prepare(now)
            };
            let done = library
                .call(move |connection| {
                    let transaction = connection.transaction()?;
                    match change(&transaction, now, prepared) {
                        Ok(done) => {
                            transaction.commit()?;
                            Ok(Ok(done))
                        }
                        // The transaction goes out of scope and is rolled back:
                        // an error of the change never leaves half of it.
                        Err(error) => Ok(Err(error)),
                    }
                })
                .await?
                .map_err(Into::into)?;
            Ok(after(&core, done))
        })
    }

    /// A command whose change answers [`ReaderError`]: the same as
    /// [`command`](Self::command), and **any error rolls the transaction back**
    /// and comes to the caller as itself ([`FacadeError::Reader`], or the
    /// library's own). The reader's functions that change something take the
    /// transaction, and answer `ReaderError`, which `command` cannot carry.
    pub(super) fn command_reader<R, T>(
        &self,
        change: impl FnOnce(&Transaction<'_>, Timestamp) -> Result<R, ReaderError> + Send + 'static,
        after: impl FnOnce(&Self, R) -> T + Send + 'static,
    ) -> Task<T>
    where
        R: Send + 'static,
        T: Send + 'static,
    {
        self.command_with(
            false,
            |_| (),
            move |transaction, now, ()| change(transaction, now),
            after,
        )
    }

    /// [`command_reader`](Self::command_reader) with work to do before the
    /// transaction, as [`command_prepared`](Self::command_prepared) has: the
    /// copy of a font file, which must not be made inside it.
    pub(super) fn command_reader_prepared<P, R, T>(
        &self,
        prepare: impl FnOnce(Timestamp) -> P + Send + 'static,
        change: impl FnOnce(&Transaction<'_>, Timestamp, P) -> Result<R, ReaderError> + Send + 'static,
        after: impl FnOnce(&Self, R) -> T + Send + 'static,
    ) -> Task<T>
    where
        P: Send + 'static,
        R: Send + 'static,
        T: Send + 'static,
    {
        self.command_with(true, prepare, change, after)
    }

    /// Tells that these articles changed.
    pub(super) fn publish_changed(&self, items: Vec<ItemId>) {
        self.publish(Event::Articles(Articles::Changed { items }));
    }

    pub(super) fn move_to(&self, item: ItemId, to: Destination) -> Task<Option<UndoId>> {
        self.command(
            move |transaction, now| queue_move(transaction, item, to, now),
            move |core, step| {
                let undo = core.push_undo(UndoKind::Move(to), step?);
                core.publish_changed(vec![item]);
                core.queued();
                Some(undo)
            },
        )
    }

    pub(super) fn set_liked(&self, item: ItemId, liked: bool) -> Task<Option<UndoId>> {
        self.command(
            move |transaction, now| queue_like(transaction, item, liked, now),
            move |core, step| {
                let undo = core.push_undo(UndoKind::Like(liked), step?);
                core.publish_changed(vec![item]);
                core.queued();
                Some(undo)
            },
        )
    }

    pub(super) fn add_tag(&self, item: ItemId, name: Name) -> Task<Option<UndoId>> {
        self.command(
            move |transaction, now| {
                items::get(transaction, item)?;
                let (tag, made) = match tags::find_by_name(transaction, name.as_str())? {
                    Some(tag) => (tag.id, false),
                    None => (tags::create(transaction, name.as_str())?, true),
                };
                let had = !made
                    && tags::of_item(transaction, item)?
                        .iter()
                        .any(|own| own.id == tag);
                if had {
                    return Ok(None);
                }
                Ok(Some(queue_tag(transaction, item, tag, made, now)?))
            },
            move |core, step| {
                let undo = core.push_undo(UndoKind::AddTag, step?);
                core.publish_changed(vec![item]);
                core.publish(Event::Tags);
                core.queued();
                Some(undo)
            },
        )
    }

    pub(super) fn remove_tag(&self, item: ItemId, tag: TagId) -> Task<Option<UndoId>> {
        self.command(
            move |transaction, now| {
                items::get(transaction, item)?;
                tags::get(transaction, tag)?;
                if !tags::of_item(transaction, item)?
                    .iter()
                    .any(|own| own.id == tag)
                {
                    return Ok(None);
                }
                Ok(Some(queue_untag(transaction, item, tag, now)?))
            },
            move |core, step| {
                let undo = core.push_undo(UndoKind::RemoveTag, step?);
                core.publish_changed(vec![item]);
                core.publish(Event::Tags);
                core.queued();
                Some(undo)
            },
        )
    }

    pub(super) fn delete(&self, item: ItemId) -> Task<UndoId> {
        self.command(
            move |transaction, now| {
                let stays_local = items::stays_local(transaction, item)?;
                let deleted = outbox::delete(transaction, item, now, hold_back(now))?;
                Ok((deleted, stays_local))
            },
            move |core, (deleted, stays_local)| {
                let undo = core.push_undo(
                    UndoKind::Delete,
                    Step::Delete {
                        deleted: Box::new(deleted),
                        stays_local,
                    },
                );
                core.publish(Event::Articles(Articles::Removed { items: vec![item] }));
                core.publish(Event::Tags);
                core.queued();
                undo
            },
        )
    }

    /// Records how far the reader has got: the place goes to Instapaper (the
    /// last write of an article is the only one queued), what was seen stays
    /// here, and both are written in one transaction so that a screen never
    /// reads one without the other. The time of the place is the clock's, or
    /// one second after the stored one when the clock is not later: a place
    /// that Instapaper holds with a later time would win the next pull and
    /// bring the old page back.
    pub(super) fn record_progress(
        &self,
        item: ItemId,
        place: Fraction,
        seen: Fraction,
    ) -> Task<()> {
        self.command(
            move |transaction, now| {
                let stored = items::get(transaction, item)?;
                let at = later_than(stored.progress.map(|progress| progress.timestamp), now);
                let progress = Progress {
                    percentage: place.get(),
                    timestamp: at,
                };
                outbox::record_progress(transaction, item, progress, now)?;
                items::set_seen(transaction, item, seen.get())
            },
            move |core, ()| {
                core.publish_changed(vec![item]);
                core.queued();
            },
        )
    }
}

/// What the tests of the five files of the library side share: a core on a
/// library in memory and a fake Instapaper, an account that can be connected, a
/// clock that the test moves, the events as a list, and a snapshot of the
/// whole library to compare before a command and after its undo.
#[cfg(test)]
pub(super) mod support {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use jiff::Timestamp;
    use rusqlite::types::ValueRef;
    use rusqlite::Connection;
    use tempfile::TempDir;
    use tokio::runtime::Handle;
    use tokio::time::timeout;

    use crate::content::fetch::Fetcher;
    use crate::content::images::ImageCache;
    use crate::facade::app::{locked, Core, Heavy};
    use crate::facade::events::{Event, Events};
    use crate::facade::paths::Paths;
    use crate::facade::state::Network;
    use crate::instapaper::fake::{FakeConnector, FakeInstapaper};
    use crate::instapaper::types::{BookmarkId, UserId};
    use crate::library::connection::Library;
    use crate::library::items::{self, NewItem};
    use crate::library::settings::{InstapaperLink, INSTAPAPER_LINK, INSTAPAPER_SYNC};
    use crate::library::types::{Content, ContentSource, FolderId, ItemId, Origin, Residence};
    use crate::library::LibraryError;
    use crate::secrets::MemorySecretStore;
    use crate::sync::outbox::{self, Action};
    use crate::sync::prefetch::Prefetcher;

    pub type TestCore = Core<FakeConnector, MemorySecretStore>;

    /// The clock of a test begins here, in Unix seconds.
    pub const START: i64 = 1_800_000_000;
    pub const ACCOUNT: UserId = UserId(7);

    /// A core on a library in memory, with a fake Instapaper nobody has told
    /// to answer anything, and a clock that stands still until the test moves
    /// it.
    pub struct World {
        pub core: TestCore,
        pub fake: FakeInstapaper,
        pub clock: Arc<AtomicI64>,
        /// The folder of the images, kept until the test ends.
        pub folder: TempDir,
    }

    impl World {
        /// No account, the network there.
        /// Offline, like the engine's own tests: the engine, which starts with
        /// the core, makes no cycle, and so no event and no request of its own.
        pub async fn new() -> Self {
            Self::with_network(Network::Offline).await
        }

        /// The network is there for the commands that look at it (a page is
        /// fetched, a text is downloaded again), but the engine is not asked to
        /// come: its cycle waits for a command to call `queued`, which the
        /// tests that use this one do not.
        pub async fn online() -> Self {
            Self::with_network(Network::Online).await
        }

        pub async fn with_network(network: Network) -> Self {
            let folder = tempfile::tempdir().expect("a folder");
            let fake = FakeInstapaper::new();
            let clock = Arc::new(AtomicI64::new(START));
            let ticks = Arc::clone(&clock);
            let core = TestCore::from_library(
                Library::open_in_memory().await.expect("a library"),
                Paths::in_memory(folder.path().join("images")),
                Handle::current(),
                fake.connector(),
                Arc::new(MemorySecretStore::default()),
                Arc::new(move || {
                    Timestamp::from_second(ticks.load(Ordering::SeqCst)).expect("a time")
                }),
                // Born offline, so that the engine that starts with the core makes
                // no cycle and no event of its own: these tests are of the
                // commands. What the core knows of the network is set below, and
                // the engine is not asked to come back.
                Network::Offline,
            )
            .await
            .expect("a core");
            // The startup ends offline, and the network is told after it: a core
            // that starts online makes a cycle at once.
            let started = async {
                while locked(&core.inner.engine).scheduler.is_none() {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            };
            tokio::time::timeout(Duration::from_secs(10), started)
                .await
                .expect("the startup ended");
            locked(&core.inner.session).set_network(network);
            core.update_status(|status| status.network = network);
            Self {
                core,
                fake,
                clock,
                folder,
            }
        }

        /// An account is connected, with the switch on and a client whose
        /// token works.
        pub async fn connected() -> Self {
            let world = Self::new().await;
            world.connect().await;
            world
        }

        /// `connected`, with the network there (see `online`).
        pub async fn connected_online() -> Self {
            let world = Self::online().await;
            world.connect().await;
            world
        }

        pub async fn connect(&self) {
            self.sql(|connection| {
                connection.execute(
                    "INSERT INTO sync_state (service, account_id) VALUES ('instapaper', 7)
                     ON CONFLICT (service) DO UPDATE SET account_id = 7",
                    [],
                )?;
                INSTAPAPER_LINK.write(connection, &InstapaperLink::Connected)?;
                INSTAPAPER_SYNC.write(connection, &true)
            })
            .await;
            locked(&self.core.inner.session).install(self.fake.clone(), ACCOUNT);
        }

        /// The text and the images, built as the startup builds them, on the
        /// folder of this world. The cache, to look into it.
        pub fn install_heavy(&self) -> ImageCache {
            let library = self.core.library().expect("a library");
            let folder = self.folder.path().join("images");
            let cache = ImageCache::new(&folder).expect("a cache");
            let prefetcher = Prefetcher::new(
                library,
                Fetcher::new().expect("a fetcher"),
                cache.clone(),
                &folder,
            );
            *locked(&self.core.inner.heavy) = Some(Heavy {
                prefetcher,
                images: cache.clone(),
            });
            cache
        }

        /// The switch "Sync with Instapaper".
        /// What `Status.waiting` says once it has caught up with the outbox
        /// (the count is read on the runtime, and arrives when it arrives), and
        /// what the outbox holds.
        pub async fn waiting_told(&self) -> (u64, u64) {
            let held = self.sql(crate::sync::account::waiting).await;
            for _ in 0..100 {
                if self.core.status().waiting == held {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            (self.core.status().waiting, held)
        }

        pub async fn switch(&self, on: bool) {
            self.sql(move |connection| INSTAPAPER_SYNC.write(connection, &on))
                .await;
        }

        pub fn now(&self) -> i64 {
            self.clock.load(Ordering::SeqCst)
        }

        /// Runs `read` on the library's thread.
        pub async fn sql<T: Send + 'static>(
            &self,
            read: impl FnOnce(&Connection) -> Result<T, LibraryError> + Send + 'static,
        ) -> T {
            self.core
                .library()
                .expect("a library")
                .call(move |connection| read(connection))
                .await
                .expect("a call to the library")
        }

        /// An article saved at the second `saved`, from a URL of its own. One
        /// on Instapaper has a bookmark.
        pub async fn article(&self, residence: Residence, saved: i64) -> ItemId {
            self.sql(move |connection| {
                let mut new = NewItem::new(
                    Origin::Url,
                    residence,
                    Timestamp::from_second(saved).expect("a time"),
                );
                new.url = Some(format!("https://example.org/{saved}"));
                new.title = Some(format!("Article {saved}"));
                if residence == Residence::Instapaper {
                    new.remote_id = Some(BookmarkId(1_000 + saved));
                }
                Ok(items::upsert(connection, &new)?.0)
            })
            .await
        }

        pub async fn folder(&self, title: &'static str, residence: Residence) -> FolderId {
            self.sql(move |connection| {
                Ok(crate::library::folders::create(connection, title, residence)?.id)
            })
            .await
        }

        /// Everything the library holds that an undo must put back.
        pub async fn snapshot(&self) -> Snapshot {
            self.sql(Snapshot::read).await
        }

        pub fn tick(&self, seconds: i64) {
            self.clock.fetch_add(seconds, Ordering::SeqCst);
        }

        /// A subscription that has read its `Reload`.
        pub async fn events(&self) -> Events {
            let mut events = self.core.subscribe();
            assert_eq!(events.next().await, Some(Event::Reload));
            events
        }
    }

    /// A text that is ready to read.
    pub fn text(markdown: &str) -> Content {
        Content {
            markdown: markdown.to_owned(),
            plain_text: markdown.to_owned(),
            words: Some(u32::try_from(markdown.split_whitespace().count()).unwrap_or(0)),
            paywalled: false,
            direction: None,
            language: None,
            images: Vec::new(),
            source: ContentSource::Local,
            fetched_at: Timestamp::from_second(START).expect("a time"),
        }
    }

    /// Every event that is waiting, in order, but the `Status` ones (the count
    /// of what waits is read on the runtime, and arrives when it arrives).
    pub async fn drained(events: &mut Events) -> Vec<Event> {
        let mut seen = Vec::new();
        while let Ok(Some(event)) = timeout(Duration::from_millis(40), events.next()).await {
            if !matches!(event, Event::Status(_)) {
                seen.push(event);
            }
        }
        seen
    }

    /// The library, as an undo must leave it.
    ///
    /// The tables are compared as they are. The outbox is not: the module that
    /// writes it says that two actions on the same thing do not cancel out (a
    /// like and then an unlike sends the unlike), so what the undo of a move or
    /// of a like leaves is a row that says how the thing is now. It is compared
    /// by what it says, one intent for each thing of an article: every intent
    /// that was there is there, and one that was not says what the library
    /// says.
    #[derive(Debug, PartialEq)]
    pub struct Snapshot {
        pub tables: BTreeMap<&'static str, Vec<String>>,
        /// The rows of the outbox, as they are: for the undo of the commands
        /// whose rows never left, which leaves the queue as it was
        /// ([`assert_queue_restored`]).
        pub rows: Vec<String>,
        /// What the outbox asks, by thing: `move:3`, `like:3`, `tag:3:5`, and
        /// `<action>:<data>` for what is not on one thing of an article.
        pub intents: BTreeMap<String, String>,
        /// The intents that the library contradicts.
        pub stale: Vec<String>,
    }

    /// The tables whose rows an undo puts back: what is read of each, and the
    /// order. The folders are listed in the order they have, without their
    /// sort key: its gaps are fine (the schema says so), the order is what a
    /// person sees.
    const TABLES: [(&str, &str, &str); 6] = [
        ("items", "*", "id"),
        ("tags", "*", "id"),
        ("item_tags", "*", "item_id, tag_id"),
        ("folders", "id, residence, remote_id, title", "position, id"),
        ("content", "*", "item_id"),
        ("sync_state", "*", "service"),
    ];

    impl Snapshot {
        pub fn read(connection: &Connection) -> Result<Self, LibraryError> {
            let mut tables = BTreeMap::new();
            for (table, columns, order) in TABLES {
                tables.insert(table, Self::lines(connection, table, columns, order)?);
            }
            let rows = Self::lines(connection, "outbox", "*", "id")?;
            let (intents, stale) = Self::outbox(connection)?;
            Ok(Self {
                tables,
                rows,
                intents,
                stale,
            })
        }

        /// The rows of a table, each as a line.
        fn lines(
            connection: &Connection,
            table: &str,
            columns: &str,
            order: &str,
        ) -> Result<Vec<String>, LibraryError> {
            let mut statement =
                connection.prepare(&format!("SELECT {columns} FROM {table} ORDER BY {order}"))?;
            let columns = statement.column_count();
            let rows = statement.query_map([], |row| {
                let mut line = Vec::new();
                for column in 0..columns {
                    line.push(match row.get_ref(column)? {
                        ValueRef::Null => "NULL".to_owned(),
                        ValueRef::Integer(number) => number.to_string(),
                        ValueRef::Real(number) => number.to_string(),
                        ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned(),
                        ValueRef::Blob(bytes) => format!("{} bytes", bytes.len()),
                    });
                }
                Ok(line.join(" | "))
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        }

        fn outbox(
            connection: &Connection,
        ) -> Result<(BTreeMap<String, String>, Vec<String>), LibraryError> {
            let mut statement =
                connection.prepare("SELECT id, action, data FROM outbox ORDER BY id")?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut intents = BTreeMap::new();
            let mut stale = Vec::new();
            for (_, name, data) in rows {
                let action = Action::decode(&name, &data)?;
                let key = match &action {
                    Action::Move { item, .. } => format!("move:{}", item.0),
                    Action::Like { item, .. } => format!("like:{}", item.0),
                    Action::AddTag { item, tag } | Action::RemoveTag { item, tag } => {
                        format!("tag:{}:{}", item.0, tag.id.0)
                    }
                    // What names the thing is in the row, not the row: a
                    // reorder of the folders is a new row each time.
                    _ => format!("{name}:{data}"),
                };
                if Self::contradicts(connection, &action)? {
                    stale.push(key.clone());
                }
                intents.insert(key, format!("{name} {data}"));
            }
            Ok((intents, stale))
        }

        /// Whether the library says the opposite of what the action asks for,
        /// or the action names a tag that the library has not.
        fn contradicts(connection: &Connection, action: &Action) -> Result<bool, LibraryError> {
            if let Action::AddTag { tag, .. }
            | Action::RemoveTag { tag, .. }
            | Action::CreateTag { tag }
            | Action::RenameTag { tag } = action
            {
                let there = connection
                    .prepare("SELECT 1 FROM tags WHERE id = ?1")?
                    .exists([tag.id.0])?;
                if !there {
                    return Ok(true);
                }
            }
            Ok(match action {
                Action::Like { item, liked } => {
                    items::get(connection, *item).is_ok_and(|stored| stored.liked != *liked)
                }
                Action::Move { item, to } => items::get(connection, *item).is_ok_and(|stored| {
                    let there = match to {
                        outbox::Destination::Inbox => {
                            !stored.archived && stored.folder_id.is_none()
                        }
                        outbox::Destination::Archive => {
                            stored.archived && stored.folder_id.is_none()
                        }
                        outbox::Destination::Folder(folder) => stored.folder_id == Some(*folder),
                    };
                    !there
                }),
                Action::AddTag { item, tag } | Action::RemoveTag { item, tag } => {
                    let has = connection
                        .prepare("SELECT 1 FROM item_tags WHERE item_id = ?1 AND tag_id = ?2")?
                        .exists([item.0, tag.id.0])?;
                    let item_is_there = items::get(connection, *item).is_ok();
                    item_is_there && has != matches!(action, Action::AddTag { .. })
                }
                _ => false,
            })
        }
    }

    /// An undo put the library back: the tables are the same, every intent of
    /// the outbox that was there is there, and none says what the library does
    /// not, or names a tag that is not there.
    #[track_caller]
    /// The queue holds the very rows it held, not only rows that say the same.
    pub fn assert_queue_restored(before: &Snapshot, after: &Snapshot) {
        assert_eq!(before.rows, after.rows, "the queue is not as it was");
    }

    pub fn assert_restored(before: &Snapshot, after: &Snapshot) {
        for (table, rows) in &before.tables {
            assert_eq!(
                rows, &after.tables[table],
                "the table {table} is not as it was"
            );
        }
        for (key, value) in &before.intents {
            assert_eq!(
                after.intents.get(key),
                Some(value),
                "the outbox lost or changed {key}"
            );
        }
        assert_eq!(
            after.stale,
            Vec::<String>::new(),
            "the outbox asks what the library does not say"
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::support::*;
    use crate::facade::events::{Articles, Event};
    use crate::facade::input::{Destination, Fraction, Name};
    use crate::facade::state::Network;
    use crate::facade::undo::UndoKind;
    use crate::facade::FacadeError;
    use crate::library::types::{FolderId, ItemId, Residence, TagId};
    use crate::library::{items, LibraryError};

    fn changed(items: &[ItemId]) -> Event {
        Event::Articles(Articles::Changed {
            items: items.to_vec(),
        })
    }

    fn name(typed: &str) -> Name {
        Name::new(typed).expect("a name")
    }

    // --- command_prepared -----------------------------------------------------

    #[tokio::test]
    async fn what_a_command_prepares_is_made_on_a_thread_for_blocking_work() {
        let world = World::new().await;
        let done = world
            .core
            .command_prepared(
                // Only a thread for blocking work may wait for a future.
                |_| tokio::runtime::Handle::current().block_on(async { 7 }),
                |_, _, prepared| Ok(prepared),
                |_, done| done,
            )
            .await;
        assert_eq!(done, Ok(7));
    }

    // --- move_to --------------------------------------------------------------

    #[tokio::test]
    async fn moving_an_article_to_the_archive_puts_it_there_and_leaves_an_entry_of_undo() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let mut events = world.events().await;
        let undo = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry of undo");
        let stored = world.sql(move |c| items::get(c, item)).await;
        assert!(stored.archived);
        assert!(world.core.can_undo(undo));
        assert_eq!(
            world.core.last_undo(),
            Some(UndoKind::Move(Destination::Archive))
        );
        assert_eq!(
            drained(&mut events).await,
            [
                Event::Undo(Some(UndoKind::Move(Destination::Archive))),
                changed(&[item])
            ]
        );
    }

    #[tokio::test]
    async fn moving_an_article_to_the_place_it_is_in_changes_nothing_and_makes_no_entry() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let mut events = world.events().await;
        let moved = world.core.move_to(item, Destination::Inbox).await;
        assert_eq!(moved, Ok(None));
        assert_eq!(world.core.last_undo(), None);
        assert_eq!(drained(&mut events).await, []);
    }

    #[tokio::test]
    async fn a_move_that_fails_changes_nothing_and_says_nothing() {
        let world = World::new().await;
        let on_instapaper = world.article(Residence::Instapaper, 100).await;
        let only_here = world.folder("Private", Residence::Local).await;
        let mut events = world.events().await;
        assert_eq!(
            world
                .core
                .move_to(on_instapaper, Destination::Folder(only_here))
                .await,
            Err(FacadeError::Library(LibraryError::LocalFolder))
        );
        assert_eq!(
            world.core.move_to(ItemId(404), Destination::Archive).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        assert_eq!(
            world
                .core
                .move_to(on_instapaper, Destination::Folder(FolderId(404)))
                .await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        assert_eq!(world.core.last_undo(), None);
        assert_eq!(drained(&mut events).await, []);
    }

    #[tokio::test]
    async fn an_article_only_in_lectern_may_go_into_a_folder_only_in_lectern() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let folder = world.folder("Private", Residence::Local).await;
        let moved = world
            .core
            .move_to(item, Destination::Folder(folder))
            .await
            .expect("moved");
        assert!(moved.is_some());
        let stored = world.sql(move |c| items::get(c, item)).await;
        assert_eq!(stored.folder_id, Some(folder));
    }

    #[tokio::test]
    async fn a_move_of_an_article_on_instapaper_is_queued_and_nothing_leaves_with_the_switch_off() {
        let world = World::connected().await;
        world.switch(false).await;
        let item = world.article(Residence::Instapaper, 100).await;
        world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved");
        let rows = world
            .sql(|c| {
                Ok(c.prepare("SELECT action FROM outbox")?
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await;
        assert_eq!(rows, ["move"]);
        assert_eq!(world.fake.calls(), []);
    }

    // --- set_liked -----------------------------------------------------------

    #[tokio::test]
    async fn liking_an_article_leaves_an_entry_and_liking_it_again_leaves_none() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let mut events = world.events().await;
        let undo = world.core.set_liked(item, true).await.expect("liked");
        assert!(undo.is_some());
        assert!(world.sql(move |c| items::get(c, item)).await.liked);
        assert_eq!(
            drained(&mut events).await,
            [Event::Undo(Some(UndoKind::Like(true))), changed(&[item])]
        );
        assert_eq!(world.core.set_liked(item, true).await, Ok(None));
        assert_eq!(drained(&mut events).await, []);
        assert_eq!(
            world.core.set_liked(ItemId(404), true).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_like_and_an_unlike_called_one_after_the_other_end_not_liked_always() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        for round in 0..300 {
            // Neither is waited for before the next is called, as a screen does.
            let first = world.core.set_liked(item, true);
            let second = world.core.set_liked(item, false);
            let third = world.core.set_liked(item, true);
            let fourth = world.core.set_liked(item, false);
            for answer in [first, second, third, fourth] {
                answer.await.expect("a command");
            }
            let liked = world.sql(move |c| items::get(c, item)).await.liked;
            assert!(!liked, "round {round}: the last call was an unlike");
        }
    }

    // --- add_tag and remove_tag ----------------------------------------------

    #[tokio::test]
    async fn adding_a_tag_makes_it_when_there_is_none_of_that_name_and_ignores_the_case() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let other = world.article(Residence::Local, 101).await;
        let mut events = world.events().await;
        let undo = world
            .core
            .add_tag(item, name("Rust"))
            .await
            .expect("tagged");
        assert!(undo.is_some());
        assert_eq!(
            drained(&mut events).await,
            [
                Event::Undo(Some(UndoKind::AddTag)),
                changed(&[item]),
                Event::Tags
            ]
        );
        // The same tag, by another spelling, on another article: one tag.
        world
            .core
            .add_tag(other, name("rust"))
            .await
            .expect("tagged");
        let tags = world.sql(crate::library::tags::list).await;
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].items, 2);
        // An article that has the tag: nothing changes, no entry.
        assert_eq!(world.core.add_tag(item, name("RUST")).await, Ok(None));
        assert_eq!(
            world.core.add_tag(ItemId(404), name("rust")).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        let _ = drained(&mut events).await;
        assert_eq!(world.core.add_tag(item, name("rust")).await, Ok(None));
        assert_eq!(drained(&mut events).await, []);
    }

    #[tokio::test]
    async fn removing_a_tag_takes_it_off_and_one_the_article_lacks_is_not_an_error() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        let tag = world
            .sql(|c| Ok(crate::library::tags::list(c)?[0].tag.id))
            .await;
        let mut events = world.events().await;
        let undo = world.core.remove_tag(item, tag).await.expect("removed");
        assert!(undo.is_some());
        assert_eq!(
            drained(&mut events).await,
            [
                Event::Undo(Some(UndoKind::RemoveTag)),
                changed(&[item]),
                Event::Tags
            ]
        );
        assert_eq!(world.core.remove_tag(item, tag).await, Ok(None));
        assert_eq!(
            world.core.remove_tag(item, TagId(404)).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        assert_eq!(
            world.core.remove_tag(ItemId(404), tag).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        assert_eq!(drained(&mut events).await, []);
    }

    // --- delete --------------------------------------------------------------

    #[tokio::test]
    async fn deleting_an_article_takes_it_and_its_tags_out_and_the_second_delete_finds_nothing() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        let mut events = world.events().await;
        let undo = world.core.delete(item).await.expect("deleted");
        assert!(world.core.can_undo(undo));
        assert_eq!(world.core.last_undo(), Some(UndoKind::Delete));
        assert_eq!(
            world
                .core
                .library()
                .expect("a library")
                .call(move |c| items::get(c, item))
                .await
                .expect_err("gone"),
            LibraryError::NotFound
        );
        assert_eq!(
            drained(&mut events).await,
            [
                Event::Undo(Some(UndoKind::Delete)),
                Event::Articles(Articles::Removed { items: vec![item] }),
                Event::Tags
            ]
        );
        // The second finds nothing, and makes no entry.
        assert_eq!(
            world.core.delete(item).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        assert_eq!(drained(&mut events).await, []);
        assert_eq!(world.core.last_undo(), Some(UndoKind::Delete));
    }

    #[tokio::test]
    async fn the_delete_of_an_article_on_instapaper_is_held_back_for_the_undo() {
        let world = World::connected().await;
        let item = world.article(Residence::Instapaper, 100).await;
        let now = world.now();
        world.core.delete(item).await.expect("deleted");
        let not_before = world
            .sql(|c| {
                Ok(c.query_row(
                    "SELECT not_before FROM outbox WHERE action = 'delete'",
                    [],
                    |row| row.get::<_, i64>(0),
                )?)
            })
            .await;
        assert_eq!(not_before, now + 10);
    }

    // --- record_progress ------------------------------------------------------

    fn fraction(number: f64) -> Fraction {
        Fraction::new(number).expect("a fraction")
    }

    #[tokio::test]
    async fn the_place_and_what_was_seen_are_written_together_and_what_was_seen_is_never_behind() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let mut events = world.events().await;
        world
            .core
            .record_progress(item, fraction(0.5), fraction(0.7))
            .await
            .expect("recorded");
        let stored = world.sql(move |c| items::get(c, item)).await;
        assert_eq!(stored.progress.map(|p| p.percentage), Some(0.5));
        assert_eq!(stored.seen, Some(0.7));
        assert_eq!(drained(&mut events).await, [changed(&[item])]);
        assert_eq!(world.core.last_undo(), None, "a position has no undo");
        // What was seen can be asked behind the place: it is not.
        world
            .core
            .record_progress(item, fraction(0.9), fraction(0.2))
            .await
            .expect("recorded");
        let stored = world.sql(move |c| items::get(c, item)).await;
        assert_eq!(stored.progress.map(|p| p.percentage), Some(0.9));
        assert_eq!(stored.seen, Some(0.9));
        // Going back in the text lowers both.
        world
            .core
            .record_progress(item, fraction(0.1), fraction(0.3))
            .await
            .expect("recorded");
        let stored = world.sql(move |c| items::get(c, item)).await;
        assert_eq!(stored.progress.map(|p| p.percentage), Some(0.1));
        assert_eq!(stored.seen, Some(0.3));
    }

    #[tokio::test]
    async fn two_positions_in_the_same_second_keep_the_time_moving_so_the_later_write_wins() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let mut times = Vec::new();
        for step in 1..=3 {
            world
                .core
                .record_progress(item, fraction(f64::from(step) / 10.0), fraction(0.5))
                .await
                .expect("recorded");
            let stored = world.sql(move |c| items::get(c, item)).await;
            times.push(stored.progress.expect("a position").timestamp.as_second());
        }
        assert_eq!(times, [START, START + 1, START + 2]);
        // The clock gets ahead: the time is the clock's.
        world.tick(100);
        world
            .core
            .record_progress(item, fraction(0.4), fraction(0.5))
            .await
            .expect("recorded");
        let stored = world.sql(move |c| items::get(c, item)).await;
        assert_eq!(
            stored.progress.expect("a position").timestamp.as_second(),
            START + 100
        );
    }

    #[tokio::test]
    async fn a_position_of_an_article_on_instapaper_waits_in_the_outbox_and_one_only_here_does_not()
    {
        let world = World::connected().await;
        let there = world.article(Residence::Instapaper, 100).await;
        let here = world.article(Residence::Local, 101).await;
        world
            .core
            .record_progress(here, fraction(0.5), fraction(0.5))
            .await
            .expect("recorded");
        assert_eq!(outbox_actions(&world).await, Vec::<String>::new());
        world
            .core
            .record_progress(there, fraction(0.5), fraction(0.6))
            .await
            .expect("recorded");
        world
            .core
            .record_progress(there, fraction(0.7), fraction(0.8))
            .await
            .expect("recorded");
        assert_eq!(
            outbox_actions(&world).await,
            ["progress"],
            "the last one only"
        );
        assert_eq!(world.fake.calls(), []);
        assert_eq!(
            world
                .core
                .record_progress(ItemId(404), fraction(0.5), fraction(0.5))
                .await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
    }

    async fn outbox_actions(world: &World) -> Vec<String> {
        world
            .sql(|c| {
                Ok(c.prepare("SELECT action FROM outbox ORDER BY id")?
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await
    }

    // --- A command is not lost -----------------------------------------------

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_command_called_just_before_close_is_done_or_refused_and_never_lost() {
        for round in 0..40 {
            let world = World::new().await;
            let mut items = Vec::new();
            for second in 0..40 {
                items.push(world.article(Residence::Local, 100 + second).await);
            }
            let library = world.core.library().expect("a library");
            let life = world.core.clone();
            let closing = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_micros(300)).await;
                life.inner.life.close(Duration::from_secs(30)).await
            });
            let mut answers = Vec::new();
            for item in &items {
                answers.push((*item, world.core.set_liked(*item, true)));
            }
            let mut done = 0;
            for (item, answer) in answers {
                match answer.await {
                    Ok(_) => {
                        let liked = library
                            .call(move |c| Ok(items::get(c, item)?.liked))
                            .await
                            .expect("a call");
                        assert!(liked, "round {round}: a command that answered Ok was lost");
                        done += 1;
                    }
                    Err(error) => assert_eq!(error, FacadeError::Closed, "round {round}"),
                }
            }
            let (_, all_ended) = closing.await.expect("the close");
            assert!(all_ended, "the commands in flight ended");
            let _ = done;
        }
    }

    #[tokio::test]
    async fn nothing_is_asked_of_a_core_that_is_closing() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        world.core.inner.life.begin_closing();
        assert_eq!(
            world.core.set_liked(item, true).await,
            Err(FacadeError::Closed)
        );
        assert_eq!(world.core.delete(item).await, Err(FacadeError::Closed));
        assert_eq!(
            world.core.move_to(item, Destination::Archive).await,
            Err(FacadeError::Closed)
        );
    }

    #[tokio::test]
    async fn offline_the_commands_work_and_nothing_leaves() {
        let world = World::with_network(Network::Offline).await;
        world.connect().await;
        let item = world.article(Residence::Instapaper, 100).await;
        world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved");
        world.core.set_liked(item, true).await.expect("liked");
        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        world.core.delete(item).await.expect("deleted");
        assert_eq!(world.fake.calls(), []);
    }

    /// After a command that queued something for Instapaper, `Status.waiting`
    /// says how many changes wait, and the outbox grew.
    async fn tells_the_waiting(world: &World, before: u64) -> u64 {
        let (told, held) = world.waiting_told().await;
        assert!(
            held > before,
            "the command queued nothing: {before} then {held}"
        );
        assert_eq!(told, held, "the status does not say what waits");
        held
    }

    #[tokio::test]
    async fn every_command_of_an_article_that_queues_tells_how_many_changes_wait() {
        let world = World::connected().await;
        let mut held = 0;
        let moved = world.article(Residence::Instapaper, 101).await;
        world
            .core
            .move_to(moved, Destination::Archive)
            .await
            .expect("moved");
        held = tells_the_waiting(&world, held).await;
        let liked = world.article(Residence::Instapaper, 102).await;
        world.core.set_liked(liked, true).await.expect("liked");
        held = tells_the_waiting(&world, held).await;
        let tagged = world.article(Residence::Instapaper, 103).await;
        world
            .core
            .add_tag(tagged, name("rust"))
            .await
            .expect("tagged");
        held = tells_the_waiting(&world, held).await;
        let untagged = world.article(Residence::Instapaper, 104).await;
        world
            .sql(move |c| {
                let tag = crate::library::tags::create(c, "gnome")?;
                crate::library::tags::add_to_item(c, untagged, tag)
            })
            .await;
        let tag = world
            .sql(move |c| Ok(crate::library::tags::of_item(c, untagged)?[0].id))
            .await;
        world.core.remove_tag(untagged, tag).await.expect("removed");
        held = tells_the_waiting(&world, held).await;
        let deleted = world.article(Residence::Instapaper, 105).await;
        world.core.delete(deleted).await.expect("deleted");
        held = tells_the_waiting(&world, held).await;
        let read = world.article(Residence::Instapaper, 106).await;
        world
            .core
            .record_progress(read, fraction(0.5), fraction(0.5))
            .await
            .expect("recorded");
        tells_the_waiting(&world, held).await;
    }

    #[tokio::test]
    async fn the_commands_called_before_close_are_all_done_though_none_had_begun() {
        let world = World::new().await;
        let mut items = Vec::new();
        for second in 0..20 {
            items.push(world.article(Residence::Local, 100 + second).await);
        }
        // Each one is called, and so is in the queue, before the close begins;
        // on this runtime, which has one thread, none of them has run yet.
        let answers: Vec<_> = items
            .iter()
            .map(|item| world.core.set_liked(*item, true))
            .collect();
        let (_, all_ended) = world.core.inner.life.close(Duration::from_secs(30)).await;
        assert!(all_ended);
        for answer in answers {
            assert!(
                answer.await.is_ok(),
                "a command called before the close was refused"
            );
        }
    }

    // --- the switch turned on --------------------------------------------------------

    /// Waits for the end of the next cycle.
    async fn ended(events: &mut crate::facade::events::Events) {
        use crate::facade::events::SyncEvent;
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), events.next())
                .await
                .expect("a cycle ends")
                .expect("the core is open");
            if matches!(event, Event::Sync(SyncEvent::Ended(_))) {
                return;
            }
        }
    }

    #[tokio::test]
    async fn what_was_done_with_the_switch_off_goes_to_instapaper_in_order_when_it_is_turned_on() {
        use crate::instapaper::fake::{Endpoint, NewBookmark};

        let world = World::connected_online().await;
        let bookmark = world
            .fake
            .add_bookmark(NewBookmark::url("https://example.org/a"));
        let mut events = world.events().await;
        world.core.sync_now().await.expect("asked");
        ended(&mut events).await;
        let item = world
            .sql(move |c| {
                Ok(c.query_row(
                    "SELECT id FROM items WHERE remote_id = ?1",
                    [bookmark],
                    |row| row.get::<_, ItemId>(0),
                )?)
            })
            .await;
        world.core.set_sync(false).await.expect("switched off");
        // Three commands, in this order: each one is a row that waits.
        world.core.set_liked(item, true).await.expect("liked");
        world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("archived");
        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        let waiting: Vec<String> = world
            .sql(|c| {
                Ok(c.prepare("SELECT action FROM outbox ORDER BY id")?
                    .query_map([], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?)
            })
            .await;
        assert_eq!(waiting, ["like", "move", "add_tag"]);
        world.tick(60);
        // Nothing left while the switch was off.
        assert!(world.fake.calls_to(Endpoint::LikeBookmark).is_empty());
        world.fake.clear_calls();
        let mut events = world.events().await;
        world.core.set_sync(true).await.expect("switched on");
        ended(&mut events).await;
        // The calls that these three made, in the order they were made in.
        let sent: Vec<Endpoint> = world
            .fake
            .calls()
            .iter()
            .map(crate::instapaper::fake::Call::endpoint)
            .filter(|endpoint| {
                matches!(
                    endpoint,
                    Endpoint::LikeBookmark | Endpoint::MoveBookmark | Endpoint::TagBookmark
                )
            })
            .collect();
        assert_eq!(
            sent,
            [
                Endpoint::LikeBookmark,
                Endpoint::MoveBookmark,
                Endpoint::TagBookmark
            ]
        );
        let remote = world.fake.bookmark(bookmark).expect("the bookmark");
        assert!(remote.liked, "{remote:?}");
        assert_eq!(world.snapshot().await.intents.len(), 0);
    }
}
