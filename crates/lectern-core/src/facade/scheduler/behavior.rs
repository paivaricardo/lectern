// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The engine at work: a core with a fake Instapaper behind it, a keyring in
//! memory and a library in memory, and what its cycles do, said by the events
//! and by the calls the fake saw.
//!
//! The tests run in real time, with no pause of the clock: a library on its
//! own thread and a paused clock do not go together, since the clock would
//! jump while a call of the library is on its way. What waits for a time is
//! decided by [`Engine::decide`], which has its tests with times of their
//! own; here a cycle is asked for, and the test waits for its end.

use std::collections::BTreeMap;
use std::future::{ready, Future};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use jiff::Timestamp;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::time::timeout;

use super::super::account::Connection;
use super::super::events::{Event, Events, SyncEvent};
use super::super::input::Name;
use super::super::order::Held;
use super::super::paths::Paths;
use super::super::state::{Account, Activity, Network, Problem, SyncSummary, Token};
use super::super::undo::{UndoId, UndoKind, UndoOutcome};
use super::super::FacadeError;
use super::*;
use crate::instapaper::fake::{
    Endpoint, FakeConnector, FakeInstapaper, HeldAnswer, NewBookmark, Step,
};
use crate::instapaper::types::{BookmarkId, MoveTarget};
use crate::instapaper::{ApiError, BookmarksApi};
use crate::library::connection::Library;
use crate::library::items;
use crate::library::settings::SyncInterval;
use crate::library::settings::SYNC_INTERVAL;
use crate::library::tags;
use crate::library::types::ItemId;
use crate::secrets::SecretStore;
use crate::secrets::{MemorySecretStore, Secret, SecretError, SecretKey};
use crate::sync::outbox::Destination;
use crate::sync::{account, outbox};

type TestCore<S = MemorySecretStore> = Core<FakeConnector, S>;

const LONG: Duration = Duration::from_secs(15);
const TOKEN: SecretKey = SecretKey::InstapaperToken;

/// A keyring that waits where a test says: the user has a prompt open.
#[derive(Default)]
struct Prompting {
    secrets: MemorySecretStore,
    /// Waits for `go` after storing the token.
    after_store: AtomicBool,
    /// Waits for `go` before reading it.
    before_read: AtomicBool,
    /// Fails to read it: the keyring is locked.
    locked: AtomicBool,
    /// Waits for `go` before deleting it.
    before_delete: AtomicBool,
    asked: Notify,
    go: Notify,
}

impl Prompting {
    async fn prompt(&self) {
        self.asked.notify_one();
        self.go.notified().await;
    }
}

impl SecretStore for Prompting {
    async fn store(&self, key: SecretKey, secret: &Secret) -> Result<(), SecretError> {
        self.secrets.store(key, secret).await?;
        if self.after_store.load(Ordering::SeqCst) {
            self.prompt().await;
        }
        Ok(())
    }

    async fn read(&self, key: SecretKey) -> Result<Option<Secret>, SecretError> {
        if self.before_read.load(Ordering::SeqCst) {
            self.prompt().await;
        }
        if self.locked.load(Ordering::SeqCst) {
            return Err(SecretError::Locked);
        }
        self.secrets.read(key).await
    }

    async fn delete(&self, key: SecretKey) -> Result<(), SecretError> {
        if self.before_delete.load(Ordering::SeqCst) {
            self.prompt().await;
        }
        self.secrets.delete(key).await
    }
}

/// A keyring that is locked, and stays so.
struct Locked;

impl SecretStore for Locked {
    fn store(
        &self,
        _: SecretKey,
        _: &Secret,
    ) -> impl Future<Output = Result<(), SecretError>> + Send {
        ready(Err(SecretError::Locked))
    }

    fn read(
        &self,
        _: SecretKey,
    ) -> impl Future<Output = Result<Option<Secret>, SecretError>> + Send {
        ready(Err(SecretError::Locked))
    }

    fn delete(&self, _: SecretKey) -> impl Future<Output = Result<(), SecretError>> + Send {
        ready(Err(SecretError::Locked))
    }
}

/// A core, the fake behind it, and the stream of its events.
struct Rig<S: SecretStore + 'static = MemorySecretStore> {
    core: TestCore<S>,
    fake: FakeInstapaper,
    secrets: Arc<S>,
    events: Events,
    _images: tempfile::TempDir,
}

impl Rig {
    /// A core with no account, offline, whose startup has ended.
    async fn new() -> Self {
        Self::with(Arc::new(MemorySecretStore::default())).await
    }

    /// With the first account connected, and the first cycle over.
    async fn connected() -> Self {
        let mut rig = Self::new().await;
        rig.go_online().await;
        rig.connect().await;
        rig
    }
}

impl<S: SecretStore + 'static> Rig<S> {
    async fn with(secrets: Arc<S>) -> Self {
        let library = Library::open_in_memory().await.expect("a library");
        Self::over(library, secrets, Network::Offline).await
    }

    /// A core on `library`, which the test filled.
    async fn over(library: Library, secrets: Arc<S>, network: Network) -> Self {
        let fake = FakeInstapaper::new();
        Self::over_fake(library, fake, secrets, network).await
    }

    async fn over_fake(
        library: Library,
        fake: FakeInstapaper,
        secrets: Arc<S>,
        network: Network,
    ) -> Self {
        let images = tempfile::tempdir().expect("a folder");
        let core = Core::from_library(
            library,
            Paths::in_memory(images.path()),
            Handle::current(),
            fake.connector(),
            Arc::clone(&secrets),
            Arc::new(Timestamp::now),
            network,
        )
        .await
        .expect("a core");
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let rig = Self {
            core,
            fake,
            secrets,
            events,
            _images: images,
        };
        rig.started().await;
        rig
    }

    /// Waits for the startup task: the scheduler is the last thing it starts.
    async fn started(&self) {
        let ended = async {
            while locked(&self.core.inner.engine).scheduler.is_none() {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        timeout(LONG, ended).await.expect("the startup ended");
    }

    /// The events up to the end of the next cycle, the end included.
    async fn cycle(&mut self) -> Vec<Event> {
        let mut seen = Vec::new();
        loop {
            let event = timeout(LONG, self.events.next())
                .await
                .expect("the cycle ends")
                .expect("the core is open");
            let end = matches!(
                event,
                Event::Sync(SyncEvent::Ended(_) | SyncEvent::Failed(_))
            );
            seen.push(event);
            if end {
                return seen;
            }
        }
    }

    /// The events that come in the next little while, if any.
    async fn quiet(&mut self) -> Vec<Event> {
        let mut seen = Vec::new();
        while let Ok(Some(event)) = timeout(Duration::from_millis(150), self.events.next()).await {
            seen.push(event);
        }
        seen
    }

    /// The network comes, and the cycle that follows ends.
    async fn go_online(&mut self) -> Vec<Event> {
        self.core.set_network(Network::Online);
        self.cycle().await
    }

    /// Connects the first account of the fake, and the cycle that follows
    /// ends.
    async fn connect(&mut self) -> Vec<Event> {
        let connection = self
            .core
            .connect(Secret::new(FakeInstapaper::TOKEN))
            .await
            .expect("connected");
        assert!(matches!(connection, Connection::Connected { .. }));
        self.cycle().await
    }

    /// Asks for a cycle, and waits for its end.
    async fn sync(&mut self) -> Vec<Event> {
        self.core.sync_now().await.expect("a sync was asked for");
        self.cycle().await
    }

    fn account(&self) -> Account {
        self.core.status().account
    }

    /// A change that waits to go up: a folder, which the push creates on
    /// Instapaper with one request.
    async fn queue_a_folder(&self) {
        self.core
            .library()
            .expect("a library")
            .call(|connection| {
                let transaction = connection.transaction()?;
                outbox::create_folder(&transaction, "Queued", Timestamp::now())?;
                transaction.commit()?;
                Ok(())
            })
            .await
            .expect("a change of the library");
    }

    async fn stored_token(&self) -> Option<Secret> {
        self.secrets.read(TOKEN).await.expect("the keyring")
    }
}

/// Something that waits, with a time to give up: a test that locks up fails.
async fn within<T>(waiting: impl std::future::Future<Output = T>) -> T {
    timeout(LONG, waiting).await.expect("it ended in time")
}

/// Waits for the call that a test holds to arrive.
async fn arrived(held: &mut HeldAnswer) {
    timeout(LONG, held.arrived()).await.expect("the call came");
}

/// The events of the cycle, in the way the screens see them.
fn syncs(events: &[Event]) -> Vec<&SyncEvent> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Sync(sync) => Some(sync),
            _ => None,
        })
        .collect()
}

/// How the cycle ended; every `Started` has exactly one.
fn ended(events: &[Event]) -> &SyncSummary {
    let syncs = syncs(events);
    assert!(
        matches!(syncs.first(), Some(SyncEvent::Started)),
        "a cycle begins with Started: {syncs:?}"
    );
    assert_eq!(syncs.len(), 2, "one beginning and one end: {syncs:?}");
    match syncs[1] {
        SyncEvent::Ended(summary) => summary,
        other => panic!("the cycle did not end well: {other:?}"),
    }
}

// --- The first cycle ---------------------------------------------------------

#[tokio::test]
async fn a_core_with_no_account_only_downloads() {
    let mut rig = Rig::new().await;
    let events = rig.go_online().await;
    let summary = ended(&events);
    assert_eq!((summary.sent, summary.pulled.end), (0, None));
    assert!(!summary.interrupted && summary.problem.is_none());
    assert!(rig.fake.calls().is_empty(), "nothing goes to Instapaper");
    assert_eq!(rig.core.status().activity, Activity::Idle);
}

#[tokio::test]
async fn an_account_with_no_articles_says_synced_after_its_first_pull() {
    let rig = Rig::connected().await;
    let Account::Connected { last_sync, .. } = rig.account() else {
        panic!("the account is connected");
    };
    assert!(last_sync.is_some(), "a whole pull of nothing is a sync");
}

#[tokio::test]
async fn connecting_runs_a_full_cycle_that_pulls_and_says_synced() {
    let mut rig = Rig::new().await;
    rig.go_online().await;
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/one"));
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/two"));
    let events = rig.connect().await;
    let summary = ended(&events);
    assert_eq!(summary.pulled.items.added, 2);
    assert_eq!(
        summary.pulled.end,
        Some(crate::facade::state::PullEnd::Whole)
    );
    assert!(summary.problem.is_none());
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Articles(_))),
        "the lists are told: {events:?}"
    );
    assert!(matches!(
        rig.account(),
        Account::Connected {
            sync: true,
            last_sync: Some(_),
            token: Token::Working,
            ..
        }
    ));
}

// --- A cycle that is stopped, and one that fails -----------------------------

#[tokio::test]
async fn a_cycle_that_the_network_stops_ends_as_interrupted_and_the_next_goes_on() {
    let mut rig = Rig::connected().await;
    let mut held = rig.fake.hold_next(Endpoint::SyncBookmarks);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held).await;
    rig.core.set_network(Network::Offline);
    let events = rig.cycle().await;
    let summary = ended(&events);
    assert!(summary.interrupted && summary.problem.is_none());
    assert_eq!(rig.core.status().activity, Activity::Idle);
    assert!(!rig.core.is_cycling());
    drop(held);
    // Nothing starts while there is no network.
    assert!(syncs(&rig.quiet().await).is_empty());
    let events = rig.go_online().await;
    assert!(!ended(&events).interrupted);
}

#[tokio::test]
async fn a_cycle_that_panics_ends_as_a_failure_and_the_engine_goes_on() {
    let mut rig = Rig::connected().await;
    rig.fake
        .before_next(Endpoint::SyncBookmarks, |_| panic!("a bug in a test"));
    rig.core.sync_now().await.expect("asked");
    let events = rig.cycle().await;
    assert_eq!(
        syncs(&events),
        [&SyncEvent::Started, &SyncEvent::Failed(Problem::Internal)]
    );
    assert_eq!(rig.core.status().activity, Activity::Idle);
    assert!(!rig.core.is_cycling());
    // A bug is told by the status too, for the screen that opens later.
    assert_eq!(rig.core.status().problem, Some(Problem::Internal));
    // The next one runs as any, and the next good cycle takes it away.
    rig.fake.clear_failures();
    let events = rig.sync().await;
    assert!(!ended(&events).interrupted);
    assert_eq!(rig.core.status().problem, None);
}

