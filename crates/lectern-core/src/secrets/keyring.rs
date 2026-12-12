// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The [`SecretStore`] of the app, on the keyring of `oo7`: the Secret
//! portal's file inside the Flatpak sandbox, the Secret Service outside it,
//! and a keyring file in a temporary folder in the tests.

mod cause;
mod file;
#[cfg(test)]
mod tests;

use std::mem;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::Mutex;
use zeroize::Zeroize;

use self::cause::Cause;
use self::file::KeyringFile;
use super::{Secret, SecretError, SecretKey, SecretStore};

/// The app, as the attributes of its items name it.
const APPLICATION: &str = "io.github.paivaricardo.Lectern";

/// The app's [`SecretStore`]: the keyring of the system.
///
/// Each call opens the keyring, unlocks it, does one thing and lets it go.
/// The calls are rare, and an open keyring would go stale when the keyring
/// service restarts or another process changes the file. It would also keep
/// the key of the file in memory, and after a failed `unlock`, `oo7` panics
/// on the next use of a keyring file.
///
/// One store per app. Its calls take turns. A second store, here or in another
/// process, whose write meets one under way on the keyring file fails at once
/// with [`SecretError::Failed`], and does nothing. A disk without file locks,
/// as some network disks, lacks this guard.
///
/// The futures run inside a tokio runtime, with I/O and time enabled. Those of
/// `store` and `delete` are to run to their end. One dropped before its write
/// began, while it waits for its turn or for the portal, does nothing; on the
/// keyring file, a write that began goes on, and only its answer is lost. When
/// the runtime or the app stops midway, the file is whole, with the old content
/// or the new. Only a `store` that sets the old file aside has an instant,
/// between its two renames, with no file: the app would then find no token. The
/// Secret Service promises nothing of the kind.
///
/// In the sandbox, a file that cannot be read is an error of `read`, and the
/// next write starts a new one: the user can always connect the account again,
/// or disconnect it. `store` sets the old one aside, as
/// `default.keyring.unreadable`. `delete` leaves neither, since a token may be
/// in them, and fails when the one set aside cannot be removed.
#[derive(Debug, Default)]
pub struct KeyringStore {
    source: Source,
    /// One call at a time: a write replaces the whole file, and the user
    /// should see one prompt, not two.
    turn: Arc<Mutex<()>>,
}

impl KeyringStore {
    /// The store on the system's keyring. It opens nothing yet: a system
    /// without a keyring shows as an error of the first call.
    pub fn new() -> Self {
        Self::default()
    }

    async fn find(&self, key: SecretKey) -> Result<Option<Secret>, Cause> {
        let _turn = self.turn.lock().await;
        match self.source.open().await? {
            Place::File(file) => file.read(key).await,
            Place::Service(keyring) => {
                unlock(&keyring).await?;
                find(&keyring, key).await
            }
        }
    }

    /// Leaves the item with the value `wanted`, or no item for `None`.
    async fn change(&self, key: SecretKey, wanted: Option<&Secret>) -> Result<(), Cause> {
        let turn = Arc::clone(&self.turn).lock_owned().await;
        match self.source.open().await? {
            Place::File(file) => {
                let wanted = wanted.cloned();
                // A task of its own, which keeps the turn: the next call waits
                // for this write to end, even when this call is dropped.
                let write = tokio::spawn(async move {
                    let _turn = turn;
                    file.write(key, wanted.as_ref()).await
                });
                let unreadable = write.await.map_err(|_| Cause::Other)??;
                if let Some(cause) = unreadable {
                    tracing::warn!(
                        kind = cause.name(),
                        "the keyring file cannot be read, and a new one took its place"
                    );
                }
                Ok(())
            }
            Place::Service(keyring) => {
                unlock(&keyring).await?;
                change(&keyring, key, wanted).await
            }
        }
    }
}

impl SecretStore for KeyringStore {
    async fn store(&self, key: SecretKey, secret: &Secret) -> Result<(), SecretError> {
        self.change(key, Some(secret)).await.map_err(failed)
    }

    async fn read(&self, key: SecretKey) -> Result<Option<Secret>, SecretError> {
        self.find(key).await.map_err(failed)
    }

    async fn delete(&self, key: SecretKey) -> Result<(), SecretError> {
        self.change(key, None).await.map_err(failed)
    }
}

/// Logs the kind of a failure, and no more: the errors of `oo7` may quote the
/// keyring's file.
fn failed(cause: Cause) -> SecretError {
    tracing::warn!(kind = cause.name(), "the keyring failed");
    cause.error()
}

/// Where the keyring comes from.
#[derive(Debug, Default)]
enum Source {
    /// The system: see [`system_keyring`].
    #[default]
    System,
    /// A keyring file and its password, for the tests.
    #[cfg(test)]
    File {
        path: PathBuf,
        password: oo7::Secret,
    },
    /// The same, used as the Secret Service is: through `oo7` alone.
    #[cfg(test)]
    Service {
        path: PathBuf,
        password: oo7::Secret,
        /// Whether it opens locked, as a keyring of the Secret Service may.
        locked: bool,
    },
}

