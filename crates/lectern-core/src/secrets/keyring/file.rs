// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The keyring file of the sandboxed app.
//!
//! `oo7` 0.7.3 may lose it: on a full disk it does not see that its write
//! failed, renames the empty or cut file over the good one, and answers `Ok`.
//! So `oo7` never writes to the file itself. A write goes to a copy, in a
//! folder of its own beside the file, and the copy takes the file's place only
//! after it was read again and held what it should. One write at a time: it
//! locks the folder of the file first, and whoever finds the lock taken fails
//! at once.
//!
//! A file that cannot be read, because it is damaged or the portal's secret is
//! another one, would fail every call for ever. The next write starts a new one.
//! To store, it sets the old one aside, under a name of its own beside the
//! file. To delete, it keeps neither the old one nor one set aside before: a
//! token may be in them, and who disconnects the account expects none on the
//! disk.

use std::fs::{self, DirBuilder, File, TryLockError};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use super::{change, find, Cause};
use crate::secrets::{Secret, SecretKey};

/// A keyring file and the secret that opens it.
pub(super) struct KeyringFile {
    path: PathBuf,
    password: oo7::Secret,
}

impl KeyringFile {
    pub(super) fn new(path: PathBuf, password: oo7::Secret) -> Self {
        Self { path, password }
    }

    /// The value of the item. A file that is not there holds none.
    pub(super) async fn read(&self, key: SecretKey) -> Result<Option<Secret>, Cause> {
        find(&self.open(&self.path).await?, key).await
    }

    /// Leaves the item with the value `wanted`, or no item for `None`, and then
    /// no file set aside either. Returns why the old file could not be read, if
    /// it could not, and was replaced by a new one.
    ///
    /// An error leaves the file as it was, but for [`Cause::NotRemoved`]: the
    /// item is gone, and the file set aside is still there.
    ///
    /// While another write to this file is under way, it fails and touches
    /// nothing: [`Cause::Busy`]. One that stops midway leaves its folder, with
    /// what `oo7` had written, encrypted, and the next write removes it.
    pub(super) async fn write(
        &self,
        key: SecretKey,
        wanted: Option<&Secret>,
    ) -> Result<Option<Cause>, Cause> {
        // Kept until the cleaning is done. What its holder finds in the folder
        // is then a leftover, never the copy of another write.
        let _lock = self.blocking(lock).await?;
        let mut written = self.write_by_copy(key, wanted).await;
        if written.is_ok() && wanted.is_none() && self.blocking(remove_aside).await.is_err() {
            written = Err(Cause::NotRemoved);
        }
        // The answer stands: a folder that stays is the next write's to remove.
        let _ = self.blocking(remove_folder).await;
        written
    }

    async fn write_by_copy(
        &self,
        key: SecretKey,
        wanted: Option<&Secret>,
    ) -> Result<Option<Cause>, Cause> {
        let before = self.blocking(make_copy).await?;
        if before.is_none() && wanted.is_none() {
            return Ok(None);
        }
        let copy = copy_of(&self.path);
        let unreadable = match self.change(&copy, key, wanted).await {
            Ok(()) => None,
            Err(cause) if cause.unreadable() => {
                self.blocking(|path| fs::remove_file(copy_of(path))).await?;
                self.change(&copy, key, wanted).await?;
                Some(cause)
            }
            Err(cause) => return Err(cause),
        };
        // What `oo7` answered is not enough: look at what it wrote.
        let written = match self.open(&copy).await {
            Ok(copy) => find(&copy, key).await,
            Err(cause) => Err(cause),
        };
        if written.as_ref().map(Option::as_ref) != Ok(wanted) {
            return Err(Cause::NotWritten);
        }
        let set_aside = unreadable.is_some() && wanted.is_some();
        self.blocking(move |path| replace(path, before.as_deref(), set_aside))
            .await?;
        Ok(unreadable)
    }

    /// Changes the item in the file at `path`, which `oo7` may spoil.
    async fn change(
        &self,
        path: &Path,
        key: SecretKey,
        wanted: Option<&Secret>,
    ) -> Result<(), Cause> {
        change(&self.open(path).await?, key, wanted).await
    }

    /// The keyring in the file at `path`, unlocked.
    async fn open(&self, path: &Path) -> Result<oo7::Keyring, Cause> {
        Ok(oo7::Keyring::sandboxed_with_path(path, self.password.clone()).await?)
    }

    /// Runs `work` on the file's path, on a thread that may wait for the disk.
    async fn blocking<T, E>(
        &self,
        work: impl FnOnce(&Path) -> Result<T, E> + Send + 'static,
    ) -> Result<T, Cause>
    where
        T: Send + 'static,
        E: Into<Cause> + Send + 'static,
    {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || work(&path))
            .await
            .map_err(|_| Cause::Other)?
            .map_err(Into::into)
    }
}

/// The right to write to a keyring file, for as long as it lives.
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the folder is not enough: a process that starts at this very
        // moment has it open too, until it runs its own program.
        let _ = self.0.unlock();
    }
}

/// Locks the folder that holds the file, which it makes when there is none. The
/// system takes the lock back when a process dies.
fn lock(path: &Path) -> Result<Lock, Cause> {
    let folder = path.parent().ok_or(Cause::Other)?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let folder = File::open(folder)?;
    unless_taken(&folder.try_lock())?;
    Ok(Lock(folder))
}

/// Only a lock that is taken stops a write. Where the disk has none, as some
/// network disks, the write goes on without it.
fn unless_taken(lock: &Result<(), TryLockError>) -> Result<(), Cause> {
    match lock {
        Err(TryLockError::WouldBlock) => Err(Cause::Busy),
        Ok(()) | Err(TryLockError::Error(_)) => Ok(()),
    }
}