#[tokio::test]
async fn a_token_that_instapaper_refuses_stops_the_account_until_a_new_one() {
    let mut rig = Rig::connected().await;
    rig.fake.script([Step::Fail(ApiError::Unauthorized)]);
    let events = rig.sync().await;
    assert_eq!(ended(&events).problem, Some(Problem::TokenRefused));
    assert!(matches!(
        rig.account(),
        Account::Connected {
            token: Token::Refused,
            ..
        }
    ));
    assert_eq!(rig.core.status().problem, Some(Problem::TokenRefused));
    // The order of what a sync says: no network first, then the token.
    rig.core.set_network(Network::Offline);
    assert_eq!(rig.core.sync_now().await, Err(FacadeError::Offline));
    rig.core.set_network(Network::Online);
    // A cycle with a token that does not work sends nothing to Instapaper.
    rig.fake.clear_calls();
    rig.cycle().await;
    assert_eq!(rig.core.sync_now().await, Err(FacadeError::InvalidToken));
    assert!(syncs(&rig.quiet().await).is_empty());
    assert!(rig.fake.calls().is_empty(), "{:?}", rig.fake.calls());
    // A new token brings it back.
    rig.connect().await;
    assert!(matches!(
        rig.account(),
        Account::Connected {
            token: Token::Working,
            ..
        }
    ));
    assert_eq!(rig.core.status().problem, None);
}

#[tokio::test]
async fn what_a_sync_asked_for_says_before_anything_else_is_tried() {
    let mut rig = Rig::new().await;
    assert_eq!(rig.core.sync_now().await, Err(FacadeError::Offline));
    rig.go_online().await;
    assert_eq!(rig.core.sync_now().await, Err(FacadeError::NotConnected));
    rig.connect().await;
    rig.core.set_sync(false).await.expect("the switch is off");
    assert_eq!(rig.core.sync_now().await, Err(FacadeError::SyncOff));
}

// --- A disconnect ------------------------------------------------------------

#[tokio::test]
async fn a_disconnect_sends_what_waits_first_and_keeps_the_token_to_undo() {
    let rig = Rig::connected().await;
    rig.queue_a_folder().await;
    let done = within(rig.core.disconnect()).await.expect("disconnected");
    assert_eq!(done.waiting, 0, "what waited went up");
    assert_eq!(rig.fake.calls_to(Endpoint::CreateFolder).len(), 1);
    assert!(matches!(rig.account(), Account::Disconnected { .. }));
    assert!(rig.stored_token().await.is_some(), "the undo needs it");
    assert!(matches!(rig.core.last_undo(), Some(UndoKind::Disconnect)));
}

#[tokio::test]
async fn a_disconnect_offline_leaves_what_waits_in_the_queue() {
    let mut rig = Rig::connected().await;
    rig.queue_a_folder().await;
    rig.core.set_network(Network::Offline);
    rig.quiet().await;
    let done = rig.core.disconnect().await.expect("disconnected");
    assert_eq!(done.waiting, 1);
    assert!(rig.fake.calls_to(Endpoint::CreateFolder).is_empty());
}

#[tokio::test]
async fn a_disconnect_stops_the_cycle_that_runs_and_no_other_starts() {
    let mut rig = Rig::connected().await;
    let mut held = rig.fake.hold_next(Endpoint::SyncBookmarks);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held).await;
    rig.core.disconnect().await.expect("disconnected");
    let events = rig.cycle().await;
    assert!(ended(&events).interrupted);
    drop(held);
    // The account is not there any more: a cycle only downloads.
    rig.core.set_network(Network::Offline);
    rig.core.set_network(Network::Online);
    let events = rig.cycle().await;
    assert_eq!(ended(&events).pulled.end, None);
}

#[tokio::test]
async fn the_last_push_of_a_disconnect_is_cut_when_it_takes_too_long() {
    let rig = Rig::connected().await;
    locked(&rig.core.inner.engine).push_limit = Duration::from_millis(100);
    rig.queue_a_folder().await;
    let mut held = rig.fake.hold_next(Endpoint::CreateFolder);
    let disconnect = rig.core.disconnect();
    arrived(&mut held).await;
    let done = timeout(LONG, disconnect)
        .await
        .expect("the disconnect ended")
        .expect("disconnected");
    assert_eq!(done.waiting, 1, "the change stays for the same account");
    assert!(matches!(rig.account(), Account::Disconnected { .. }));
    // The push that was cut is gone: it holds nothing.
    let free = timeout(Duration::from_secs(2), rig.core.inner.gates.cycle()).await;
    assert!(free.is_ok(), "the cycle gate is free");
}

#[tokio::test]
async fn closing_cuts_the_last_push_of_a_disconnect_and_it_still_ends() {
    let rig = Rig::connected().await;
    // Longer than the test waits: only `close` can end the push.
    locked(&rig.core.inner.engine).push_limit = Duration::from_secs(120);
    rig.queue_a_folder().await;
    let mut held = rig.fake.hold_next(Endpoint::CreateFolder);
    let disconnect = rig.core.disconnect();
    arrived(&mut held).await;
    timeout(LONG, rig.core.close())
        .await
        .expect("closed in time")
        .expect("closed");
    let done = timeout(LONG, disconnect)
        .await
        .expect("the disconnect ended")
        .expect("it ended before the library closed");
    assert_eq!(done.waiting, 1);
    // The app quits: the undo ends with it, and the token leaves the keyring.
    assert!(rig.stored_token().await.is_none());
}

#[tokio::test]
async fn the_close_of_an_old_toast_leaves_the_undo_of_a_newer_disconnect() {
    let mut rig = Rig::connected().await;
    let first = rig.core.disconnect().await.expect("disconnected").undo;
    // Connecting again ends the undo of the first.
    rig.connect().await;
    assert_eq!(rig.core.last_undo(), None);
    let second = rig.core.disconnect().await.expect("disconnected").undo;
    assert_ne!(first, second);
    rig.core.finish_disconnect(first).await.expect("ignored");
    assert!(rig.stored_token().await.is_some());
    assert_eq!(rig.core.last_undo(), Some(UndoKind::Disconnect));
    rig.core.finish_disconnect(second).await.expect("finished");
    assert!(rig.stored_token().await.is_none());
    assert_eq!(rig.core.last_undo(), None);
}

#[tokio::test]
async fn the_undo_of_a_disconnect_brings_the_account_and_the_cycles_back() {
    let mut rig = Rig::connected().await;
    let done = rig.core.disconnect().await.expect("disconnected");
    // What `undo` does: it takes the entry, and holds the account's place.
    assert!(rig.core.take_undo(Some(done.undo)).is_some());
    let held = Held {
        articles: None,
        account: Some(rig.core.inner.order.account().await),
        disconnect: Some(done.undo),
    };
    let undone = rig.core.undo_disconnect(&held).await;
    assert_eq!(undone, Ok(UndoOutcome::Reverted));
    drop(held);
    let events = rig.cycle().await;
    assert!(ended(&events).problem.is_none());
    assert!(matches!(
        rig.account(),
        Account::Connected {
            sync: true,
            token: Token::Working,
            ..
        }
    ));
    assert!(!rig.core.is_cycling());
}

// --- The switch and the interval ---------------------------------------------

#[tokio::test]
async fn turning_the_switch_off_stops_the_cycle_and_on_asks_for_a_full_one() {
    let mut rig = Rig::connected().await;
    let mut held = rig.fake.hold_next(Endpoint::SyncBookmarks);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held).await;
    assert_eq!(rig.core.set_sync(false).await, Ok(None));
    let events = rig.cycle().await;
    assert!(ended(&events).interrupted);
    drop(held);
    assert!(matches!(
        rig.account(),
        Account::Connected { sync: false, .. }
    ));
    // The cycle that was stopped is asked for again, and with the switch off
    // it only downloads: no cycle goes to Instapaper.
    rig.fake.clear_calls();
    let events = rig.cycle().await;
    assert_eq!(ended(&events).pulled.end, None);
    rig.core.set_network(Network::Offline);
    rig.core.set_network(Network::Online);
    let events = rig.cycle().await;
    assert_eq!(ended(&events).pulled.end, None);
    assert!(rig.fake.calls().is_empty());
    rig.core.set_sync(true).await.expect("the switch is on");
    let events = rig.cycle().await;
    assert!(ended(&events).pulled.end.is_some(), "a full cycle");
}

#[tokio::test]
async fn the_interval_is_kept_told_and_given_to_the_scheduler() {
    let mut rig = Rig::connected().await;
    rig.core
        .set_sync_interval(SyncInterval::Manual)
        .await
        .expect("kept");
    let seen = rig.quiet().await;
    assert!(seen.contains(&Event::Settings), "{seen:?}");
    assert_eq!(
        locked(&rig.core.inner.engine).interval,
        SyncInterval::Manual
    );
    let kept = rig
        .core
        .library()
        .expect("a library")
        .call(|connection| SYNC_INTERVAL.read(connection))
        .await;
    assert_eq!(kept, Ok(SyncInterval::Manual));
}

// --- A 429 ---------------------------------------------------------------------

fn too_many(seconds: u64) -> ApiError {
    ApiError::RateLimited {
        retry_after: Some(Duration::from_secs(seconds)),
    }
}

async fn paused_until(rig: &Rig) -> Option<Timestamp> {
    let library = rig.core.library().expect("a library");
    account::rate_limited_until(&library, Timestamp::now())
        .await
        .expect("the library")
}

#[tokio::test]
async fn a_429_of_the_pull_leaves_instapaper_alone_for_the_push_and_the_texts() {
    let mut rig = Rig::connected().await;
    rig.fake.script([Step::Fail(too_many(600))]);
    let events = rig.sync().await;
    let summary = ended(&events);
    assert!(matches!(
        summary.problem,
        Some(Problem::RateLimited { until: Some(_) })
    ));
    assert!(paused_until(&rig).await.is_some(), "the push finds it");
    // Another cycle, with something to push and something to pull: no
    // request at all goes to Instapaper until the pause is over.
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/later"));
    rig.queue_a_folder().await;
    rig.fake.clear_calls();
    let events = rig.sync().await;
    let summary = ended(&events);
    assert!(matches!(
        summary.problem,
        Some(Problem::RateLimited { until: Some(_) })
    ));
    assert_eq!((summary.sent, summary.waiting), (0, 1));
    assert_eq!(summary.pulled.end, None, "the pull waits");
    assert!(rig.fake.calls().is_empty(), "{:?}", rig.fake.calls());
    // It asks for the pull again when the pause is over.
    assert!(locked(&rig.core.inner.engine).wants.full_at.is_some());
}

#[tokio::test]
async fn a_429_of_the_parse_leaves_the_push_alone_as_well() {
    let mut rig = Rig::new().await;
    rig.go_online().await;
    let id = rig
        .fake
        .add_bookmark(NewBookmark::url("https://example.com/slow"));
    rig.fake
        .script_on(Endpoint::ParseBookmark, [Step::Fail(too_many(600))]);
    let events = rig.connect().await;
    assert!(matches!(
        ended(&events).problem,
        Some(Problem::RateLimited { until: Some(_) })
    ));
    assert!(paused_until(&rig).await.is_some());
    assert_eq!(rig.fake.calls_to(Endpoint::ParseBookmark).len(), 1);
    // The push and the texts are asked for again when the pause is over.
    let again = locked(&rig.core.inner.engine)
        .wants
        .retry_at
        .map(|at| at.saturating_duration_since(tokio::time::Instant::now()))
        .expect("another try is asked for");
    assert!(again > Duration::from_secs(550), "{again:?}");
    // Nothing more is asked of Instapaper meanwhile.
    rig.queue_a_folder().await;
    rig.fake.clear_calls();
    let events = rig.sync().await;
    assert_eq!(ended(&events).sent, 0);
    assert!(rig.fake.calls().is_empty(), "{:?}", rig.fake.calls());
    let _ = id;
}