impl Source {
    async fn open(&self) -> Result<Place, Cause> {
        match self {
            Self::System => system_keyring().await,
            #[cfg(test)]
            Self::File { path, password } => {
                let file = KeyringFile::new(path.clone(), password.clone());
                Ok(Place::File(file))
            }
            #[cfg(test)]
            Self::Service {
                path,
                password,
                locked: false,
            } => {
                let keyring = oo7::Keyring::sandboxed_with_path(path, password.clone()).await?;
                Ok(Place::Service(keyring))
            }
            #[cfg(test)]
            Self::Service {
                path,
                password,
                locked: true,
            } => {
                let file = oo7::file::LockedKeyring::load(path).await?;
                let file = tokio::sync::RwLock::new(Some(file.into()));
                let keyring = oo7::Keyring::File(file.into(), password.clone());
                Ok(Place::Service(keyring))
            }
        }
    }
}

/// The keyring of one call.
enum Place {
    /// A file only this app has, with the secret that opens it.
    File(KeyringFile),
    /// The Secret Service, which keeps its own files.
    Service(oo7::Keyring),
}

/// The system's keyring, by the choice `oo7::Keyring::new()` makes and at the
/// place it uses: in the Flatpak sandbox, a file encrypted with a secret the
/// portal keeps for the app; outside it, the Secret Service. Without the
/// portal, a sandboxed app has no keyring, and the Secret Service is not
/// asked. No test runs this function.
#[cfg(not(test))]
async fn system_keyring() -> Result<Place, Cause> {
    if !oo7::ashpd::is_sandboxed() {
        return Ok(Place::Service(oo7::Keyring::host().await?));
    }
    let path = default_path()?;
    let password = oo7::Secret::sandboxed().await?;
    Ok(Place::File(KeyringFile::new(path, password)))
}

/// The unit tests have no way to the system's keyring, not even by mistake.
#[cfg(test)]
fn system_keyring() -> std::future::Ready<Result<Place, Cause>> {
    panic!("a unit test must not open the system's keyring")
}

/// The file `oo7` would use in the sandbox.
fn default_path() -> Result<PathBuf, Cause> {
    let folders = directories::BaseDirs::new().ok_or(Cause::Other)?;
    Ok(folders.data_dir().join("keyrings/default.keyring"))
}

/// Unlocks the keyring. `oo7` unlocks nothing by itself. Here the user may see
/// the system's prompt, and the call waits for the answer, however long it
/// takes.
///
/// The second look is for a Secret Service that neither unlocks nor fails: it
/// may then answer a search with no item at all, and a token that is there
/// would read as none, and stay after a delete.
async fn unlock(keyring: &oo7::Keyring) -> Result<(), Cause> {
    keyring.unlock().await?;
    if keyring.is_locked().await? {
        return Err(Cause::Locked);
    }
    Ok(())
}

/// The value of the item in `keyring`.
async fn find(keyring: &oo7::Keyring, key: SecretKey) -> Result<Option<Secret>, Cause> {
    let items = keyring.search_items(&attributes(key)).await?;
    let Some(item) = items.first() else {
        return Ok(None);
    };
    take_secret(&mut item.secret().await?).map(Some)
}

/// Leaves the item in `keyring` with the value `wanted`, or no item for
/// `None`.
async fn change(
    keyring: &oo7::Keyring,
    key: SecretKey,
    wanted: Option<&Secret>,
) -> Result<(), Cause> {
    let attributes = attributes(key);
    let Some(secret) = wanted else {
        return Ok(keyring.delete(&attributes).await?);
    };
    // A blob: `oo7` copies a text once more on each read, and drops that copy
    // without wiping it.
    let value = oo7::Secret::blob(secret.expose());
    keyring
        .create_item(label(key), &attributes, value, true)
        .await?;
    Ok(())
}

/// The item's name in the system's password manager. It says nothing about
/// the account, and is made of names only: the core has no text to translate.
fn label(key: SecretKey) -> &'static str {
    match key {
        SecretKey::InstapaperToken => "Lectern (Instapaper)",
    }
}

/// What finds the item again: the app and the service, nothing about the
/// account, since a keyring may keep the attributes in clear.
fn attributes(key: SecretKey) -> [(&'static str, &'static str); 2] {
    let service = match key {
        SecretKey::InstapaperToken => "instapaper",
    };
    [("application", APPLICATION), ("service", service)]
}

/// Moves a value read from the keyring into a [`Secret`], without a copy, and
/// leaves `value` empty. Bytes that are not UTF-8 are an error, and are wiped
/// first.
fn take_secret(value: &mut oo7::Secret) -> Result<Secret, Cause> {
    let bytes = match value {
        oo7::Secret::Text(text) => return Ok(Secret::new(mem::take(text))),
        oo7::Secret::Blob(bytes) => bytes,
    };
    String::from_utf8(mem::take(bytes))
        .map(Secret::new)
        .map_err(|error| {
            // The error holds the bytes: give them back, then wipe them.
            *bytes = error.into_bytes();
            bytes.zeroize();
            Cause::NotText
        })
}
