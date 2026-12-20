// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Starting and closing the core.
//!
//! # Starting
//!
//! [`start`] runs inside `Core::from_library`, after the first status is
//! built, and does two things before the core is handed over:
//!
//! 1. builds the parts that block (the HTTP clients, which read the system's
//!    certificates) on a blocking thread, and keeps them in `inner.heavy`;
//! 2. takes the account's place in the queue, **in the call**, so that a
//!    command of the account called right after waits for the startup, and
//!    spawns the startup task.
//!
//! The startup task, holding the account's place: cleans the cache of images
//! under the images gate (the one moment when the list of Undo is empty and
//! no cycle has begun), lets the gate go, reads the sync interval, makes the
//! state match the keyring ([`Core::repair`], which may wait for the user to
//! unlock it, however long: only the account's commands wait behind it), and
//! starts the scheduler with a full cycle asked for. If it is aborted by
//! `close` at the keyring, the next opening finds the account as it was and
//! repairs it again.
//!
//! # Closing
//!
//! See [`Core::close`].

use std::time::Duration;

use tokio::time::{timeout_at, Instant};

use super::app::{locked, Core, Heavy};
use super::state::Problem;
use super::task::Task;
use crate::content::fetch::Fetcher;
use crate::content::images::ImageCache;
use crate::content::ContentError;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::connection::Library;
use crate::library::settings::SYNC_INTERVAL;
use crate::secrets::SecretStore;
use crate::sync::account;
use crate::sync::prefetch::Prefetcher;

/// How long `close` waits, in all: for the commands in flight, for the token
/// of a disconnect to leave the keyring and for the library to end. A command
/// that waits for the user at the keyring may wait longer than any patience:
/// the close goes on, since the process is about to end, and the next opening
/// repairs what that command had not written.
pub(super) const PATIENCE: Duration = Duration::from_secs(10);