// --- The start, and the keyring ------------------------------------------------

/// A library with the first account connected, as a core finds it at the
/// next opening, and the keyring that holds its token.
async fn connected_library(secrets: &impl SecretStore) -> (Library, FakeInstapaper) {
    let fake = FakeInstapaper::new();
    let library = Library::open_in_memory().await.expect("a library");
    let connected = account::connect(
        &library,
        secrets,
        &fake.connector(),
        Secret::new(FakeInstapaper::TOKEN),
    )
    .await
    .expect("connected");
    assert!(matches!(connected, account::Outcome::Connected(_)));
    (library, fake)
}

#[tokio::test]
async fn a_core_opened_on_a_connected_library_reads_the_keyring_and_syncs() {
    let secrets = Arc::new(MemorySecretStore::default());
    let (library, fake) = connected_library(&*secrets).await;
    library
        .call(|connection| SYNC_INTERVAL.write(connection, &SyncInterval::Hour))
        .await
        .expect("an interval");
    fake.add_bookmark(NewBookmark::url("https://example.com/one"));
    let mut rig = Rig::over_fake(library, fake, secrets, Network::Offline).await;
    // The startup read both: the keyring gave the client, the library the
    // interval.
    assert!(matches!(
        rig.account(),
        Account::Connected {
            token: Token::Working,
            ..
        }
    ));
    assert_eq!(locked(&rig.core.inner.engine).interval, SyncInterval::Hour);
    let events = rig.go_online().await;
    assert_eq!(ended(&events).pulled.items.added, 1);
}

#[tokio::test]
async fn the_status_of_a_connected_library_says_nobody_has_checked_the_token_until_the_keyring_answers(
) {
    let secrets = Arc::new(Prompting::default());
    let (library, fake) = connected_library(&*secrets).await;
    secrets.before_read.store(true, Ordering::SeqCst);
    let images = tempfile::tempdir().expect("a folder");
    let core = Core::from_library(
        library,
        Paths::in_memory(images.path()),
        Handle::current(),
        fake.connector(),
        Arc::clone(&secrets),
        Arc::new(Timestamp::now),
        Network::Online,
    )
    .await
    .expect("a core");
    // The screens show the articles at once, with a token nobody has checked.
    assert!(matches!(
        core.status().account,
        Account::Connected {
            token: Token::Checking,
            ..
        }
    ));
    timeout(LONG, secrets.asked.notified())
        .await
        .expect("the keyring is asked");
    // The user has the prompt open. The gate of the images is not held, so
    // that a text that is asked for does not wait behind the prompt.
    let free = timeout(Duration::from_secs(2), core.inner.gates.images_write()).await;
    assert!(
        free.is_ok(),
        "the images gate is free while the keyring waits"
    );
    drop(free);
    // No cycle began: the account is not known yet.
    assert!(!core.is_cycling());
    assert!(locked(&core.inner.engine).scheduler.is_none());
    let mut events = core.subscribe();
    secrets.go.notify_one();
    loop {
        let event = timeout(LONG, events.next())
            .await
            .expect("a cycle")
            .expect("open");
        if matches!(event, Event::Sync(SyncEvent::Ended(_))) {
            break;
        }
    }
    assert!(matches!(
        core.status().account,
        Account::Connected {
            token: Token::Working,
            ..
        }
    ));
}

#[tokio::test]
async fn a_keyring_that_cannot_be_read_leaves_the_account_without_a_working_token() {
    let (library, fake) = connected_library(&MemorySecretStore::default()).await;
    fake.clear_calls();
    let mut rig = Rig::over_fake(library, fake, Arc::new(Locked), Network::Offline).await;
    assert!(matches!(
        rig.account(),
        Account::Connected {
            token: Token::Unreadable(SecretError::Locked),
            ..
        }
    ));
    // A cycle sends nothing to Instapaper: only what lives here is downloaded.
    let events = rig.go_online().await;
    assert!(ended(&events).problem.is_none());
    assert!(rig.fake.calls().is_empty());
    // A sync asked for reads the keyring again, and says why it fails.
    assert_eq!(
        rig.core.sync_now().await,
        Err(FacadeError::Secret(SecretError::Locked))
    );
}

#[tokio::test]
async fn a_connect_that_is_dropped_while_the_keyring_waits_leaves_a_repaired_state() {
    let secrets = Arc::new(Prompting::default());
    secrets.after_store.store(true, Ordering::SeqCst);
    let mut rig = Rig::with(Arc::clone(&secrets)).await;
    rig.go_online().await;
    let attempt = rig.core.connect(Secret::new(FakeInstapaper::TOKEN));
    timeout(LONG, secrets.asked.notified())
        .await
        .expect("the keyring is asked");
    // The token is in the keyring and the library has no account yet.
    assert!(rig.stored_token().await.is_some());
    drop(attempt);
    secrets.go.notify_one();
    // The next command of the account comes after the repair, which cleared
    // what the cut-short connection left, and which held the engine back.
    within(rig.core.set_sync(true))
        .await
        .expect_err("no account");
    assert!(rig.stored_token().await.is_none(), "no token nobody uses");
    assert!(matches!(rig.account(), Account::None));
    assert_eq!(locked(&rig.core.inner.engine).paused, 0);
    // The engine is whole: it connects, and syncs.
    secrets.after_store.store(false, Ordering::SeqCst);
    let events = rig.connect().await;
    assert!(ended(&events).problem.is_none());
}

#[tokio::test]
async fn no_cycle_begins_while_an_account_command_waits_for_the_keyring() {
    let secrets = Arc::new(Prompting::default());
    secrets.after_store.store(true, Ordering::SeqCst);
    let mut rig = Rig::with(Arc::clone(&secrets)).await;
    rig.go_online().await;
    let attempt = rig.core.connect(Secret::new(FakeInstapaper::TOKEN));
    // The pause was raised in the call, before the command took its place.
    assert!(locked(&rig.core.inner.engine).is_paused());
    timeout(LONG, secrets.asked.notified())
        .await
        .expect("the keyring is asked");
    rig.core.want_full();
    assert!(syncs(&rig.quiet().await).is_empty(), "held back");
    secrets.go.notify_one();
    within(attempt).await.expect("connected");
    // The command ended: what was asked for goes on.
    let events = rig.cycle().await;
    assert!(!ended(&events).interrupted);
}

