// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The commands of the account: `connect`, `replace_account`, `disconnect`,
//! `finish_disconnect`, `set_sync`, `set_sync_interval` and `sync_now`, the
//! undo of a disconnect, and what they share: the repair of the state of the
//! account ([`Core::repair`]).
//!
//! Each takes its place in the account's queue **in the method**
//! (`order.account()`), raises the pause there too (`core.pause()`), and
//! counts itself in with `core.alive()`. Then, in its task, it stops the cycle
//! that runs before it changes anything.
//!
//! # One repair
//!
//! `open`, a `connect` or a `replace_account` that was dropped, the undo of a
//! disconnect and the `sync_now` that finds the keyring unreadable all end in
//! the same function: [`Core::repair`] asks the account's `open`, builds or
//! removes the client, sets the state of the token, and, when the library now
//! belongs to another account than the one the screens were built for, takes
//! the old account's Undo list and images away and sends `Reload`.
//!
//! A `connect` that is dropped while the account's call runs may still end
//! connected, and the keyring may hold a token that nobody uses. The attempt's
//! [`Holding`] hands what it holds (the account's place, the pause, the count
//! of commands in flight) to a task that repairs, so that the next account
//! command always finds a state that is whole.

use std::future::Future;
use tokio::sync::OwnedMutexGuard;
use tokio::time::timeout;

use super::account::{Connection, Disconnected, Question, Unsynced};
use super::app::{locked, Core};
use super::events::Event;
use super::locks::Alive;
use super::order::Held;
use super::scheduler::{cycle, Paused};
use super::session::Client;
use super::state::{Account, Network, Token};
use super::task::{Attempt, Task};
use super::undo::{Step, UndoId, UndoKind, UndoOutcome};
use super::FacadeError;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::connection::Library;
use crate::library::items;
use crate::library::settings::{SyncInterval, INSTAPAPER_SYNC, SYNC_INTERVAL};
use crate::secrets::{Secret, SecretError, SecretStore};
use crate::sync::account::{self, Access, OtherAccount, Outcome};
use crate::sync::SyncError;

/// What an attempt to connect is for.
enum Attempted {
    Connect(Secret),
    Replace(OtherAccount),
}

/// What an attempt holds while it runs. If it is dropped before it ends, a
/// task repairs the state of the account and only then lets go of it all.
struct Holding<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    core: Core<C, S>,
    parts: Option<(Alive, Paused, OwnedMutexGuard<()>)>,
    armed: bool,
}

impl<C, S> Holding<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    fn new(core: Core<C, S>, alive: Alive, paused: Paused, place: OwnedMutexGuard<()>) -> Self {
        Self {
            core,
            parts: Some((alive, paused, place)),
            armed: true,
        }
    }

    /// The attempt ended, and left the state as it should be.
    fn done(&mut self) {
        self.armed = false;
    }
}

