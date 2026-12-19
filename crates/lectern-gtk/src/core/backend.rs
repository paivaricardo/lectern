// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The runtime of the core, and the core.
//!
//! The core's work (the library, the network, the sync) runs on a runtime of
//! its own; the GTK thread only awaits the answers, with
//! `relm4::spawn_local`. relm4 re-exports tokio, so the app takes no
//! dependency for it.

use std::time::Duration;

use lectern_core::facade::paths::Paths;
use lectern_core::facade::state::Network;
use lectern_core::facade::{AppCore, FacadeError};
use relm4::tokio::runtime::{Builder, Runtime};

/// How long the runtime may take to stop when the app closes.
const STOP_AFTER: Duration = Duration::from_secs(5);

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
    /// then stops the runtime. In that order.
    pub fn close(self) {
        let Self { runtime, core } = self;
        // An error here means that the core was closed already.
        let _ = runtime.block_on(core.close());
        drop(core);
        runtime.shutdown_timeout(STOP_AFTER);
    }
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
        backend.close();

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
}