#[tokio::test]
async fn a_command_of_the_account_raises_the_pause_when_it_is_called() {
    let rig = Rig::connected().await;
    for call in 0..3 {
        let paused = match call {
            0 => {
                let task = rig.core.disconnect();
                (locked(&rig.core.inner.engine).paused, drop(task)).0
            }
            1 => {
                let task = rig.core.set_sync(true);
                (locked(&rig.core.inner.engine).paused, drop(task)).0
            }
            _ => {
                let task = rig.core.connect(Secret::new(FakeInstapaper::TOKEN));
                (locked(&rig.core.inner.engine).paused, drop(task)).0
            }
        };
        assert!(paused >= 1, "call {call}");
        // Whatever it comes to, the count goes back to zero.
        timeout(LONG, async {
            while locked(&rig.core.inner.engine).paused > 0 {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("the pause is lowered");
    }
}

#[tokio::test]
async fn nothing_holds_the_core_alive_but_what_runs() {
    let rig = Rig::connected().await;
    let weak = Arc::downgrade(&rig.core.inner);
    drop(rig);
    let gone = async {
        while weak.upgrade().is_some() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    timeout(LONG, gone)
        .await
        .expect("the scheduler asleep does not keep the core");
}

// --- Another account ------------------------------------------------------------

#[tokio::test]
async fn another_account_is_a_question_and_the_answer_takes_the_old_one_out() {
    let mut rig = Rig::new().await;
    rig.go_online().await;
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/mine"));
    rig.connect().await;
    let hers = rig.fake.add_account(
        crate::instapaper::types::User {
            id: crate::instapaper::types::UserId(977),
            username: "helena@example.org".to_owned(),
            premium: true,
        },
        Secret::new("fake-token-of-the-other"),
    );
    hers.add_bookmark(NewBookmark::url("https://example.com/hers"));
    // Something of the old account that a list of Undo holds.
    let entry = rig.core.push_undo(
        UndoKind::Like(true),
        crate::facade::undo::Step::Like {
            item: crate::library::types::ItemId(1),
            before: false,
            trace: None,
        },
    );
    rig.quiet().await;
    // The other token is a question, and nothing of the old account moves.
    let Connection::OtherAccount(question) =
        within(rig.core.connect(Secret::new("fake-token-of-the-other")))
            .await
            .expect("a question")
    else {
        panic!("another account is a question");
    };
    assert_eq!(question.articles(), 1);
    let seen = rig.quiet().await;
    assert!(!seen.contains(&Event::Reload), "{seen:?}");
    assert!(syncs(&seen).is_empty(), "no cycle for a question");
    assert_eq!(rig.core.last_undo(), Some(UndoKind::Like(true)));
    assert!(matches!(
        rig.account(),
        Account::Connected {
            token: Token::Working,
            ..
        }
    ));
    // The answer: the old account's articles and list of Undo go, the lists
    // read it all again, and the new account is pulled.
    let connection = within(rig.core.replace_account(question))
        .await
        .expect("replaced");
    assert!(matches!(connection, Connection::Connected { .. }));
    assert_eq!(rig.core.last_undo(), None);
    let events = rig.cycle().await;
    assert!(events.contains(&Event::Reload), "{events:?}");
    assert!(events.contains(&Event::UndoGone(entry)), "{events:?}");
    assert_eq!(ended(&events).pulled.items.added, 1);
    let Account::Connected { username, .. } = rig.account() else {
        panic!("connected");
    };
    assert_eq!(username.as_deref(), Some("helena@example.org"));
}

#[tokio::test]
async fn connecting_the_same_account_again_does_not_reload_the_lists() {
    let mut rig = Rig::connected().await;
    rig.core.disconnect().await.expect("disconnected");
    rig.quiet().await;
    let events = rig.connect().await;
    assert!(!events.contains(&Event::Reload), "{events:?}");
}

// --- Starting and closing --------------------------------------------------------

#[tokio::test]
async fn the_start_cleans_the_images_that_no_article_cites() {
    let images = tempfile::tempdir().expect("a folder");
    // What an article that is gone left: an image, two hours old.
    let stray = images.path().join("a".repeat(64));
    std::fs::write(&stray, b"an image").expect("a file");
    let old = std::time::SystemTime::now() - Duration::from_hours(2);
    std::fs::File::options()
        .write(true)
        .open(&stray)
        .and_then(|file| file.set_modified(old))
        .expect("an old file");
    let core = Core::from_library(
        Library::open_in_memory().await.expect("a library"),
        Paths::in_memory(images.path()),
        Handle::current(),
        FakeInstapaper::new().connector(),
        Arc::new(MemorySecretStore::default()),
        Arc::new(Timestamp::now),
        Network::Offline,
    )
    .await
    .expect("a core");
    let started = async {
        while locked(&core.inner.engine).scheduler.is_none() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    timeout(LONG, started).await.expect("the startup ended");
    assert!(!stray.exists());
}

#[tokio::test]
async fn closing_ends_the_streams_answers_closed_after_and_is_the_same_twice() {
    let mut rig = Rig::connected().await;
    let first = within(rig.core.close()).await;
    assert_eq!(first, Ok(()));
    assert_eq!(within(rig.core.close()).await, Ok(()));
    assert_eq!(rig.core.sync_now().await, Err(FacadeError::Closed));
    assert_eq!(rig.core.disconnect().await, Err(FacadeError::Closed));
    // What was sent before the end is read; then the stream ends.
    while within(rig.events.next()).await.is_some() {}
    assert!(
        rig.core.library().is_err(),
        "the library is out of the core"
    );
    assert!(locked(&rig.core.inner.engine).scheduler.is_none());
}

#[tokio::test]
async fn closing_stops_the_cycle_that_runs_and_says_so() {
    let mut rig = Rig::connected().await;
    let mut held = rig.fake.hold_next(Endpoint::SyncBookmarks);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held).await;
    within(rig.core.close()).await.expect("closed");
    let mut seen = Vec::new();
    while let Some(event) = within(rig.events.next()).await {
        seen.push(event);
    }
    let ends: Vec<_> = syncs(&seen);
    assert!(
        matches!(ends.last(), Some(SyncEvent::Ended(summary)) if summary.interrupted),
        "{ends:?}"
    );
}

// --- What a cycle does with what it meets ---------------------------------------

#[tokio::test]
async fn a_push_that_instapaper_refuses_marks_the_token_and_no_pull_follows() {
    let mut rig = Rig::connected().await;
    rig.queue_a_folder().await;
    rig.fake
        .script_on(Endpoint::CreateFolder, [Step::Fail(ApiError::Unauthorized)]);
    rig.fake.clear_calls();
    let events = rig.sync().await;
    assert_eq!(ended(&events).problem, Some(Problem::TokenRefused));
    assert!(matches!(
        rig.account(),
        Account::Connected {
            token: Token::Refused,
            ..
        }
    ));
    assert!(
        rig.fake.calls_to(Endpoint::SyncBookmarks).is_empty(),
        "no pull after a refusal: {:?}",
        rig.fake.calls()
    );
}

#[tokio::test]
async fn a_pause_that_the_push_wrote_holds_back_the_parse_of_the_next_cycle() {
    let mut rig = Rig::new().await;
    rig.go_online().await;
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/waiting"));
    // The first cycle pulls the article and stops at its text.
    let mut held = rig.fake.hold_next(Endpoint::ParseBookmark);
    let connection = rig
        .core
        .connect(Secret::new(FakeInstapaper::TOKEN))
        .await
        .expect("connected");
    assert!(matches!(connection, Connection::Connected { .. }));
    arrived(&mut held).await;
    rig.core.set_network(Network::Offline);
    rig.cycle().await;
    drop(held);
    // A 429 that a push wrote, as the library keeps it.
    let library = rig.core.library().expect("a library");
    let now = Timestamp::now();
    account::rate_limit(&library, now + Duration::from_secs(600), now)
        .await
        .expect("a pause");
    rig.core.set_network(Network::Online);
    let events = rig.cycle().await;
    assert!(matches!(
        ended(&events).problem,
        Some(Problem::RateLimited { until: Some(_) })
    ));
    assert_eq!(
        rig.fake.calls_to(Endpoint::ParseBookmark).len(),
        1,
        "the parse waits for the end of the pause"
    );
    assert!(rig.fake.calls_to(Endpoint::SyncBookmarks).len() <= 1);
}

#[tokio::test]
async fn an_account_command_that_needs_the_network_says_offline() {
    let rig = Rig::new().await;
    let token = Secret::new(FakeInstapaper::TOKEN);
    assert!(matches!(
        rig.core.connect(token).await,
        Err(FacadeError::Offline)
    ));
    assert!(rig.fake.calls().is_empty());
    assert!(matches!(rig.account(), Account::None));
}

#[tokio::test]
async fn stopping_the_cycle_waits_until_it_is_gone_and_has_let_go_of_what_it_held() {
    let mut rig = Rig::connected().await;
    let mut held = rig.fake.hold_next(Endpoint::SyncBookmarks);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held).await;
    // As a command of the account does: the cycle is asked for again, and the
    // pause holds it back until the command ends.
    let pause = rig.core.pause();
    let held_gate = timeout(Duration::ZERO, rig.core.inner.gates.cycle()).await;
    assert!(held_gate.is_err(), "the cycle holds the gate while it runs");
    rig.core.stop_cycle().await;
    // It is gone when the answer comes: it has said so, and holds nothing.
    let free = timeout(Duration::ZERO, rig.core.inner.gates.cycle()).await;
    assert!(free.is_ok(), "the cycle gate is free");
    drop(free);
    let events = rig.quiet().await;
    assert!(ended(&events).interrupted);
    drop(pause);
    drop(held);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stopping_the_cycle_waits_for_one_that_is_in_the_middle_of_a_step() {
    let mut rig = Rig::connected().await;
    rig.quiet().await;
    // The step of the cycle that comes waits for the status, which is held.
    let core = rig.core.clone();
    let (is_held, held) = tokio::sync::oneshot::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _status = locked(&core.inner.status);
        let _ = is_held.send(());
        let _ = released.recv();
    });
    held.await.expect("the status is held");
    rig.core.want_full();
    until("the cycle began", || {
        locked(&rig.core.inner.engine).cycle.is_some()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let pause = rig.core.pause();
    let mut stopping = Box::pin(rig.core.stop_cycle());
    assert!(
        timeout(Duration::from_millis(200), &mut stopping)
            .await
            .is_err(),
        "the cycle is still in its step, and is waited for"
    );
    release.send(()).expect("released");
    within(stopping).await;
    holder.join().expect("the holder ended");
    // It is gone when the answer comes, and holds nothing.
    let free = timeout(Duration::ZERO, rig.core.inner.gates.cycle()).await;
    assert!(free.is_ok(), "the cycle gate is free");
    drop(free);
    drop(pause);
    rig.quiet().await;
}

#[tokio::test]
async fn another_account_that_costs_nothing_is_connected_at_once_and_the_lists_reload() {
    let mut rig = Rig::connected().await;
    rig.core.disconnect().await.expect("disconnected");
    let _hers = rig.fake.add_account(
        crate::instapaper::types::User {
            id: crate::instapaper::types::UserId(977),
            username: "helena@example.org".to_owned(),
            premium: true,
        },
        Secret::new("fake-token-of-the-other"),
    );
    rig.quiet().await;
    // The first account had no articles and no changes: nothing to lose.
    let connection = within(rig.core.connect(Secret::new("fake-token-of-the-other")))
        .await
        .expect("connected");
    assert!(matches!(connection, Connection::Connected { .. }));
    let events = rig.cycle().await;
    assert!(events.contains(&Event::Reload), "{events:?}");
}

#[tokio::test]
async fn a_token_that_does_not_work_downloads_only_what_lives_in_lectern() {
    use crate::library::items::{self, NewItem};
    use crate::library::types::{Origin, Residence};
    const PAGE: &str = "<html><head><title>A page</title></head><body><article><h1>A page</h1>\
        <p>The walnut desk stood by the window, where the morning light fell on its worn \
        brass handles and on the books that nobody had opened for years.</p>\
        <p>The walnut desk stood by the window, where the morning light fell on its worn \
        brass handles and on the books that nobody had opened for years.</p>\
        <p>The walnut desk stood by the window, where the morning light fell on its worn \
        brass handles and on the books that nobody had opened for years.</p>\
        </article></body></html>";
    let mut server = mockito::Server::new_async().await;
    let mine = server
        .mock("GET", "/mine")
        .with_header("content-type", "text/html")
        .with_body(PAGE)
        .expect(1)
        .create_async()
        .await;
    // The text of this one is the parse's, and not before the token works.
    let theirs = server.mock("GET", "/theirs").expect(0).create_async().await;
    let (library, fake) = connected_library(&MemorySecretStore::default()).await;
    let (mine_at, theirs_at) = (
        format!("{}/mine", server.url()),
        format!("{}/theirs", server.url()),
    );
    library
        .call(move |connection| {
            let at = |second| Timestamp::from_second(second).expect("a time");
            let mut local = NewItem::new(Origin::Url, Residence::Local, at(1));
            local.url = Some(mine_at);
            items::upsert(connection, &local)?;
            let mut synced = NewItem::new(Origin::Instapaper, Residence::Instapaper, at(2));
            synced.url = Some(theirs_at);
            synced.remote_id = Some(crate::instapaper::types::BookmarkId(777));
            items::upsert(connection, &synced)?;
            Ok(())
        })
        .await
        .expect("two articles");
    fake.clear_calls();
    // The keyring is locked: the account is connected and has no token.
    let mut rig = Rig::over_fake(library, fake, Arc::new(Locked), Network::Offline).await;
    let events = rig.go_online().await;
    assert_eq!(ended(&events).texts, 1);
    mine.assert_async().await;
    theirs.assert_async().await;
    assert!(rig.fake.calls().is_empty());
}

#[tokio::test]
async fn a_keyring_that_opens_after_the_start_is_read_again_by_a_sync() {
    let secrets = Arc::new(Prompting::default());
    let (library, fake) = connected_library(&*secrets).await;
    secrets.locked.store(true, Ordering::SeqCst);
    let mut rig = Rig::over_fake(library, fake, Arc::clone(&secrets), Network::Online).await;
    assert!(matches!(
        rig.account(),
        Account::Connected {
            token: Token::Unreadable(SecretError::Locked),
            ..
        }
    ));
    rig.cycle().await;
    // The user unlocked it.
    secrets.locked.store(false, Ordering::SeqCst);
    let events = rig.sync().await;
    assert!(ended(&events).problem.is_none());
    assert!(matches!(
        rig.account(),
        Account::Connected {
            token: Token::Working,
            ..
        }
    ));
}

// --- What the review of the engine found ---------------------------------------

/// Waits until `done` says so, and fails if it never does.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let waited = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    assert!(timeout(LONG, waited).await.is_ok(), "never: {what}");
}

fn helena() -> crate::instapaper::types::User {
    crate::instapaper::types::User {
        id: crate::instapaper::types::UserId(977),
        username: "helena@example.org".to_owned(),
        premium: true,
    }
}

/// How many changes wait in the library, as the library says it.
async fn waiting_in_library<S: SecretStore + 'static>(rig: &Rig<S>) -> u64 {
    rig.core
        .library()
        .expect("a library")
        .call(|connection| account::waiting(connection))
        .await
        .expect("a count")
}

async fn items_in_library<S: SecretStore + 'static>(rig: &Rig<S>) -> i64 {
    rig.core
        .library()
        .expect("a library")
        .call(|c| Ok(c.query_row("SELECT count(*) FROM items", [], |r| r.get(0))?))
        .await
        .expect("a count")
}

/// How many articles still wait for a text.
async fn waiting_for_a_text<S: SecretStore + 'static>(rig: &Rig<S>) -> usize {
    rig.core
        .library()
        .expect("a library")
        .call(|c| crate::library::content::unfetched(c, Timestamp::now(), None, 500))
        .await
        .expect("a list")
        .len()
}

#[tokio::test]
async fn the_downloads_give_way_to_a_change_and_to_a_sync_now_and_go_on_afterwards() {
    let rig = Rig::connected().await;
    for n in 0..12 {
        rig.fake.add_bookmark(
            NewBookmark::url(format!("https://example.com/{n}")).content("<p>A text.</p>"),
        );
    }
    let mut held = rig.fake.hold_next(Endpoint::ParseBookmark);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held).await;
    // One text is on its way, and does not come.
    rig.fake.clear_calls();
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/new").content("<p>A text.</p>"));
    rig.queue_a_folder().await;
    rig.core.queued();
    rig.core.sync_now().await.expect("asked");
    until("the change goes up", || {
        !rig.fake.calls_to(Endpoint::CreateFolder).is_empty()
    })
    .await;
    until("the changes come", || {
        !rig.fake.calls_to(Endpoint::SyncBookmarks).is_empty()
    })
    .await;
    // The text that was on its way does not hold them back, and the
    // downloads go on from where they were.
    held.release();
    for _ in 0..200 {
        if waiting_for_a_text(&rig).await == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} texts never came", waiting_for_a_text(&rig).await);
}