impl<C, S> Drop for Holding<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let Some(parts) = self.parts.take() else {
            return;
        };
        let core = self.core.clone();
        drop(self.core.inner.runtime.spawn(async move {
            // Whatever it says, the keyring and the library have now what
            // they have: the state is made to match, and then let go. A
            // connection that came to be after all has its cycle to run, which
            // the attempt that was dropped did not ask for.
            let _ = core.repair().await;
            if locked(&core.inner.session).client().is_some() {
                core.want_full();
            }
            drop(parts);
        }));
    }
}

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn connect(&self, token: Secret) -> Attempt<Connection> {
        self.attempt(Attempted::Connect(token))
    }

    pub(super) fn replace_account(&self, question: Question) -> Attempt<Connection> {
        self.attempt(Attempted::Replace(question.into_account()))
    }

    fn attempt(&self, what: Attempted) -> Attempt<Connection> {
        let alive = match self.alive() {
            Ok(alive) => alive,
            Err(error) => return Attempt::ready(Err(error)),
        };
        let paused = self.pause();
        let turn = self.inner.order.account();
        let core = self.clone();
        Attempt::spawn(&self.inner.runtime, async move {
            let place = turn.await;
            let mut holding = Holding::new(core.clone(), alive, paused, place);
            let answer = core.attempting(what).await;
            holding.done();
            answer
        })
    }

    /// `connect` and `replace_account`, under the account's place.
    async fn attempting(&self, what: Attempted) -> Result<Connection, FacadeError> {
        if locked(&self.inner.session).network() == Network::Offline {
            return Err(FacadeError::Offline);
        }
        self.stop_cycle().await;
        let library = self.library()?;
        // A disconnect that could still be undone ends with this connection,
        // whatever comes of it, and so does its toast.
        let pending = locked(&self.inner.undo).disconnect();
        if let Some(id) = pending {
            self.forget_undo(id);
        }
        let (secrets, connector) = (&*self.inner.secrets, &self.inner.connector);
        let (replacing, outcome) = match what {
            Attempted::Connect(token) => (
                false,
                account::connect(&library, secrets, connector, token).await,
            ),
            Attempted::Replace(other) => (
                true,
                account::replace_account(&library, secrets, connector, &other).await,
            ),
        };
        match outcome {
            Ok(Outcome::Connected(api)) => {
                let unsynced = self.connected(&library, api, replacing).await?;
                Ok(Connection::Connected { unsynced })
            }
            Ok(Outcome::OtherAccount(other)) => {
                // The account's own call asks for it: the keyring may have
                // changed meanwhile.
                let _ = self.repair().await;
                Ok(Connection::OtherAccount(Question::from(other)))
            }
            Err(error) => {
                // These two may have left a token that nobody will use.
                if matches!(error, SyncError::Secret(_) | SyncError::Library(_)) {
                    let _ = self.repair().await;
                }
                Err(error.into())
            }
        }
    }

    /// The account is connected, with the switch on, and the client is built:
    /// the state follows, and a cycle is asked for.
    async fn connected(
        &self,
        library: &Library,
        api: C::Api,
        replacing: bool,
    ) -> Result<Option<Unsynced>, FacadeError> {
        let account = library
            .call(|connection| account::connected(connection))
            .await?
            .ok_or(FacadeError::NotConnected)?;
        locked(&self.inner.session).install(api, account);
        // Another account's articles are on the screens, whether the user was
        // asked about it or the account had nothing to lose: what could be
        // undone, and the images they cited, go with them.
        let changed = self.note_owner(library).await?;
        if replacing || changed {
            self.forget_old_account().await;
        }
        let unsynced = library.call(|connection| items::unsent(connection)).await?;
        self.update_status(|status| status.problem = None);
        self.refresh_account().await;
        self.want_full();
        Ok(Unsynced::of(unsynced))
    }

    /// Makes the state match what the library and the keyring have, and says
    /// so: the one repair of the module. It waits for the keyring, which may
    /// wait for the user, so it runs under the account's place.
    ///
    /// Fails with what the keyring or the library said, after the state was
    /// made to match as far as it could be: a keyring that cannot be read
    /// leaves the client that was there, and with none, `Token::Unreadable`.
    pub(super) async fn repair(&self) -> Result<(), FacadeError> {
        let library = self.library()?;
        let opened = account::open(&library, &*self.inner.secrets).await;
        match opened {
            Ok(access) => self.apply(&library, access).await?,
            Err(SyncError::Secret(error)) => {
                self.keyring_failed(error);
                self.refresh_account().await;
                return Err(error.into());
            }
            Err(error) => return Err(error.into()),
        }
        if self.note_owner(&library).await? {
            self.forget_old_account().await;
        }
        self.refresh_account().await;
        self.inner.wake.notify_one();
        Ok(())
    }

    /// The keyring could not be read: a client that was there stays (the token
    /// is the same, and the keyring says nothing new), and with none, the token
    /// is unreadable.
    fn keyring_failed(&self, error: SecretError) {
        let mut session = locked(&self.inner.session);
        if session.client().is_none() {
            session.unreadable(error);
        }
    }

    /// Builds or removes the client for what `account::open` answered.
    async fn apply(&self, library: &Library, access: Access) -> Result<(), FacadeError> {
        match access {
            Access::NoAccount => locked(&self.inner.session).remove(Token::Working),
            // As after a 401: the changes wait for a new token.
            Access::TokenMissing => locked(&self.inner.session).remove(Token::Refused),
            Access::Token(secret) => {
                let account = library
                    .call(|connection| account::connected(connection))
                    .await?;
                match (self.inner.connector.connect(secret), account) {
                    (Ok(api), Some(account)) => {
                        locked(&self.inner.session).install(api, account);
                    }
                    (Ok(_), None) => locked(&self.inner.session).remove(Token::Working),
                    // A token that no client can be set up with is one that
                    // cannot be used.
                    (Err(_), _) => locked(&self.inner.session).remove(Token::Refused),
                }
            }
        }
        Ok(())
    }

    /// Looks at which account the articles of the library belong to, and says
    /// whether it is another than the one the screens were built for.
    async fn note_owner(&self, library: &Library) -> Result<bool, FacadeError> {
        let owner = library
            .call(|connection| account::account(connection))
            .await?;
        Ok(locked(&self.inner.session).set_owner(owner))
    }

    /// The articles on the screens are another account's: the Undo list, which
    /// is of them, goes, the images they cited are cleaned, and the screens
    /// read it all again.
    async fn forget_old_account(&self) {
        self.clear_undo();
        let prefetcher = locked(&self.inner.heavy)
            .as_ref()
            .map(|heavy| heavy.prefetcher.clone());
        if let Some(prefetcher) = prefetcher {
            // The cycle is stopped and the list of Undo is empty: the two
            // conditions of the cleaning. Nothing is stored meanwhile.
            let _cleaning = self.inner.gates.images_write().await;
            if let Err(error) = prefetcher.clean_cache().await {
                tracing::warn!(%error, "the cache of images could not be cleaned");
            }
        }
        self.publish(Event::Reload);
    }

    /// The account of the status, from the library (the time of the last sync
    /// is `sync_state.pulled_at`, which every whole pull writes), with the token
    /// as the session says it.
    pub(super) async fn refresh_account(&self) {
        let Ok(library) = self.library() else {
            return;
        };
        let read = library
            .call(|connection| Ok((account::status(connection)?, account::waiting(connection)?)))
            .await;
        let Ok((status, waiting)) = read else {
            return;
        };
        let token = locked(&self.inner.session).token();
        let account = match Account::from_library(status) {
            Account::Connected {
                username,
                sync,
                last_sync,
                ..
            } => Account::Connected {
                username,
                sync,
                last_sync,
                token,
            },
            other => other,
        };
        self.update_status(|status| {
            status.account = account;
            status.waiting = waiting;
        });
    }

    // --- disconnect ---------------------------------------------------------

    pub(super) fn disconnect(&self) -> Task<Disconnected> {
        let alive = match self.alive() {
            Ok(alive) => alive,
            Err(error) => return Task::ready(Err(error)),
        };
        let paused = self.pause();
        let turn = self.inner.order.account();
        let core = self.clone();
        Task::spawn(&self.inner.runtime, async move {
            let _held = (alive, paused, turn.await);
            core.disconnecting().await
        })
    }

    async fn disconnecting(&self) -> Result<Disconnected, FacadeError> {
        self.stop_cycle().await;
        let library = self.library()?;
        let client = locked(&self.inner.session).client();
        let working = locked(&self.inner.session).token() == Token::Working;
        let online = locked(&self.inner.session).network() == Network::Online;
        let syncing = library
            .call(|connection| account::is_syncing(connection))
            .await?;
        if let (Some(client), true, true, true) = (client, working, online, syncing) {
            self.last_push(client).await;
        }
        account::disconnect(&library).await?;
        let undo = self.push_undo(UndoKind::Disconnect, Step::Disconnect);
        locked(&self.inner.session).remove(Token::Working);
        // What the account's cycles found goes with it: a refused token, a
        // pause of the requests.
        self.update_status(|status| status.problem = None);
        self.refresh_account().await;
        let waiting = library
            .call(|connection| account::waiting(connection))
            .await?;
        Ok(Disconnected { undo, waiting })
    }

    /// What waits goes up once more, for as long as [`PUSH_LIMIT`] allows. A
    /// push that is dropped is safe, and what did not go waits for the same
    /// account. `close` cuts it: it is one of the tasks it aborts.
    async fn last_push(&self, client: Client<C::Api>) {
        let core = self.clone();
        let Ok(library) = self.library() else {
            return;
        };
        let mut push = self.inner.runtime.spawn(async move {
            let _turn = core.inner.gates.cycle().await;
            cycle::push(&core, &library, &client).await
        });
        self.track(push.abort_handle());
        let limit = locked(&self.inner.engine).push_limit;
        if timeout(limit, &mut push).await.is_err() {
            push.abort();
            let _ = push.await;
        }
    }

    pub(super) fn finish_disconnect(&self, undo: UndoId) -> Task<()> {
        let alive = match self.alive() {
            Ok(alive) => alive,
            Err(error) => return Task::ready(Err(error)),
        };
        let turn = self.inner.order.account();
        let core = self.clone();
        Task::spawn(&self.inner.runtime, async move {
            let _held = (alive, turn.await);
            // Only the toast of the disconnect that stands now: after an Undo
            // the entry is gone, and the late close of an old toast is no
            // business of a second disconnect.
            if locked(&core.inner.undo).disconnect() != Some(undo) {
                return Ok(());
            }
            core.forget_undo(undo);
            // Until now the articles of Instapaper kept waiting for the parse
            // that an undo would bring back: their pages come now.
            core.want_full();
            let library = core.library()?;
            account::discard_token(&library, &*core.inner.secrets).await?;
            Ok(())
        })
    }

    // --- The switch and the interval ----------------------------------------

    pub(super) fn set_sync(&self, on: bool) -> Task<Option<Unsynced>> {
        let alive = match self.alive() {
            Ok(alive) => alive,
            Err(error) => return Task::ready(Err(error)),
        };
        let paused = self.pause();
        let turn = self.inner.order.account();
        let core = self.clone();
        Task::spawn(&self.inner.runtime, async move {
            let _held = (alive, paused, turn.await);
            core.stop_cycle().await;
            let library = core.library()?;
            account::set_sync(&library, on).await?;
            let unsynced = if on {
                let unsent = library.call(|connection| items::unsent(connection)).await?;
                core.want_full();
                Unsynced::of(unsent)
            } else {
                None
            };
            core.refresh_account().await;
            Ok(unsynced)
        })
    }

    pub(super) fn set_sync_interval(&self, interval: SyncInterval) -> Task<()> {
        let alive = match self.alive() {
            Ok(alive) => alive,
            Err(error) => return Task::ready(Err(error)),
        };
        // A setting is a change to the library: in the order of the calls.
        let turn = self.inner.order.articles();
        let core = self.clone();
        Task::spawn(&self.inner.runtime, async move {
            let _held = (alive, turn.await);
            let library = core.library()?;
            library
                .call(move |connection| SYNC_INTERVAL.write(connection, &interval))
                .await?;
            locked(&core.inner.engine).interval = interval;
            core.publish(Event::Settings);
            core.inner.wake.notify_one();
            Ok(())
        })
    }

    // --- Sync now -----------------------------------------------------------

    pub(super) fn sync_now(&self) -> Task<()> {
        let alive = match self.alive() {
            Ok(alive) => alive,
            Err(error) => return Task::ready(Err(error)),
        };
        let turn = self.inner.order.account();
        let core = self.clone();
        Task::spawn(&self.inner.runtime, async move {
            let _held = (alive, turn.await);
            core.syncing_now().await
        })
    }

    /// In the order the door says: offline before anything, then no account,
    /// the switch off, and what the token says.
    async fn syncing_now(&self) -> Result<(), FacadeError> {
        if locked(&self.inner.session).network() == Network::Offline {
            return Err(FacadeError::Offline);
        }
        let library = self.library()?;
        let (connected, sync) = library
            .call(|connection| {
                Ok((
                    account::connected(connection)?,
                    INSTAPAPER_SYNC.read(connection)?,
                ))
            })
            .await?;
        if connected.is_none() {
            return Err(FacadeError::NotConnected);
        }
        if !sync {
            return Err(FacadeError::SyncOff);
        }
        let mut token = locked(&self.inner.session).token();
        if matches!(token, Token::Unreadable(_)) {
            // The keyring may be unlocked by now: read it again.
            self.repair().await?;
            token = locked(&self.inner.session).token();
        }
        match token {
            Token::Refused => Err(FacadeError::InvalidToken),
            Token::Unreadable(error) => Err(error.into()),
            Token::Checking | Token::Working => {
                self.want_full_unless_pulling();
                Ok(())
            }
        }
    }

    // --- The undo of a disconnect -------------------------------------------

    /// Undoes the disconnect of the account (`account::undo_disconnect`, which
    /// reads the token back), builds the client, puts the switch where it was,
    /// and wakes the scheduler. `held` is what `order::undo_turns` gave: it
    /// holds the account's place, which this needs and which only the undo of
    /// a disconnect takes.
    ///
    /// A keyring that cannot be read leaves the account connected all the
    /// same, as `account::undo_disconnect` says, with `Token::Unreadable`: the
    /// error is the answer, the entry goes back, and the undo tried again
    /// reads the keyring again.
    #[doc(hidden)]
    pub fn undo_disconnect(
        &self,
        held: &Held,
    ) -> impl Future<Output = Result<UndoOutcome, FacadeError>> + Send {
        // The pause is raised in the call, as the other account commands do.
        let paused = self.pause();
        let core = self.clone();
        let has_place = held.account.is_some();
        async move {
            let _paused = paused;
            if !has_place {
                tracing::error!("the undo of a disconnect without the account's place");
                return Err(FacadeError::NotConnected);
            }
            core.undoing_disconnect().await
        }
    }

    async fn undoing_disconnect(&self) -> Result<UndoOutcome, FacadeError> {
        self.stop_cycle().await;
        let library = self.library()?;
        match account::undo_disconnect(&library, &*self.inner.secrets).await {
            Ok(access) => {
                self.apply(&library, access).await?;
                self.refresh_account().await;
                self.want_full();
                Ok(UndoOutcome::Reverted)
            }
            Err(SyncError::Secret(error)) => {
                self.keyring_failed(error);
                self.refresh_account().await;
                Err(error.into())
            }
            Err(error) => Err(error.into()),
        }
    }
}
