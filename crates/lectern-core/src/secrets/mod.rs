// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Secrets: the Instapaper token now, the passwords of other services later.
//!
//! A secret lives in the keyring (DEC-022), never in the library's database,
//! a file of the app, `GSettings`, a log or an error. [`Secret`] keeps its
//! value out of `Debug`, has no `Display` and no serde, so it cannot reach a
//! log line or a file by accident; [`Secret::expose`] is the one way to read
//! it, where it is used (the `Authorization` header, the keyring). Dropped,
//! it overwrites its value in memory with zeros.
//!
//! [`SecretStore`] is the system service behind a trait: the keyring of
//! `oo7` in the app (`keyring.rs`, TAR-045), an in-memory store in the tests.

pub mod keyring;

use std::fmt;
use std::future::Future;

/// A secret value, such as an access token.
///
/// Its `Debug` output hides the value; it implements neither `Display` nor
/// serde's traits, on purpose. Dropped, it overwrites its value with zeros
/// (`zeroize`); a copy the caller made before wrapping it is the caller's to
/// clear.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(zeroize::Zeroizing<String>);

impl Secret {
    /// Wraps `value`.
    pub fn new(value: impl Into<String>) -> Self {
        Self(zeroize::Zeroizing::new(value.into()))
    }

    /// The value itself. Call it only where the value is used, and never to
    /// log or show it.
    ///
    /// Only `Secret`'s own copy is cleared on drop: a copy made from this
    /// `&str` (`to_owned`, `format!`, an HTTP header value) stays in memory
    /// until it is overwritten. Keep such copies short-lived, make them only
    /// where the value is sent or stored, and never log them.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<hidden>)")
    }
}

/// Which secret: the name it is stored under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKey {
    /// The personal access token of the Instapaper account (DEC-019), after
    /// the id of its account and a colon (`sync/account.rs`).
    InstapaperToken,
}

/// Where secrets are kept.
///
/// The methods return `Send` futures, as the API traits do (see
/// `plans/TAR-036.md`); an `impl` writes them as plain `async fn`.
pub trait SecretStore: Send + Sync {
    /// Stores `secret` under `key`, in place of any value it had.
    fn store(
        &self,
        key: SecretKey,
        secret: &Secret,
    ) -> impl Future<Output = Result<(), SecretError>> + Send;

    /// The secret under `key`, or `None` when there is none.
    fn read(
        &self,
        key: SecretKey,
    ) -> impl Future<Output = Result<Option<Secret>, SecretError>> + Send;

    /// Deletes the secret under `key`. Deleting one that is not there is not
    /// an error.
    fn delete(&self, key: SecretKey) -> impl Future<Output = Result<(), SecretError>> + Send;
}

/// Why the keyring failed. No variant holds a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    /// The keyring is locked, and was not unlocked.
    #[error("the keyring is locked")]
    Locked,
    /// The user or the system refused access to the keyring.
    #[error("access to the keyring was refused")]
    Denied,
    /// There is no keyring: no Secret portal and no Secret Service.
    #[error("no keyring is available")]
    Unavailable,
    /// The keyring failed in another way, such as a damaged file.
    #[error("the keyring failed")]
    Failed,
}

/// A [`SecretStore`] in memory, for the tests.
#[cfg(any(test, feature = "testing"))]
#[derive(Debug, Default)]
pub struct MemorySecretStore {
    secrets: std::sync::Mutex<std::collections::HashMap<SecretKey, Secret>>,
}

#[cfg(any(test, feature = "testing"))]
impl MemorySecretStore {
    fn secrets(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<SecretKey, Secret>> {
        // A test that panicked while holding the lock leaves the map as it
        // was; the next test still reads it.
        self.secrets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

// Nothing here waits, so each method returns a ready future: clippy refuses
// an `async fn` without `.await` (`unused_async_trait_impl`).
#[cfg(any(test, feature = "testing"))]
impl SecretStore for MemorySecretStore {
    fn store(
        &self,
        key: SecretKey,
        secret: &Secret,
    ) -> impl Future<Output = Result<(), SecretError>> + Send {
        self.secrets().insert(key, secret.clone());
        std::future::ready(Ok(()))
    }

    fn read(
        &self,
        key: SecretKey,
    ) -> impl Future<Output = Result<Option<Secret>, SecretError>> + Send {
        std::future::ready(Ok(self.secrets().get(&key).cloned()))
    }

    fn delete(&self, key: SecretKey) -> impl Future<Output = Result<(), SecretError>> + Send {
        self.secrets().remove(&key);
        std::future::ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value no real token has.
    const FAKE_TOKEN: &str = "fake-token-0123456789";

    #[test]
    fn debug_hides_the_value() {
        let secret = Secret::new(FAKE_TOKEN);
        assert!(!format!("{secret:?}").contains(FAKE_TOKEN));
        assert!(!format!("{secret:#?}").contains(FAKE_TOKEN));
        assert!(!format!("{:?}", Some(&secret)).contains(FAKE_TOKEN));
        assert_eq!(secret.expose(), FAKE_TOKEN);
    }

    #[tokio::test]
    async fn memory_store_stores_reads_and_deletes() -> Result<(), SecretError> {
        let store = MemorySecretStore::default();
        let key = SecretKey::InstapaperToken;
        assert_eq!(store.read(key).await?, None);

        store.store(key, &Secret::new(FAKE_TOKEN)).await?;
        assert_eq!(store.read(key).await?, Some(Secret::new(FAKE_TOKEN)));
        assert!(!format!("{store:?}").contains(FAKE_TOKEN));

        store.delete(key).await?;
        assert_eq!(store.read(key).await?, None);
        store.delete(key).await
    }
}