#[tokio::test]
async fn a_cycle_that_a_command_cut_is_asked_for_again_when_the_command_changes_nothing() {
    for how in ["a token that does not work", "another account, and Cancel"] {
        let mut rig = Rig::connected().await;
        let _hers = rig
            .fake
            .add_account(helena(), Secret::new("fake-token-of-the-other"));
        // An article of the first account: another account is a question.
        rig.fake
            .add_bookmark(NewBookmark::url("https://example.com/a"));
        rig.sync().await;
        rig.queue_a_folder().await;
        let mut held = rig.fake.hold_next(Endpoint::CreateFolder);
        rig.core.queued();
        arrived(&mut held).await;
        let token = if how == "another account, and Cancel" {
            "fake-token-of-the-other"
        } else {
            "fake-bad"
        };
        let answer = within(rig.core.connect(Secret::new(token))).await;
        assert!(
            !matches!(answer, Ok(Connection::Connected { .. })),
            "{how}: {answer:?}"
        );
        // What was on its way goes up now, not in half an hour.
        let mut sent = false;
        for _ in 0..300 {
            if waiting_in_library(&rig).await == 0 {
                sent = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(sent, "{how}: the change stayed in the queue");
        rig.core.close().await.expect("closed");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_connect_that_is_dropped_too_late_and_ends_connected_pulls() {
    let secrets = Arc::new(Prompting::default());
    secrets.after_store.store(true, Ordering::SeqCst);
    let mut rig = Rig::with(Arc::clone(&secrets)).await;
    rig.go_online().await;
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/a"));
    let attempt = rig.core.connect(Secret::new(FakeInstapaper::TOKEN));
    within(secrets.asked.notified()).await;
    // The library is busy: the write that connects waits in its line.
    let (free, busy) = std::sync::mpsc::channel::<()>();
    let library = rig.core.library().expect("a library");
    let blocking = tokio::spawn(async move {
        library
            .call(move |_| {
                let _ = busy.recv();
                Ok(())
            })
            .await
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    secrets.go.notify_one();
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(attempt);
    tokio::time::sleep(Duration::from_millis(20)).await;
    free.send(()).expect("free");
    blocking.await.expect("ran").expect("free");
    secrets.go.notify_one();
    until("the repair", || locked(&rig.core.inner.engine).paused == 0).await;
    assert!(matches!(
        rig.account(),
        Account::Connected {
            token: Token::Working,
            ..
        }
    ));
    until("the pull", || {
        !rig.fake.calls_to(Endpoint::SyncBookmarks).is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_sync_now_during_a_cycle_that_only_sends_still_pulls() {
    let rig = Rig::connected().await;
    rig.fake.clear_calls();
    rig.queue_a_folder().await;
    let mut held = rig.fake.hold_next(Endpoint::CreateFolder);
    rig.core.queued();
    arrived(&mut held).await;
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/new"));
    assert_eq!(rig.core.sync_now().await, Ok(()));
    held.release();
    until("the pull", || {
        !rig.fake.calls_to(Endpoint::SyncBookmarks).is_empty()
    })
    .await;
}

#[tokio::test]
async fn another_account_that_costs_nothing_takes_the_undo_list_of_the_old_one_away() {
    let mut rig = Rig::connected().await;
    let _hers = rig
        .fake
        .add_account(helena(), Secret::new("fake-token-of-the-other"));
    rig.core.push_undo(
        UndoKind::Like(true),
        crate::facade::undo::Step::Like {
            item: crate::library::types::ItemId(1),
            before: false,
            trace: None,
        },
    );
    assert!(rig.core.last_undo().is_some());
    let answer = within(rig.core.connect(Secret::new("fake-token-of-the-other"))).await;
    assert!(
        matches!(answer, Ok(Connection::Connected { .. })),
        "{answer:?}"
    );
    assert_eq!(
        rig.core.last_undo(),
        None,
        "nothing of the old account to undo"
    );
    let events = rig.cycle().await;
    assert!(events.contains(&Event::Reload), "{events:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ends_of_the_cycles_come_in_the_order_of_their_beginnings_when_the_network_flaps() {
    let rig = Rig::connected().await;
    let seen = Arc::new(std::sync::Mutex::new(String::new()));
    let mut events = rig.core.subscribe();
    let into = Arc::clone(&seen);
    let reader = tokio::spawn(async move {
        while let Some(event) = events.next().await {
            if let Event::Sync(sync) = event {
                locked(&into).push(match sync {
                    SyncEvent::Started => 'S',
                    SyncEvent::Ended(_) => 'E',
                    SyncEvent::Failed(_) => 'F',
                });
            }
        }
    });
    let mut crossed = Vec::new();
    for round in 0..300 {
        let mut held = rig.fake.hold_next(Endpoint::SyncBookmarks);
        rig.core.sync_now().await.expect("asked");
        arrived(&mut held).await;
        // The first cycle is stopped, and a second one is asked for at once.
        rig.core.set_network(Network::Offline);
        rig.core.set_network(Network::Online);
        until("the second cycle ends", || {
            let engine = locked(&rig.core.inner.engine);
            !engine.wants.full && engine.cycle.is_none()
        })
        .await;
        drop(held);
        tokio::time::sleep(Duration::from_millis(2)).await;
        let round_events = std::mem::take(&mut *locked(&seen));
        if round_events != "SESE" {
            crossed.push((round, round_events));
        }
    }
    rig.core.close().await.expect("closed");
    reader.await.expect("read");
    assert!(crossed.is_empty(), "out of order: {crossed:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_cycle_begins_after_close_has_stopped_everything() {
    for round in 0..10 {
        let mut rig = Rig::connected().await;
        rig.quiet().await;
        let core = rig.core.clone();
        let handles = tokio::task::spawn_blocking(move || {
            let mut engine = locked(&core.inner.engine);
            engine.wants.full = true;
            core.inner.wake.notify_one();
            // The scheduler looked, and waits for the engine.
            std::thread::sleep(Duration::from_millis(30));
            core.inner.life.begin_closing();
            engine.stop_all()
        })
        .await
        .expect("stopped");
        for handle in handles {
            let _ = handle.await;
        }
        let events = rig.quiet().await;
        assert!(
            syncs(&events).is_empty(),
            "round {round}: a cycle began after the stop: {events:?}"
        );
    }
}

#[tokio::test]
async fn what_waits_is_what_the_library_says_at_the_end_of_a_cycle_that_a_change_met() {
    let mut rig = Rig::connected().await;
    let mut held = rig.fake.hold_next(Endpoint::SyncBookmarks);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held).await;
    rig.queue_a_folder().await;
    rig.core.queued();
    until("the count", || rig.core.status().waiting == 1).await;
    held.release();
    let events = rig.cycle().await;
    assert_eq!(ended(&events).waiting, 1);
    assert_eq!(rig.core.status().waiting, 1);
    assert_eq!(waiting_in_library(&rig).await, 1);
}

#[tokio::test]
async fn what_waits_stays_right_when_the_token_is_refused_and_a_change_comes_in_a_cycle() {
    let mut rig = Rig::connected().await;
    rig.fake.script([Step::Fail(ApiError::Unauthorized)]);
    rig.sync().await;
    let gate = rig.core.inner.gates.images_write().await;
    rig.core.want_full();
    until("the downloads", || {
        rig.core.status().activity == Activity::Downloading
    })
    .await;
    rig.queue_a_folder().await;
    rig.core.queued();
    until("the count", || rig.core.status().waiting == 1).await;
    drop(gate);
    rig.cycle().await;
    assert_eq!(rig.core.status().waiting, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_lists_are_told_what_a_pull_wrote_before_it_failed_or_was_stopped() {
    for how in ["500", "429", "the network goes"] {
        let mut rig = Rig::connected().await;
        rig.quiet().await;
        for n in 0..700 {
            rig.fake
                .add_bookmark(NewBookmark::url(format!("https://example.com/{n}")));
        }
        let mut held = None;
        match how {
            "500" => rig.fake.script_on(
                Endpoint::SyncBookmarks,
                [Step::Answer].into_iter().chain((0..8).map(|_| {
                    Step::Fail(ApiError::Server {
                        status: 500,
                        retry_after: None,
                    })
                })),
            ),
            "429" => rig.fake.script_on(
                Endpoint::SyncBookmarks,
                [Step::Answer, Step::Fail(too_many(600))],
            ),
            _ => {
                let first = rig.fake.hold_next(Endpoint::SyncBookmarks);
                held = Some(rig.fake.hold_next(Endpoint::SyncBookmarks));
                first.release();
            }
        }
        // The downloads wait: only the pull is on.
        let gate = rig.core.inner.gates.images_write().await;
        rig.core.sync_now().await.expect("asked");
        if let Some(held) = &mut held {
            arrived(held).await;
            rig.core.set_network(Network::Offline);
        } else {
            until("the downloads", || {
                rig.core.status().activity == Activity::Downloading
            })
            .await;
        }
        drop(gate);
        let events = rig.cycle().await;
        let end = events.len() - 1;
        let told = events[..end]
            .iter()
            .any(|event| matches!(event, Event::Articles(_)));
        assert!(told, "{how}: the lists were not told: {events:?}");
        assert!(items_in_library(&rig).await >= 500, "{how}");
        rig.core.close().await.expect("closed");
    }
}

#[tokio::test]
async fn a_failure_of_the_network_is_tried_again_in_a_minute_and_a_good_pull_forgets_it() {
    let dns = || ApiError::Network(crate::net::RequestFailure::Dns);
    let failing = || ApiError::Server {
        status: 500,
        retry_after: None,
    };
    let wait = |rig: &Rig| {
        locked(&rig.core.inner.engine)
            .wants
            .full_at
            .take()
            .map(|at| at.saturating_duration_since(tokio::time::Instant::now()))
    };
    for error in [dns(), failing()] {
        let mut rig = Rig::connected().await;
        rig.fake
            .script_on(Endpoint::SyncBookmarks, [Step::Fail(error)]);
        let events = rig.sync().await;
        assert!(ended(&events).problem.is_some());
        let first = wait(&rig).expect("a try is asked for");
        assert!(
            first > Duration::from_secs(50) && first <= Duration::from_mins(1),
            "{first:?}"
        );
        assert_eq!(locked(&rig.core.inner.engine).pull_failures, 1);
        // A pull that comes out whole forgets the failure, and asks for nothing.
        let events = rig.sync().await;
        assert!(ended(&events).problem.is_none());
        assert_eq!(locked(&rig.core.inner.engine).pull_failures, 0);
        assert_eq!(wait(&rig), None, "a clean cycle asks for no try");
    }
    // A change that did not go up, for want of a network, is tried again too.
    let mut rig = Rig::connected().await;
    rig.queue_a_folder().await;
    rig.fake
        .script_on(Endpoint::CreateFolder, [Step::Fail(dns())]);
    rig.core.want_full();
    rig.cycle().await;
    assert!(
        wait(&rig).is_some(),
        "a push that met no network is tried again"
    );
}

#[tokio::test]
async fn a_sync_asked_during_the_pull_starts_when_the_downloads_begin() {
    let mut rig = Rig::connected().await;
    rig.quiet().await;
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/a").content("<p>A text.</p>"));
    let mut pull = rig.fake.hold_next(Endpoint::SyncBookmarks);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut pull).await;
    // Asked while it pulls: the pull that is on began before, and is not the one
    // that was asked for.
    rig.core.sync_now().await.expect("asked");
    assert!(locked(&rig.core.inner.engine).wants.full);
    let mut parse = rig.fake.hold_next(Endpoint::ParseBookmark);
    pull.release();
    arrived(&mut parse).await;
    // The downloads give way as they begin, and a second cycle takes its turn
    // while the text is still held.
    let mut began = 0;
    while began < 2 {
        let event = within(rig.events.next()).await.expect("an event");
        if event == Event::Sync(SyncEvent::Started) {
            began += 1;
        }
    }
    parse.release();
    rig.quiet().await;
}

#[tokio::test]
async fn a_cycle_that_gave_way_says_the_texts_it_stored() {
    let mut rig = Rig::connected().await;
    for n in 0..3 {
        rig.fake.add_bookmark(
            NewBookmark::url(format!("https://example.com/{n}")).content("<p>A text.</p>"),
        );
    }
    let mut held = rig.fake.hold_next(Endpoint::ParseBookmark);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held).await;
    // The two texts that were not held come, and the third does not.
    let (mut seen, mut came) = (Vec::new(), 0);
    while came < 2 {
        let event = within(rig.events.next()).await.expect("an event");
        if matches!(
            event,
            Event::Downloaded {
                came: crate::facade::events::Came::Text,
                ..
            }
        ) {
            came += 1;
        }
        seen.push(event);
    }
    rig.core.sync_now().await.expect("asked");
    seen.extend(rig.cycle().await);
    assert_eq!(ended(&seen).texts, 2, "{seen:?}");
    held.release();
}

#[tokio::test]
async fn a_disconnect_leaves_no_problem_of_the_account_behind() {
    let mut rig = Rig::connected().await;
    rig.fake.script([Step::Fail(ApiError::Unauthorized)]);
    rig.sync().await;
    assert_eq!(rig.core.status().problem, Some(Problem::TokenRefused));
    rig.core.disconnect().await.expect("disconnected");
    assert_eq!(rig.core.status().problem, None);
    rig.quiet().await;
}

fn open_files(of: &std::path::Path) -> usize {
    std::fs::read_dir("/proc/self/fd")
        .expect("the files")
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .filter(|path| path.starts_with(of))
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_file_of_the_library_is_free_when_close_answers_though_a_text_was_being_converted() {
    for round in 0..4 {
        let folder = tempfile::tempdir().expect("a folder");
        let library = Library::open(folder.path().join("library.db"))
            .await
            .expect("open");
        let mut rig = Rig::over(
            library,
            Arc::new(MemorySecretStore::default()),
            Network::Offline,
        )
        .await;
        rig.go_online().await;
        rig.connect().await;
        // A text that takes a while to convert, and cannot be stopped.
        let long = format!(
            "<article>{}</article>",
            "<p>a <b>b</b> c</p>".repeat(60_000)
        );
        for n in 0..6 {
            rig.fake.add_bookmark(
                NewBookmark::url(format!("https://example.com/{n}")).content(long.clone()),
            );
        }
        let mut held = rig.fake.hold_next(Endpoint::ParseBookmark);
        rig.core.sync_now().await.expect("asked");
        arrived(&mut held).await;
        held.release();
        tokio::time::sleep(Duration::from_millis(30)).await;
        within(rig.core.close()).await.expect("closed");
        assert_eq!(
            open_files(folder.path()),
            0,
            "round {round}: the file is still open"
        );
    }
}

// --- What the third review of the engine found -----------------------------------

#[tokio::test]
async fn a_change_does_not_stop_the_downloads_that_just_began_but_a_sync_now_does() {
    let mut rig = Rig::connected().await;
    for n in 0..6 {
        rig.fake.add_bookmark(
            NewBookmark::url(format!("https://example.com/{n}")).content("<p>A text.</p>"),
        );
    }
    let mut held = rig.fake.hold_next(Endpoint::ParseBookmark);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held).await;
    rig.quiet().await;
    // A person who reads keeps a place every few seconds: each asks for a
    // push, and the push has to wait for the downloads to have had their
    // while (thirty seconds, which the tests of `Engine::decide` count).
    rig.queue_a_folder().await;
    rig.core.queued();
    tokio::time::sleep(DEBOUNCE + Duration::from_millis(700)).await;
    let events = rig.quiet().await;
    assert!(
        syncs(&events).is_empty(),
        "the downloads were cut: {events:?}"
    );
    assert!(rig.fake.calls_to(Endpoint::CreateFolder).is_empty());
    assert!(rig.core.is_cycling());
    // A sync that the user asked for does not wait.
    rig.core.sync_now().await.expect("asked");
    until("the change goes up", || {
        !rig.fake.calls_to(Endpoint::CreateFolder).is_empty()
    })
    .await;
    held.release();
    rig.quiet().await;
}

/// The page that a server gives for every address: what the texts of the pages
/// come from.
fn a_page() -> String {
    format!(
        "<html><head><title>T</title></head><body><article><h1>T</h1>{}</article></body></html>",
        "<p>The page that says you must subscribe to go on reading this article.</p>".repeat(12)
    )
}

/// How many texts came from the page of the article and how many from the
/// parse of Instapaper.
async fn sources_of_the_texts<S: SecretStore + 'static>(rig: &Rig<S>) -> (usize, usize) {
    rig.core
        .library()
        .expect("a library")
        .call(|connection| {
            let ids: Vec<crate::library::types::ItemId> = connection
                .prepare("SELECT id FROM items")?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let (mut pages, mut parses) = (0, 0);
            for id in ids {
                if let crate::library::content::Text::Ready(text) =
                    crate::library::content::get(connection, id)?
                {
                    if text.source == crate::library::types::ContentSource::Local {
                        pages += 1;
                    } else {
                        parses += 1;
                    }
                }
            }
            Ok((pages, parses))
        })
        .await
        .expect("the texts")
}

/// Twelve articles of Instapaper whose pages `pages` serves, and the first
/// three parses held: the texts of a first connection are on their way.
async fn texts_on_their_way<S: SecretStore + 'static>(
    rig: &mut Rig<S>,
    pages: &mockito::ServerGuard,
) -> Vec<HeldAnswer> {
    for n in 0..12 {
        rig.fake.add_bookmark(
            NewBookmark::url(format!("{}/{n}", pages.url()))
                .content("<p>The whole text, by Instapaper.</p>"),
        );
    }
    let mut held: Vec<HeldAnswer> = (0..3)
        .map(|_| rig.fake.hold_next(Endpoint::ParseBookmark))
        .collect();
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held[0]).await;
    held
}

/// What `undo` does for the disconnect `undo`: it takes the entry and holds the
/// account's place.
async fn undo_the_disconnect<S: SecretStore + 'static>(
    rig: &Rig<S>,
    undo: crate::facade::undo::UndoId,
) {
    assert!(rig.core.take_undo(Some(undo)).is_some());
    let held = Held {
        articles: None,
        account: Some(rig.core.inner.order.account().await),
        disconnect: Some(undo),
    };
    assert_eq!(
        rig.core.undo_disconnect(&held).await,
        Ok(UndoOutcome::Reverted)
    );
}

/// Waits for every article to have its text.
async fn until_every_text_came<S: SecretStore + 'static>(rig: &Rig<S>) {
    for _ in 0..300 {
        if waiting_for_a_text(rig).await == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} texts never came", waiting_for_a_text(rig).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_disconnect_that_can_be_undone_leaves_the_texts_of_instapaper_to_its_parse() {
    let mut server = mockito::Server::new_async().await;
    let asked = server
        .mock("GET", mockito::Matcher::Any)
        .with_header("content-type", "text/html")
        .with_body(a_page())
        .expect(0)
        .create_async()
        .await;
    // Undone at once, and undone after the cycle that follows the disconnect
    // had all the time it wanted.
    for wait in [0, 2000] {
        let mut rig = Rig::connected().await;
        let held = texts_on_their_way(&mut rig, &server).await;
        let done = rig.core.disconnect().await.expect("disconnected");
        tokio::time::sleep(Duration::from_millis(wait)).await;
        assert!(
            waiting_for_a_text(&rig).await > 0,
            "after {wait} ms the pages came to the articles of Instapaper"
        );
        undo_the_disconnect(&rig, done.undo).await;
        drop(held);
        until_every_text_came(&rig).await;
        assert_eq!(
            sources_of_the_texts(&rig).await,
            (0, 12),
            "undone after {wait} ms"
        );
        rig.core.close().await.expect("closed");
    }
    asked.assert_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_toast_of_a_disconnect_that_ends_brings_the_texts_of_the_pages() {
    let mut server = mockito::Server::new_async().await;
    let _pages = server
        .mock("GET", mockito::Matcher::Any)
        .with_header("content-type", "text/html")
        .with_body(a_page())
        .expect_at_least(1)
        .create_async()
        .await;
    let mut rig = Rig::connected().await;
    let held = texts_on_their_way(&mut rig, &server).await;
    let done = rig.core.disconnect().await.expect("disconnected");
    tokio::time::sleep(Duration::from_millis(600)).await;
    rig.quiet().await;
    assert!(!rig.core.is_cycling());
    assert!(waiting_for_a_text(&rig).await > 0, "it can still be undone");
    // The toast ends: nothing can bring the account back, and the cycle that
    // brings the texts is asked for, with no wait for the next interval.
    rig.core
        .finish_disconnect(done.undo)
        .await
        .expect("finished");
    drop(held);
    until_every_text_came(&rig).await;
    let (pages, parses) = sources_of_the_texts(&rig).await;
    assert!(pages > 0 && pages + parses == 12, "{pages} and {parses}");
    rig.core.close().await.expect("closed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_app_that_closes_with_a_disconnect_to_undo_brings_the_texts_when_it_opens_again() {
    let mut server = mockito::Server::new_async().await;
    let _pages = server
        .mock("GET", mockito::Matcher::Any)
        .with_header("content-type", "text/html")
        .with_body(a_page())
        .expect_at_least(1)
        .create_async()
        .await;
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("library.db");
    let secrets = Arc::new(MemorySecretStore::default());
    let fake = FakeInstapaper::new();
    let library = Library::open(&path).await.expect("a library");
    let mut rig = Rig::over_fake(
        library,
        fake.clone(),
        Arc::clone(&secrets),
        Network::Offline,
    )
    .await;
    rig.go_online().await;
    rig.connect().await;
    let held = texts_on_their_way(&mut rig, &server).await;
    rig.core.disconnect().await.expect("disconnected");
    rig.core.close().await.expect("closed");
    drop(held);
    assert!(rig.stored_token().await.is_none(), "the app quit");
    // The next opening has no undo to wait for: the texts come.
    let library = Library::open(&path).await.expect("a library");
    let rig = Rig::over_fake(library, fake, secrets, Network::Online).await;
    until_every_text_came(&rig).await;
    let (pages, parses) = sources_of_the_texts(&rig).await;
    assert!(pages > 0 && pages + parses == 12, "{pages} and {parses}");
    rig.core.close().await.expect("closed");
}

#[tokio::test]
async fn the_status_says_the_pull_before_the_downloads_of_a_first_connection_are_over() {
    let mut rig = Rig::new().await;
    rig.go_online().await;
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/slow").content("<p>A text.</p>"));
    let mut held = rig.fake.hold_next(Endpoint::ParseBookmark);
    let connection = rig
        .core
        .connect(Secret::new(FakeInstapaper::TOKEN))
        .await
        .expect("connected");
    assert!(matches!(connection, Connection::Connected { .. }));
    arrived(&mut held).await;
    // The text takes its time: the pull is over, and the screen says so.
    let status = rig.core.status();
    assert_eq!(status.activity, Activity::Downloading);
    assert!(
        matches!(
            status.account,
            Account::Connected {
                last_sync: Some(_),
                ..
            }
        ),
        "{:?}",
        status.account
    );
    held.release();
    rig.cycle().await;
}

#[tokio::test]
async fn the_status_says_the_problem_of_a_pull_before_the_downloads_are_over() {
    let mut rig = Rig::connected().await;
    rig.fake
        .add_bookmark(NewBookmark::url("https://example.com/a").content("<p>A text.</p>"));
    rig.sync().await;
    // The text is to come again, and the pull fails.
    rig.core
        .library()
        .expect("a library")
        .call(|connection| Ok(connection.execute("DELETE FROM content", [])?))
        .await
        .expect("no texts");
    rig.fake.script_on(
        Endpoint::SyncBookmarks,
        (0..8).map(|_| {
            Step::Fail(ApiError::Server {
                status: 500,
                retry_after: None,
            })
        }),
    );
    let mut held = rig.fake.hold_next(Endpoint::ParseBookmark);
    rig.core.sync_now().await.expect("asked");
    arrived(&mut held).await;
    assert_eq!(rig.core.status().problem, Some(Problem::ServerFailing));
    held.release();
    rig.cycle().await;
    assert_eq!(rig.core.status().problem, Some(Problem::ServerFailing));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_takes_no_longer_than_its_patience_whatever_waits_for_the_keyring() {
    let patience = Duration::from_secs(1);
    for how in [
        "a connect",
        "a sync now",
        "the token of a disconnect",
        "nothing",
    ] {
        let secrets = Arc::new(Prompting::default());
        let mut rig = match how {
            "a connect" => {
                secrets.after_store.store(true, Ordering::SeqCst);
                let mut rig = Rig::with(Arc::clone(&secrets)).await;
                rig.go_online().await;
                rig
            }
            "the token of a disconnect" => {
                let mut rig = Rig::with(Arc::clone(&secrets)).await;
                rig.go_online().await;
                rig.connect().await;
                rig.core.disconnect().await.expect("disconnected");
                secrets.before_delete.store(true, Ordering::SeqCst);
                rig
            }
            _ => {
                let (library, fake) = connected_library(&*secrets).await;
                secrets.locked.store(true, Ordering::SeqCst);
                let mut rig =
                    Rig::over_fake(library, fake, Arc::clone(&secrets), Network::Offline).await;
                rig.go_online().await;
                secrets.before_read.store(true, Ordering::SeqCst);
                rig
            }
        };
        locked(&rig.core.inner.engine).close_patience = patience;
        let core = rig.core.clone();
        // A command that waits for the keyring holds the library too: the
        // patience is one for what `close` waits for, not one for each.
        let waiting = match how {
            "a connect" => Some(tokio::spawn(async move {
                drop(core.connect(Secret::new(FakeInstapaper::TOKEN)).await);
            })),
            "a sync now" => Some(tokio::spawn(async move {
                drop(core.sync_now().await);
            })),
            _ => None,
        };
        if waiting.is_some() {
            within(secrets.asked.notified()).await;
        }
        let began = std::time::Instant::now();
        within(rig.core.close()).await.expect("closed");
        let took = began.elapsed();
        if how == "nothing" {
            assert!(took < patience / 2, "{how}: {took:?}");
        } else {
            assert!(took >= patience, "{how}: it did not wait: {took:?}");
            assert!(took < patience * 17 / 10, "{how}: {took:?}");
        }
        secrets.go.notify_one();
        if let Some(waiting) = waiting {
            within(waiting).await.expect("no panic");
        }
        drop(rig.quiet().await);
    }
}

#[tokio::test]
async fn a_429_that_asks_for_no_wait_leaves_instapaper_alone_for_a_minute_at_least() {
    let at_least = Duration::from_secs(55);
    for how in ["the pull", "the parse", "the push"] {
        let mut rig = Rig::connected().await;
        match how {
            "the pull" => rig
                .fake
                .script_on(Endpoint::SyncBookmarks, [Step::Fail(too_many(0))]),
            "the parse" => {
                rig.fake
                    .add_bookmark(NewBookmark::url("https://example.com/a"));
                rig.fake
                    .script_on(Endpoint::ParseBookmark, [Step::Fail(too_many(0))]);
            }
            _ => {
                rig.queue_a_folder().await;
                rig.fake
                    .script_on(Endpoint::CreateFolder, [Step::Fail(too_many(0))]);
            }
        }
        let events = rig.sync().await;
        let now = Timestamp::now();
        let Some(Problem::RateLimited { until }) = ended(&events).problem.clone() else {
            panic!("{how}: the 429 is the problem: {events:?}");
        };
        let (retry, full) = {
            let engine = locked(&rig.core.inner.engine);
            let now = tokio::time::Instant::now();
            (
                engine
                    .wants
                    .retry_at
                    .map(|at| at.saturating_duration_since(now)),
                engine
                    .wants
                    .full_at
                    .map(|at| at.saturating_duration_since(now)),
            )
        };
        // The pause is kept, and says until when.
        let until = until.expect("until when");
        assert!(
            until.duration_since(now) >= jiff::SignedDuration::from_secs(55),
            "{how}: {until}"
        );
        let paused = paused_until(&rig).await.expect("a pause is kept");
        assert!(
            paused.duration_since(now) >= jiff::SignedDuration::from_secs(55),
            "{how}"
        );
        // The push and the texts are asked for again when it is over, and so is
        // the pull if it was held back.
        assert!(retry.expect("a retry") >= at_least, "{how}: {retry:?}");
        if how != "the parse" {
            assert!(full.expect("a pull") >= at_least, "{how}: {full:?}");
        }
        // And no cycle starts by itself before.
        tokio::time::sleep(Duration::from_millis(1400)).await;
        assert!(syncs(&rig.quiet().await).is_empty(), "{how}");
    }
}

#[tokio::test]
async fn with_the_interval_manual_a_change_that_waits_is_tried_every_fifteen_minutes_after_the_three_tries(
) {
    let dns = || ApiError::Network(crate::net::RequestFailure::Dns);
    let left = |rig: &Rig| {
        locked(&rig.core.inner.engine)
            .wants
            .full_at
            .map(|at| at.saturating_duration_since(tokio::time::Instant::now()))
    };
    let mut rig = Rig::connected().await;
    rig.core
        .set_sync_interval(SyncInterval::Manual)
        .await
        .expect("a interval");
    rig.queue_a_folder().await;
    rig.fake.fail_all(dns());
    for (try_number, wait) in [60, 300, 900, 900, 900].into_iter().enumerate() {
        rig.sync().await;
        assert_eq!(rig.core.status().waiting, 1);
        let left = left(&rig).expect("a try is asked for");
        let wait = Duration::from_secs(wait);
        assert!(
            left <= wait && left > wait.saturating_sub(Duration::from_secs(10)),
            "after the failure {try_number}: {left:?}"
        );
    }
    // The change goes up in the end, and nothing is asked for.
    rig.fake.clear_failures();
    rig.sync().await;
    assert_eq!(rig.core.status().waiting, 0);
    assert_eq!(left(&rig), None);
    // With nothing waiting, the tries stop after the third.
    let mut rig = Rig::connected().await;
    rig.core
        .set_sync_interval(SyncInterval::Manual)
        .await
        .expect("a interval");
    rig.fake.fail_all(dns());
    for _ in 0..4 {
        rig.sync().await;
    }
    assert_eq!(rig.core.status().waiting, 0);
    assert_eq!(left(&rig), None, "the interval is what is left");
}

#[tokio::test]
async fn the_last_push_of_a_disconnect_waits_for_the_cycle_that_still_holds_the_gate() {
    let rig = Rig::connected().await;
    rig.queue_a_folder().await;
    // A cycle that the network stopped is still winding down, with its turn.
    let turn = rig.core.inner.gates.cycle().await;
    let disconnect = rig.core.disconnect();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(
        rig.fake.calls_to(Endpoint::CreateFolder).is_empty(),
        "the push went up beside the cycle"
    );
    drop(turn);
    let done = within(disconnect).await.expect("disconnected");
    assert_eq!(done.waiting, 0);
    assert_eq!(rig.fake.calls_to(Endpoint::CreateFolder).len(), 1);
}

/// A change of the person, made by the door, and the call that takes it.
async fn change(rig: &Rig, item: ItemId, kind: &str) -> (UndoId, HeldAnswer) {
    let core = &rig.core;
    let (undo, endpoint) = match kind {
        "move" => (
            core.move_to(item, crate::facade::input::Destination::Archive)
                .await,
            Endpoint::MoveBookmark,
        ),
        "like" => (core.set_liked(item, true).await, Endpoint::LikeBookmark),
        _ => (
            core.add_tag(item, Name::new("Rust").expect("a name")).await,
            Endpoint::TagBookmark,
        ),
    };
    (
        undo.expect("changed").expect("an entry"),
        rig.fake.hold_next(endpoint),
    )
}

#[tokio::test]
async fn a_change_undone_while_its_request_is_in_the_air_stays_undone_however_the_push_ends() {
    for kind in ["move", "like", "tag"] {
        for by_the_network in [false, true] {
            let mut rig = Rig::new().await;
            rig.go_online().await;
            let id = rig
                .fake
                .add_bookmark(NewBookmark::url("https://example.com/one"));
            rig.connect().await;
            let library = rig.core.library().expect("a library");
            let item = library
                .call(move |c| Ok(items::find_by_remote_id(c, id)?.expect("it came").id))
                .await
                .expect("read");
            let (undo, mut held) = change(&rig, item, kind).await;
            if by_the_network {
                // The push is cut with the request in the air, and then the undo.
                rig.core.sync_now().await.expect("asked");
                arrived(&mut held).await;
                rig.core.set_network(Network::Offline);
                rig.cycle().await;
                within(rig.core.undo(undo)).await.expect("undone");
                drop(held);
                rig.go_online().await;
            } else {
                // Ctrl+Z right after a disconnect: the change, in its last push.
                let disconnect = rig.core.disconnect();
                arrived(&mut held).await;
                within(rig.core.undo(undo)).await.expect("undone");
                held.release();
                let gone = within(disconnect).await.expect("disconnected");
                within(rig.core.undo(gone.undo)).await.expect("back");
                rig.cycle().await;
            }
            rig.sync().await;
            let there = rig.fake.bookmark(id).expect("it is there");
            let here = library
                .call(move |c| Ok((items::get(c, item)?, tags::of_item(c, item)?.len())))
                .await
                .expect("read");
            assert_eq!(
                (there.archived, there.liked, there.tags.len()),
                (false, false, 0),
                "{kind}, the network {by_the_network}"
            );
            assert_eq!(
                (here.0.archived, here.0.liked, here.1),
                (false, false, 0),
                "{kind}, the network {by_the_network}"
            );
        }
    }
}

// --- Whole days, at random -------------------------------------------------------

/// Dice that roll the same for the same seed: a day that fails can be played
/// again.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }
}

type DayCore = TestCore<MemorySecretStore>;

/// What an article ended as, or was meant to end as: archived and liked.
type Marks = BTreeMap<i64, (bool, bool)>;

/// One day of a person with a phone, from the dice of a seed: changes on both
/// sides, the network that comes and goes, Instapaper that fails, answers that
/// are late or lost, the account that is connected, disconnected and cut, the
/// switch, the clock that jumps and the app that closes and opens again.
///
/// However it went, in the evening the two sides are the same and nothing that
/// was done is lost; every cycle that began ended, in order; a close leaves the
/// file free and no call behind; and nothing starts by itself with nothing to
/// do.
struct Day {
    seed: u64,
    dice: Dice,
    folder: tempfile::TempDir,
    images: tempfile::TempDir,
    secrets: Arc<MemorySecretStore>,
    fake: FakeInstapaper,
    /// The seconds that the clock of the core is ahead of the real one.
    offset: Arc<AtomicI64>,
    /// The articles of Instapaper: the person's are the even ones, the phone's
    /// the odd.
    ids: Vec<BookmarkId>,
    /// What each core saw of its cycles: `true` for a beginning, `false` for
    /// an end.
    trail: Arc<StdMutex<Vec<Vec<bool>>>>,
    /// What each article was meant to end as.
    meant: Marks,
    doing: Vec<tokio::task::JoinHandle<()>>,
    log: Vec<String>,
    core: DayCore,
    reader: Option<tokio::task::JoinHandle<()>>,
}

impl Day {
    async fn begin(seed: u64) -> Self {
        let fake = FakeInstapaper::new();
        fake.set_now(Timestamp::now());
        let ids: Vec<BookmarkId> = (0..8)
            .map(|n| {
                fake.add_bookmark(
                    NewBookmark::url(format!("https://example.com/{n}")).content("<p>A text.</p>"),
                )
            })
            .collect();
        let meant = ids.iter().map(|id| (id.0, (false, false))).collect();
        let (folder, images) = (
            tempfile::tempdir().expect("a folder"),
            tempfile::tempdir().expect("a folder"),
        );
        let secrets = Arc::new(MemorySecretStore::default());
        let offset = Arc::new(AtomicI64::new(0));
        let core = Self::opened(&folder, &images, &fake, &secrets, &offset).await;
        let mut day = Self {
            seed,
            dice: Dice(seed * 48_271),
            folder,
            images,
            secrets,
            fake,
            offset,
            ids,
            trail: Arc::new(StdMutex::new(Vec::new())),
            meant,
            doing: Vec::new(),
            log: Vec::new(),
            core,
            reader: None,
        };
        day.reader = Some(day.follow());
        within(day.core.connect(Secret::new(FakeInstapaper::TOKEN)))
            .await
            .expect("connected");
        settled(&day.core, "the first cycle").await;
        day
    }

    /// A core on the library file of the day, with a clock that the day moves.
    async fn opened(
        folder: &tempfile::TempDir,
        images: &tempfile::TempDir,
        fake: &FakeInstapaper,
        secrets: &Arc<MemorySecretStore>,
        offset: &Arc<AtomicI64>,
    ) -> DayCore {
        let ahead = Arc::clone(offset);
        Core::from_library(
            Library::open(folder.path().join("library.db"))
                .await
                .expect("open"),
            Paths::in_memory(images.path()),
            Handle::current(),
            fake.connector(),
            Arc::clone(secrets),
            Arc::new(move || {
                Timestamp::now()
                    .checked_add(jiff::SignedDuration::from_secs(
                        ahead.load(Ordering::SeqCst),
                    ))
                    .expect("a time")
            }),
            Network::Online,
        )
        .await
        .expect("a core")
    }

    /// Keeps what the core says of its cycles.
    fn follow(&self) -> tokio::task::JoinHandle<()> {
        let mut events = self.core.subscribe();
        let into = Arc::clone(&self.trail);
        tokio::spawn(async move {
            let mut cycles = Vec::new();
            while let Some(event) = events.next().await {
                if let Event::Sync(sync) = event {
                    cycles.push(matches!(sync, SyncEvent::Started));
                }
            }
            into.lock().expect("the trail").push(cycles);
        })
    }

    /// Instapaper that is late, or fails, for the calls that come next.
    fn goes_wrong(&mut self) {
        for endpoint in [
            Endpoint::SyncBookmarks,
            Endpoint::MoveBookmark,
            Endpoint::LikeBookmark,
            Endpoint::ParseBookmark,
        ] {
            match self.dice.roll(14) {
                0 => {
                    let held = self.fake.hold_next(endpoint);
                    let late = self.dice.roll(20);
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(late)).await;
                        held.release();
                    });
                }
                1 => {
                    let error = match self.dice.roll(5) {
                        0 => ApiError::RateLimited {
                            retry_after: Some(Duration::from_secs(self.dice.roll(400))),
                        },
                        1 => ApiError::Network(crate::net::RequestFailure::Dns),
                        2 => ApiError::Unauthorized,
                        _ => ApiError::Server {
                            status: 503,
                            retry_after: None,
                        },
                    };
                    self.log.push(format!("{endpoint:?} fails {error:?}"));
                    let step = if self.dice.roll(3) == 0 && error != ApiError::Unauthorized {
                        Step::LoseAnswer(error)
                    } else {
                        Step::Fail(error)
                    };
                    self.fake.script_on(endpoint, [step]);
                }
                _ => {}
            }
        }
    }

    /// The person archives or likes one of their articles.
    async fn the_person_changes(&mut self) {
        let id = self.ids[usize::try_from(self.dice.roll(4) * 2).expect("small")];
        let (archive, like) = (self.dice.roll(2) == 0, self.dice.roll(2) == 0);
        let clock = Arc::clone(&self.core.inner.clock);
        let done = self
            .core
            .library()
            .expect("open")
            .call(move |connection| {
                let transaction = connection.transaction()?;
                let Some(item) = items::find_by_remote_id(&transaction, id)? else {
                    return Ok(false);
                };
                let to = if archive {
                    Destination::Archive
                } else {
                    Destination::Inbox
                };
                outbox::move_item(&transaction, item.id, to, clock())?;
                outbox::like(&transaction, item.id, like, clock())?;
                transaction.commit()?;
                Ok(true)
            })
            .await
            .expect("a change");
        self.core.queued();
        if done {
            self.meant.insert(id.0, (archive, like));
            self.log
                .push(format!("{id:?} archive {archive} like {like}"));
        }
    }

    /// The phone archives or likes one of its articles.
    async fn the_phone_changes(&mut self) {
        let id = self.ids[usize::try_from(self.dice.roll(4) * 2 + 1).expect("small")];
        let (archive, like) = (self.dice.roll(2) == 0, self.dice.roll(2) == 0);
        let phone = self.fake.other_app();
        let to = if archive {
            MoveTarget::Archive
        } else {
            MoveTarget::Home
        };
        phone.move_bookmark(id, to).await.expect("moved");
        if like {
            phone.like_bookmark(id).await.expect("liked");
        } else {
            phone.unlike_bookmark(id).await.expect("unliked");
        }
        self.meant.insert(id.0, (archive, like));
    }

    /// A command of the account, called and not waited for.
    fn asks(&mut self, what: u64) {
        let core = self.core.clone();
        match what {
            8 | 9 => self
                .doing
                .push(tokio::spawn(async move { drop(core.sync_now().await) })),
            10 => {
                let cut = self.dice.roll(2) == 0;
                let patience = self.dice.roll(5);
                self.log.push(format!("connect, cut {cut}"));
                self.doing.push(tokio::spawn(async move {
                    let attempt = core.connect(Secret::new(FakeInstapaper::TOKEN));
                    if cut {
                        drop(timeout(Duration::from_millis(patience), attempt).await);
                    } else {
                        drop(attempt.await);
                    }
                }));
            }
            11 => {
                self.log.push("disconnect".to_owned());
                self.doing
                    .push(tokio::spawn(async move { drop(core.disconnect().await) }));
            }
            _ => {
                let on = self.dice.roll(3) > 0;
                self.log.push(format!("switch {on}"));
                self.doing
                    .push(tokio::spawn(async move { drop(core.set_sync(on).await) }));
            }
        }
    }

    /// The app closes, and opens again, with the library as it was left.
    async fn the_app_closes(&mut self) {
        self.log.push("close".to_owned());
        within(self.core.close()).await.expect("closed");
        for task in self.doing.drain(..) {
            within(task).await.expect("no panic");
        }
        assert_eq!(
            open_files(self.folder.path()),
            0,
            "day {}: the file is open after a close: {:?}",
            self.seed,
            self.log
        );
        let calls = self.fake.calls().len();
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert_eq!(
            self.fake.calls().len(),
            calls,
            "day {}: calls after a close: {:?}",
            self.seed,
            self.log
        );
        within(self.reader.take().expect("a reader"))
            .await
            .expect("read");
        self.core = Self::opened(
            &self.folder,
            &self.images,
            &self.fake,
            &self.secrets,
            &self.offset,
        )
        .await;
        self.reader = Some(self.follow());
    }

    /// Something happens: the person, the phone, the network, the account, the
    /// clock or the app.
    async fn something_happens(&mut self) {
        let what = self.dice.roll(16);
        match what {
            0..=4 => self.the_person_changes().await,
            5 | 6 => self.the_phone_changes().await,
            7 => {
                self.core.set_network(Network::Offline);
                tokio::time::sleep(Duration::from_millis(self.dice.roll(4))).await;
                self.core.set_network(Network::Online);
                self.log.push("flap".to_owned());
            }
            8..=12 => self.asks(what),
            13 => {
                let seconds = i64::try_from(self.dice.roll(3)).expect("small") * 600 + 60;
                self.offset.fetch_add(seconds, Ordering::SeqCst);
                self.fake
                    .advance(Duration::from_secs(seconds.unsigned_abs()));
                self.core.want_full();
            }
            _ => self.the_app_closes().await,
        }
        tokio::time::sleep(Duration::from_millis(self.dice.roll(8))).await;
    }

    /// The evening: the network is good, the account connected, and the clock
    /// goes on until every wait is over.
    async fn the_evening(&mut self) {
        for task in self.doing.drain(..) {
            within(task).await.expect("no panic");
        }
        self.fake.clear_failures();
        self.core.set_network(Network::Online);
        let connection = within(self.core.connect(Secret::new(FakeInstapaper::TOKEN)))
            .await
            .expect("connected");
        assert!(matches!(connection, Connection::Connected { .. }));
        within(self.core.set_sync(true)).await.expect("on");
        for _ in 0..5 {
            self.offset.fetch_add(9 * 3600, Ordering::SeqCst);
            self.fake.advance(Duration::from_hours(9));
            self.core.want_full();
            settled(&self.core, "a cycle of the evening").await;
        }
    }

    /// What the library and what Instapaper say of each article.
    async fn both_sides(&self) -> (Marks, Marks) {
        let here: Marks = self
            .core
            .library()
            .expect("open")
            .call(|connection| {
                let mut all = BTreeMap::new();
                let mut statement = connection.prepare(
                    "SELECT remote_id, archived, liked FROM items WHERE remote_id IS NOT NULL",
                )?;
                let rows =
                    statement.query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?;
                for row in rows {
                    let (id, marks) = row?;
                    all.insert(id, marks);
                }
                Ok(all)
            })
            .await
            .expect("read");
        let there: Marks = self
            .fake
            .bookmarks()
            .into_iter()
            .map(|bookmark| (bookmark.id.0, (bookmark.archived, bookmark.liked)))
            .collect();
        (here, there)
    }

    /// The day is over: what it left is what it was meant to.
    async fn ends(mut self) {
        let (here, there) = self.both_sides().await;
        assert_eq!(
            (self.core.status().waiting, &here),
            (0, &there),
            "day {}: the two sides differ: {:?}",
            self.seed,
            self.log
        );
        assert_eq!(
            there, self.meant,
            "day {}: something was lost: {:?}",
            self.seed, self.log
        );
        // Nothing starts by itself when there is nothing to do.
        let started = locked(&self.core.inner.engine).started;
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(
            locked(&self.core.inner.engine).started,
            started,
            "day {}: a cycle began alone",
            self.seed
        );
        within(self.core.close()).await.expect("closed");
        within(self.reader.take().expect("a reader"))
            .await
            .expect("read");
        for cycles in self.trail.lock().expect("the trail").iter() {
            // A core that opens online begins a cycle before anyone follows
            // it: the end of that one is the first thing seen.
            let cycles = cycles.strip_prefix(&[false]).unwrap_or(cycles);
            assert!(
                cycles.chunks(2).all(|pair| pair == [true, false]),
                "day {}: the cycles did not begin and end in turns: {cycles:?}",
                self.seed
            );
        }
    }
}

/// Waits until nothing is asked for and nothing runs.
async fn settled(core: &DayCore, what: &str) {
    until(what, || {
        let engine = locked(&core.inner.engine);
        engine.scheduler.is_some()
            && !engine.wants.full
            && engine.cycle.is_none()
            && engine.paused == 0
    })
    .await;
}

async fn a_day_at_random(seed: u64) {
    let mut day = Day::begin(seed).await;
    for _ in 0..45 {
        day.goes_wrong();
        day.something_happens().await;
    }
    day.the_evening().await;
    day.ends().await;
}

/// A few days that always run, with seeds that stay the same, so that the same
/// days are played again: the dice are fixed, and the order of what happens
/// between two ticks of the clock is not, so a day that fails says its seed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn days_at_random_end_with_the_two_sides_the_same() {
    for seed in [1, 2, 3, 4, 5, 6] {
        a_day_at_random(seed).await;
    }
}

/// The long run, for the day that the change of an engine asks for it:
///
/// ```text
/// make test TEST_ARGS='-p lectern-core --lib days_at_random_long_run -- --ignored'
/// ```
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "about three minutes: run it by hand after a change of the engine"]
async fn days_at_random_long_run() {
    for seed in 1..=200 {
        a_day_at_random(seed).await;
    }
}