/// The folder of a write, beside the file and on the same disk.
fn folder_of(path: &Path) -> PathBuf {
    with_suffix(path, ".writing")
}

/// Where a file that cannot be read goes.
fn aside_of(path: &Path) -> PathBuf {
    with_suffix(path, ".unreadable")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn copy_of(path: &Path) -> PathBuf {
    folder_of(path).join("copy.keyring")
}

/// Copies the file into an empty folder. Returns its bytes, or `None` when
/// there is no file, and then there is no copy either.
fn make_copy(path: &Path) -> io::Result<Option<Vec<u8>>> {
    remove_folder(path)?;
    DirBuilder::new().mode(0o700).create(folder_of(path))?;
    let bytes = read(path)?;
    if let Some(bytes) = &bytes {
        fs::write(copy_of(path), bytes)?;
    }
    Ok(bytes)
}

/// Puts the copy in the place of the file, which must still be as it was
/// `before`, and may be `set_aside` first.
fn replace(path: &Path, before: Option<&[u8]>, set_aside: bool) -> Result<(), Cause> {
    let copy = copy_of(path);
    File::open(&copy)?.sync_all()?;
    if read(path)?.as_deref() != before {
        return Err(Cause::Changed);
    }
    if set_aside {
        fs::rename(path, aside_of(path))?;
    }
    let replaced = fs::rename(&copy, path);
    if replaced.is_err() && set_aside {
        // The error to answer is the first one.
        let _ = fs::rename(aside_of(path), path);
    }
    Ok(replaced?)
}

fn remove_folder(path: &Path) -> io::Result<()> {
    none_if_missing(fs::remove_dir_all(folder_of(path))).map(Option::unwrap_or_default)
}

fn remove_aside(path: &Path) -> io::Result<()> {
    none_if_missing(fs::remove_file(aside_of(path))).map(Option::unwrap_or_default)
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    none_if_missing(fs::read(path))
}

fn none_if_missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn only_the_user_opens_the_folders_it_makes() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("data/keyrings/test.keyring");
        let _lock = lock(&path).unwrap();
        make_copy(&path).unwrap();
        let keyrings = path.parent().unwrap();
        for folder in [keyrings.parent().unwrap(), keyrings, &folder_of(&path)] {
            let mode = fs::metadata(folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{folder:?}");
        }
    }

    #[test]
    fn a_lock_goes_at_once_even_if_its_folder_is_open_elsewhere() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("test.keyring");
        let first = lock(&path).unwrap();
        // As a process has it, between its start and its own program.
        let elsewhere = first.0.try_clone().unwrap();
        // In a thread of its own: a lock that waits would stop the test.
        let (answer, answered) = std::sync::mpsc::channel();
        let second = path.clone();
        std::thread::spawn(move || answer.send(lock(&second).map(drop)));
        let answered = answered.recv_timeout(std::time::Duration::from_secs(30));
        assert_eq!(answered, Ok(Err(Cause::Busy)));
        drop(first);
        assert_eq!(lock(&path).map(drop), Ok(()));
        drop(elsewhere);
    }

    #[test]
    fn a_disk_without_locks_stops_no_write() {
        assert_eq!(unless_taken(&Ok(())), Ok(()));
        let taken = Err(TryLockError::WouldBlock);
        assert_eq!(unless_taken(&taken), Err(Cause::Busy));
        // `ENOLCK`, `EOPNOTSUPP` (which is `ENOTSUP`), and `std`'s own.
        for error in [
            io::Error::from_raw_os_error(37),
            io::Error::from_raw_os_error(95),
            io::ErrorKind::Unsupported.into(),
        ] {
            assert_eq!(unless_taken(&Err(TryLockError::Error(error))), Ok(()));
        }
    }

    #[test]
    fn the_copy_replaces_only_the_file_it_was_made_from() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("test.keyring");
        assert_eq!(make_copy(&path).unwrap(), None);
        fs::write(copy_of(&path), "new").unwrap();

        // Written by another process since the copy was made.
        fs::write(&path, "another").unwrap();
        assert_eq!(replace(&path, None, false), Err(Cause::Changed));
        assert_eq!(replace(&path, Some(b"old"), true), Err(Cause::Changed));
        assert_eq!(fs::read(&path).unwrap(), b"another");

        assert_eq!(replace(&path, Some(b"another"), false), Ok(()));
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert!(!aside_of(&path).exists());
    }

    #[test]
    fn a_copy_that_cannot_replace_the_file_leaves_both_files_as_they_were() {
        for set_aside in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("test.keyring");
            fs::write(&path, "the file").unwrap();
            make_copy(&path).unwrap();
            if !set_aside {
                fs::write(aside_of(&path), "an older one").unwrap();
            }
            let mode =
                |mode| fs::set_permissions(folder_of(&path), PermissionsExt::from_mode(mode));
            // Nothing leaves the folder of the write.
            mode(0o500).unwrap();
            if fs::write(folder_of(&path).join("new"), "").is_ok() {
                // Root writes there all the same: nothing to see.
                return;
            }

            let replaced = replace(&path, Some(b"the file"), set_aside);
            mode(0o700).unwrap();
            assert_eq!(replaced, Err(Cause::NoPermission));
            assert_eq!(fs::read(&path).unwrap(), b"the file");
            let aside = fs::read(aside_of(&path)).ok();
            let older = (!set_aside).then(|| b"an older one".to_vec());
            assert_eq!(aside, older);
        }
    }
}