/// Builds what blocks, and starts the startup task. Does not wait for it.
pub(super) async fn start<C, S>(core: &Core<C, S>)
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    core.build_heavy().await;
    // The place is taken here, not in the task: a command called after this
    // returns must come after the startup.
    let turn = core.inner.order.account();
    let task = core.clone();
    let handle = core.inner.runtime.spawn(async move {
        let _place = turn.await;
        task.starting().await;
    });
    core.track(handle.abort_handle());
}

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    /// The HTTP clients and the prefetch, built where blocking is allowed. A
    /// failure is a problem on the status, and the cycles then do not
    /// download: the rest works.
    async fn build_heavy(&self) {
        let Ok(library) = self.library() else {
            return;
        };
        let folder = self.inner.paths.images.clone();
        let built = self
            .inner
            .runtime
            .spawn_blocking(move || {
                let fetcher = Fetcher::new()?;
                let images = ImageCache::new(&folder)?;
                Ok::<_, ContentError>((fetcher, images, folder))
            })
            .await;
        let problem = match built {
            Ok(Ok((fetcher, images, folder))) => {
                let prefetcher = Prefetcher::new(library, fetcher, images.clone(), folder);
                *locked(&self.inner.heavy) = Some(Heavy { prefetcher, images });
                return;
            }
            Ok(Err(ContentError::Io(kind))) => Problem::Cache(kind),
            Ok(Err(error)) => {
                tracing::error!(%error, "the downloads could not be set up");
                Problem::Internal
            }
            Err(_) => Problem::Internal,
        };
        self.update_status(|status| status.problem = Some(problem));
    }

    /// The startup task, under the account's place.
    async fn starting(&self) {
        self.clean_cache().await;
        if let Ok(library) = self.library() {
            match library
                .call(|connection| SYNC_INTERVAL.read(connection))
                .await
            {
                Ok(interval) => locked(&self.inner.engine).interval = interval,
                Err(error) => tracing::warn!(%error, "the sync interval could not be read"),
            }
        }
        // It waits for the keyring as long as the user takes. Whatever it
        // says, the state is made to match as far as it can, and the scheduler
        // starts: downloads and the rest do not wait for an account.
        if let Err(error) = self.repair().await {
            tracing::warn!(%error, "the account could not be read at the start");
        }
        self.want_full();
        self.start_scheduler();
    }

    /// Removes the images that no article cites, with nothing else storing
    /// one: the list of Undo is empty at the start, and no cycle has begun.
    /// The gate is let go before the keyring is asked: a text waiting behind
    /// a cleaning that waits behind a password would stop every `text()`.
    async fn clean_cache(&self) {
        let prefetcher = locked(&self.inner.heavy)
            .as_ref()
            .map(|heavy| heavy.prefetcher.clone());
        let Some(prefetcher) = prefetcher else {
            return;
        };
        let _cleaning = self.inner.gates.images_write().await;
        if let Err(error) = prefetcher.clean_cache().await {
            tracing::warn!(%error, "the cache of images could not be cleaned");
        }
    }

    /// `Door::close`: closes the core, in this order.
    ///
    /// 1. From now on a method answers `Closed` at once, without spawning
    ///    anything.
    /// 2. The scheduler and the cycle that runs are stopped, and so are the
    ///    queries, the downloads and the last push of a disconnect.
    /// 3. The commands in flight end: `life.close`, which waits for them.
    /// 4. A disconnect that could still be undone has its token deleted,
    ///    under the account's place: the token leaves the keyring when the app
    ///    quits.
    /// 5. The streams of events end, after the events already sent.
    /// 6. The library and the downloads are taken out and dropped on a
    ///    blocking thread, which is awaited, and then the end of the library's
    ///    thread is awaited too: a text that was being converted cannot be
    ///    stopped, and holds the library until it ends. The file is free when
    ///    this answers, but for a conversion that takes longer than what is
    ///    left of the patience, which is logged.
    ///
    /// The waits of steps 3, 4 and 6 share **one patience of ten seconds**,
    /// counted from the start of the close: a command that waits for the
    /// keyring holds the library too, and a patience for each would make the
    /// close take three times as long.
    ///
    /// Closing twice is the same as once.
    pub(super) fn close(&self) -> Task<()> {
        self.inner.life.begin_closing();
        let core = self.clone();
        Task::spawn(&self.inner.runtime, async move {
            core.closing().await;
            Ok(())
        })
    }

    async fn closing(&self) {
        let (stopped, patience) = {
            let mut engine = locked(&self.inner.engine);
            (engine.stop_all(), engine.close_patience)
        };
        for handle in stopped {
            // Cancelled: what a cycle did stays in the library.
            let _ = handle.await;
        }
        // The patience is one for the three waits together: the commands in
        // flight, the token of a disconnect, and the library. A command that
        // waits for the keyring holds the library as well, and each wait with
        // its own patience would add up to a close that takes three times it.
        let deadline = Instant::now() + patience;
        let (closing, all_ended) = self.inner.life.close(patience).await;
        if !all_ended {
            tracing::warn!("a command was still running when the core closed");
        }
        self.discard_token_of_disconnect(deadline).await;
        self.inner.events.close();
        let library = locked(&self.inner.library).take();
        let heavy = locked(&self.inner.heavy).take();
        let ended = library.as_ref().map(Library::ended);
        let joined = self.inner.runtime.spawn_blocking(move || {
            drop(heavy);
            drop(library);
        });
        let _ = joined.await;
        if let Some(ended) = ended {
            if timeout_at(deadline, ended.wait()).await.is_err() {
                tracing::warn!("the library was still in use when the core closed");
            }
        }
        drop(closing);
    }

    /// The token of a disconnect that can still be undone leaves the keyring:
    /// the app quits, and so the undo ends.
    async fn discard_token_of_disconnect(&self, deadline: Instant) {
        if locked(&self.inner.undo).disconnect().is_none() {
            return;
        }
        let Ok(library) = self.library() else {
            return;
        };
        let turn = self.inner.order.account();
        let discarding = async {
            let _place = turn.await;
            account::discard_token(&library, &*self.inner.secrets).await
        };
        match timeout_at(deadline, discarding).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "the token of a disconnect was not discarded"),
            Err(_) => tracing::warn!("the keyring did not answer, and the token stays"),
        }
    }
}
