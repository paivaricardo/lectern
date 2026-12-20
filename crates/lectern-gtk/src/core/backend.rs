// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The runtime of the core, and the core.
//!
//! The core's work (the library, the network, the sync) runs on a runtime of
//! its own; the GTK thread only awaits the answers, with
//! `relm4::spawn_local`. relm4 re-exports tokio, so the app takes no
//! dependency for it.

use std::future::Future;
use std::time::{Duration, Instant};

use lectern_core::facade::paths::Paths;
use lectern_core::facade::state::Network;
use lectern_core::facade::{AppCore, FacadeError};
use relm4::tokio::runtime::{Builder, Runtime};

/// How long the app waits for the core to close, and the runtime to stop, before
/// it leaves anyway: the window is gone by then, so the person sees nothing,
/// and a core that cannot close in this time does not hold the session back.
/// The core has patience of its own, ten seconds shared by the waits of its
/// close (`PATIENCE` in the core's `facade/lifecycle.rs`: a command that waits
/// for the keyring may be one), and it closes the library after them. This limit
/// is a little more than that, so that the library is closed, not left to the
/// end of the process.
pub const CLOSE_LIMIT: Duration = Duration::from_secs(12);

/// The runtime and the core that runs on it. The app holds it for as long as
/// it lives, and calls [`Backend::close`] when it ends.
pub struct Backend {
    runtime: Runtime,
    core: AppCore,
}

impl Backend {
    /// Starts the runtime and opens the core on the folders of the person.
    /// The articles are readable when it returns; the keyring, the clean-up of
    /// the cache and the first sync go on in the background and arrive as
    /// events. It blocks the thread for the opening of the library, once, at
    /// startup: no window is there to freeze.
    ///
    /// # Errors
    ///
    /// The folders could not be found or used, or the library did not open.
    pub fn start(paths: Paths, network: Network) -> Result<Self, FacadeError> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("lectern-core")
            .enable_all()
            .build()
            .map_err(|error| FacadeError::Io(error.kind()))?;
        let core = runtime.block_on(AppCore::open(paths, runtime.handle().clone(), network))?;
        Ok(Self { runtime, core })
    }

    /// The core: a clone is a pointer, and every clone is the same core.
    pub fn core(&self) -> AppCore {
        self.core.clone()
    }

    /// Closes the core, so that the library is closed when the app returns,
    /// then stops the runtime. In that order, and all of it within
    /// [`CLOSE_LIMIT`]: what is left of it after the core closes is what the
    /// runtime has to stop. Whether the core closed in time.
    pub fn close(self) -> bool {
        self.close_within(CLOSE_LIMIT)
    }

    fn close_within(self, limit: Duration) -> bool {
        let Self { runtime, core } = self;
        // An error here means that the core was closed already.
        let closed = stop(runtime, limit, async move {
            let _ = core.close().await;
        });
        if !closed {
            tracing::warn!("the core did not close in time; leaving it");
        }
        closed
    }
}

/// Runs `work`, the last one, and stops `runtime`, the two of them within
/// `limit`. Whether the work was done.
fn stop(runtime: Runtime, limit: Duration, work: impl Future) -> bool {
    let started = Instant::now();
    let done = within(&runtime, limit, work).is_some();
    runtime.shutdown_timeout(left(limit, started.elapsed()));
    done
}

/// What is left of `limit` after `spent`, and never less than nothing.
fn left(limit: Duration, spent: Duration) -> Duration {
    limit.saturating_sub(spent)
}

/// Waits for `work` on `runtime`, at most `limit`. `None` when it was not done
/// by then: it is dropped, and what it held is released with the runtime.
fn within<F: Future>(runtime: &Runtime, limit: Duration, work: F) -> Option<F::Output> {
    // The timer is made inside the runtime, where its clock is.
    runtime
        .block_on(async { relm4::tokio::time::timeout(limit, work).await })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_core_opens_on_folders_and_closes_before_the_runtime_stops() {
        let folder = std::env::temp_dir().join(format!("lectern-backend-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a temporary folder");

        let backend = Backend::start(Paths::in_folders(&folder, &folder), Network::Offline)
            .expect("the core opens");
        let core = backend.core();
        assert_eq!(
            core.status().network,
            Network::Offline,
            "the network is what the app said"
        );
        assert!(backend.close(), "it closed in time");

        // After `close` the core answers that it is closed, and no thread is
        // left holding the library.
        let runtime = Builder::new_current_thread().build().expect("a runtime");
        assert_eq!(
            runtime.block_on(core.folders()),
            Err(FacadeError::Closed),
            "a closed core answers `Closed`"
        );
        std::fs::remove_dir_all(&folder).expect("remove the folder");
    }

    #[test]
    fn the_limit_is_longer_than_the_patience_of_the_core() {
        // The core waits 10 seconds for a command that waits for the keyring,
        // and closes the library after it: the app must wait for that.
        assert_eq!(CLOSE_LIMIT, Duration::from_secs(12));
    }

    #[test]
    fn the_runtime_has_what_the_core_left_of_the_limit_and_never_less_than_nothing() {
        let limit = Duration::from_secs(12);
        assert_eq!(left(limit, Duration::from_secs(5)), Duration::from_secs(7));
        assert_eq!(left(limit, Duration::ZERO), limit);
        assert_eq!(left(limit, limit), Duration::ZERO);
        assert_eq!(left(limit, Duration::from_secs(20)), Duration::ZERO);
    }

    #[test]
    fn the_work_and_the_runtime_that_hang_share_one_limit() {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime");
        // A thread that the runtime would wait for, longer than any limit here.
        let (release, wait) = std::sync::mpsc::channel::<()>();
        runtime.spawn_blocking(move || {
            let _ = wait.recv_timeout(Duration::from_secs(30));
        });
        let limit = Duration::from_secs(3);
        let started = Instant::now();

        assert!(!stop(runtime, limit, std::future::pending::<()>()));

        let took = started.elapsed();
        drop(release);
        assert!(took >= limit, "{took:?}");
        // Twice the limit is what it would take with one for each.
        assert!(took < limit * 2, "{took:?}");
    }

    #[test]
    fn work_that_is_done_in_time_is_returned() {
        let runtime = Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        assert_eq!(
            within(&runtime, Duration::from_secs(5), async { 7 }),
            Some(7)
        );
    }

    #[test]
    fn work_that_never_ends_is_left_behind_at_the_limit() {
        let runtime = Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let started = Instant::now();
        let result = within(
            &runtime,
            Duration::from_millis(50),
            std::future::pending::<()>(),
        );
        assert_eq!(result, None);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "it did not wait for ever: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn the_core_and_the_runtime_share_one_limit() {
        // The runtime gets what the core left of the limit, never more: a
        // limit of zero leaves nothing for either, and the call still returns.
        let folder = std::env::temp_dir().join(format!("lectern-limit-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a temporary folder");
        let backend = Backend::start(Paths::in_folders(&folder, &folder), Network::Offline)
            .expect("the core opens");
        let started = Instant::now();
        let _ = backend.close_within(Duration::ZERO);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        std::fs::remove_dir_all(&folder).expect("remove the folder");
    }
}
