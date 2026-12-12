// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tests of the store, on keyring files in temporary folders, with a fake
//! password.

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::fs::OpenOptions;
use std::future::{poll_fn, Future};
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::task::Poll;
use std::time::Duration;

use oo7::file;
use tempfile::TempDir;

use super::*;

/// Values no real token and no real keyring have.
const FAKE_TOKEN: &str = "fake-token-0123456789";
const OTHER_FAKE_TOKEN: &str = "another-fake-token-9876543210";
const FAKE_PASSWORD: &str = "fake-password";

const KEY: SecretKey = SecretKey::InstapaperToken;

/// The keyrings the store works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The file the store protects, as in the sandbox.
    File,
    /// A keyring used through `oo7` alone, as the Secret Service is.
    Service,
    /// The same, and it opens locked.
    LockedService,
}

const KINDS: [Kind; 2] = [Kind::File, Kind::Service];

/// The store under test, on the keyring file at `path`.
fn store_on(path: PathBuf, kind: Kind, password: &str) -> KeyringStore {
    let password = oo7::Secret::text(password);
    let source = match kind {
        Kind::File => Source::File { path, password },
        Kind::Service | Kind::LockedService => Source::Service {
            path,
            password,
            locked: kind == Kind::LockedService,
        },
    };
    KeyringStore {
        source,
        turn: Arc::default(),
    }
}

/// A keyring file in a temporary folder, not created yet.
struct TestKeyring {
    folder: TempDir,
    kind: Kind,
}

impl TestKeyring {
    fn new(kind: Kind) -> Self {
        Self {
            folder: tempfile::tempdir().unwrap(),
            kind,
        }
    }

    fn path(&self) -> PathBuf {
        self.folder.path().join("test.keyring")
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        std::fs::read(self.path()).ok()
    }

    /// The store under test, on this file.
    fn store(&self) -> KeyringStore {
        store_on(self.path(), self.kind, FAKE_PASSWORD)
    }

    fn store_with(&self, password: &str) -> KeyringStore {
        store_on(self.path(), self.kind, password)
    }

    /// What the folder holds.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(self.folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// The keyring, opened with `oo7` alone, to prepare or inspect what
    /// it holds.
    async fn open(&self) -> file::UnlockedKeyring {
        let password = oo7::Secret::text(FAKE_PASSWORD);
        file::UnlockedKeyring::load(self.path(), Some(password))
            .await
            .unwrap()
    }

    /// Every item of the keyring: label, attributes and secret.
    async fn items(&self) -> Vec<(String, HashMap<String, String>, Vec<u8>)> {
        let keyring = self.open().await;
        let items = keyring.all_items();
        items
            .await
            .unwrap()
            .into_iter()
            .map(|item| {
                let item = item.unwrap();
                (
                    item.label().to_owned(),
                    item.attributes().clone(),
                    item.secret().as_bytes().to_vec(),
                )
            })
            .collect()
    }
}

#[tokio::test]
async fn a_stored_secret_is_read_back_after_the_app_restarts() {
    for kind in KINDS {
        let file = TestKeyring::new(kind);
        file.store()
            .store(KEY, &Secret::new(FAKE_TOKEN))
            .await
            .unwrap();

        let read = file.store().read(KEY).await;
        assert_eq!(read, Ok(Some(Secret::new(FAKE_TOKEN))));
    }
}

#[tokio::test]
async fn a_keyring_without_the_secret_reads_none() {
    for kind in KINDS {
        let file = TestKeyring::new(kind);
        assert_eq!(file.store().read(KEY).await, Ok(None));
    }
}

#[tokio::test]
async fn storing_again_replaces_the_one_item() {
    for kind in KINDS {
        let file = TestKeyring::new(kind);
        let store = file.store();
        store.store(KEY, &Secret::new(FAKE_TOKEN)).await.unwrap();
        store
            .store(KEY, &Secret::new(OTHER_FAKE_TOKEN))
            .await
            .unwrap();

        let read = store.read(KEY).await;
        assert_eq!(read, Ok(Some(Secret::new(OTHER_FAKE_TOKEN))));
        assert_eq!(file.items().await.len(), 1);
    }
}

#[tokio::test]
async fn a_deleted_secret_is_gone_from_the_keyring() {
    for kind in KINDS {
        let file = TestKeyring::new(kind);
        let store = file.store();
        store.store(KEY, &Secret::new(FAKE_TOKEN)).await.unwrap();

        assert_eq!(store.delete(KEY).await, Ok(()));
        assert_eq!(store.read(KEY).await, Ok(None));
        assert_eq!(file.items().await.len(), 0);
    }
}

#[tokio::test]
async fn deleting_what_is_not_there_is_not_an_error() {
    for kind in KINDS {
        let file = TestKeyring::new(kind);
        let store = file.store();
        assert_eq!(store.delete(KEY).await, Ok(()));
        if kind == Kind::File {
            assert_eq!(file.names(), [""; 0]);
        }
        assert_eq!(store.delete(KEY).await, Ok(()));
    }
}

#[tokio::test]
async fn the_label_and_the_attributes_name_the_app_and_the_service_only() {
    for kind in KINDS {
        let file = TestKeyring::new(kind);
        file.store()
            .store(KEY, &Secret::new(FAKE_TOKEN))
            .await
            .unwrap();

        let items = file.items().await;
        let [(label, attributes, secret)] = items.as_slice() else {
            panic!("one item, not {}", items.len());
        };
        assert_eq!(label, "Lectern (Instapaper)");
        let expected = [
            ("application", "io.github.paivaricardo.Lectern"),
            ("service", "instapaper"),
            // Added by oo7 to every item. "text/plain" would cost one more
            // copy of the secret, never wiped, on each read.
            ("xdg:content-type", "application/octet-stream"),
        ];
        let expected = expected.map(|(name, value)| (name.to_owned(), value.to_owned()));
        assert_eq!(*attributes, HashMap::from(expected));
        assert_eq!(secret, FAKE_TOKEN.as_bytes());
    }
}

#[tokio::test]
async fn the_other_items_of_the_keyring_are_left_alone() {
    for kind in KINDS {
        let file = TestKeyring::new(kind);
        // Each shares one of the two attributes with the store's item.
        let others = [
            [
                ("application", "org.example.Other"),
                ("service", "instapaper"),
            ],
            [
                ("application", "io.github.paivaricardo.Lectern"),
                ("service", "another-service"),
            ],
        ];
        let keyring = file.open().await;
        for attributes in &others {
            keyring
                .create_item("Other", attributes, "fake-other", false)
                .await
                .unwrap();
        }
        let before = file.items().await;
        assert_eq!(before.len(), 2);

        let store = file.store();
        assert_eq!(store.read(KEY).await, Ok(None));
        store.store(KEY, &Secret::new(FAKE_TOKEN)).await.unwrap();
        store
            .store(KEY, &Secret::new(OTHER_FAKE_TOKEN))
            .await
            .unwrap();
        assert_eq!(file.items().await.len(), 3);
        let read = store.read(KEY).await;
        assert_eq!(read, Ok(Some(Secret::new(OTHER_FAKE_TOKEN))));

        store.delete(KEY).await.unwrap();
        assert_eq!(file.items().await, before);
    }
}

#[tokio::test]
async fn a_value_that_is_not_utf_8_is_an_error() {
    for kind in KINDS {
        let file = TestKeyring::new(kind);
        let store = file.store();
        store.store(KEY, &Secret::new(FAKE_TOKEN)).await.unwrap();
        let attributes = file.items().await.remove(0).1;
        file.open()
            .await
            .create_item("Damaged", &attributes, &[0xff, 0xfe, 0xfd], true)
            .await
            .unwrap();
        assert_eq!(file.items().await.len(), 1);

        assert_eq!(store.read(KEY).await, Err(SecretError::Failed));
    }
}

#[test]
fn a_read_value_moves_without_a_copy() {
    for mut value in [oo7::Secret::text(FAKE_TOKEN), oo7::Secret::blob(FAKE_TOKEN)] {
        let address = value.as_bytes().as_ptr();
        let secret = take_secret(&mut value).unwrap();
        assert_eq!(secret, Secret::new(FAKE_TOKEN));
        assert_eq!(secret.expose().as_ptr(), address);
        assert!(value.as_bytes().is_empty());
    }
}

#[test]
fn bytes_that_are_not_utf_8_are_wiped_before_the_error() {
    let bytes = [0xff, b'f', b'a', b'k', b'e'];
    let mut value = oo7::Secret::blob(bytes);
    let address = value.as_bytes().as_ptr();
    assert_eq!(take_secret(&mut value), Err(Cause::NotText));

    // The buffer itself came back, empty: `zeroize` overwrites all of it,
    // then sets the length to zero. Safe code cannot look further.
    let oo7::Secret::Blob(left) = &value else {
        panic!("the value changed its kind");
    };
    assert!(left.is_empty());
    assert_eq!(left.as_ptr(), address);
    assert!(left.capacity() >= bytes.len());
}

#[tokio::test]
async fn a_locked_keyring_is_unlocked_first() {
    let file = TestKeyring::new(Kind::LockedService);
    let store = file.store();
    assert_eq!(store.read(KEY).await, Ok(None));
    let secret = Secret::new(FAKE_TOKEN);
    assert_eq!(store.store(KEY, &secret).await, Ok(()));
    assert_eq!(store.read(KEY).await, Ok(Some(secret)));
    assert_eq!(store.delete(KEY).await, Ok(()));
    assert_eq!(file.items().await.len(), 0);
}

#[tokio::test]
async fn calls_at_once_take_turns() {
    for kind in KINDS {
        let file = TestKeyring::new(kind);
        let store = file.store();
        let (first, second) = (Secret::new(FAKE_TOKEN), Secret::new(OTHER_FAKE_TOKEN));
        store.store(KEY, &first).await.unwrap();

        // Without turns, each call writes over a file another one changed
        // since it was read, which `oo7` refuses.
        let calls = tokio::join!(
            store.store(KEY, &second),
            store.delete(KEY),
            store.store(KEY, &first),
            store.store(KEY, &second),
        );
        assert_eq!(calls, (Ok(()), Ok(()), Ok(()), Ok(())));
        // The turns go in the order of the calls.
        assert_eq!(store.read(KEY).await, Ok(Some(second)));
        assert_eq!(file.items().await.len(), 1);
    }
}

#[tokio::test]
async fn a_wrong_password_is_an_error_and_changes_nothing() {
    // Wrong when the keyring opens, or only when the store unlocks it.
    for kind in [Kind::Service, Kind::LockedService] {
        let file = TestKeyring::new(kind);
        let secret = Secret::new(FAKE_TOKEN);
        file.store().store(KEY, &secret).await.unwrap();
        let before = file.bytes();

        let store = file.store_with("another-fake-password");
        // Twice: the first failure spoils nothing.
        for _ in 0..2 {
            assert_eq!(store.read(KEY).await, Err(SecretError::Failed));
        }
        let secret = Secret::new(OTHER_FAKE_TOKEN);
        assert_eq!(store.store(KEY, &secret).await, Err(SecretError::Failed));
        assert_eq!(store.delete(KEY).await, Err(SecretError::Failed));
        assert_eq!(file.bytes(), before);
    }
}

/// Files that do not open, made of one that does.
fn damages(whole: &[u8]) -> [(&'static str, Vec<u8>); 5] {
    let mut flipped = whole.to_vec();
    // Inside the encrypted item, which the file ends with.
    flipped[whole.len() * 3 / 4] ^= 0xff;
    [
        ("empty", Vec::new()),
        ("cut in its header", whole[..10].to_vec()),
        ("cut in half", whole[..whole.len() / 2].to_vec()),
        ("not a keyring", b"[keyring]\nnot=this one\n".to_vec()),
        ("one byte changed", flipped),
    ]
}

#[tokio::test]
async fn a_damaged_file_is_an_error_and_changes_nothing() {
    let file = TestKeyring::new(Kind::Service);
    let store = file.store();
    let secret = Secret::new(FAKE_TOKEN);
    store.store(KEY, &secret).await.unwrap();
    let whole = file.bytes().unwrap();

    for (damage, bytes) in damages(&whole) {
        std::fs::write(file.path(), &bytes).unwrap();
        assert_eq!(store.read(KEY).await, Err(SecretError::Failed), "{damage}");
        let stored = store.store(KEY, &secret).await;
        assert_eq!(stored, Err(SecretError::Failed), "{damage}");
        let deleted = store.delete(KEY).await;
        assert_eq!(deleted, Err(SecretError::Failed), "{damage}");
        assert_eq!(file.bytes(), Some(bytes), "{damage}");
    }

    // The store itself is not spoiled by the errors.
    std::fs::write(file.path(), whole).unwrap();
    assert_eq!(store.read(KEY).await, Ok(Some(secret)));
}

/// Another item, which opens, then the token's, damaged: the file opens, and
/// each call fails at its own work.
async fn damage_the_token_alone(file: &TestKeyring) -> Vec<u8> {
    let attributes = [("application", APPLICATION), ("service", "another")];
    file.open()
        .await
        .create_item("Other", &attributes, "fake-other", false)
        .await
        .unwrap();
    let store = file.store();
    store.store(KEY, &Secret::new(FAKE_TOKEN)).await.unwrap();
    let mut bytes = std::fs::read(file.path()).unwrap();
    let near_the_end = bytes.len() - 60;
    bytes[near_the_end] ^= 0xff;
    std::fs::write(file.path(), &bytes).unwrap();

    let opened = file.open().await.all_items().await.unwrap();
    let opens: Vec<_> = opened.iter().map(Result::is_ok).collect();
    assert_eq!(opens, [true, false]);
    bytes
}

#[tokio::test]
async fn a_call_that_fails_after_the_keyring_opened_is_an_error() {
    let file = TestKeyring::new(Kind::Service);
    let bytes = damage_the_token_alone(&file).await;

    let store = file.store();
    let secret = Secret::new(OTHER_FAKE_TOKEN);
    assert_eq!(store.read(KEY).await, Err(SecretError::Failed));
    let stored = store.store(KEY, &secret).await;
    assert_eq!(stored, Err(SecretError::Failed));
    assert_eq!(store.delete(KEY).await, Err(SecretError::Failed));
    assert_eq!(file.bytes(), Some(bytes));
}

/// Where a file that cannot be read goes.
fn aside_of(file: &TestKeyring) -> PathBuf {
    file.folder.path().join("test.keyring.unreadable")
}

/// The bytes of the file set aside.
fn set_aside(file: &TestKeyring) -> Option<Vec<u8>> {
    std::fs::read(aside_of(file)).ok()
}

#[tokio::test]
async fn a_store_sets_aside_a_file_that_cannot_be_read() {
    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    store.store(KEY, &Secret::new(FAKE_TOKEN)).await.unwrap();
    let whole = file.bytes().unwrap();

    // One after the other: each takes the one place aside.
    for (damage, bytes) in damages(&whole) {
        std::fs::write(file.path(), &bytes).unwrap();
        assert_eq!(store.read(KEY).await, Err(SecretError::Failed), "{damage}");
        assert_eq!(file.bytes().as_ref(), Some(&bytes), "{damage}");

        let secret = Secret::new(damage);
        assert_eq!(store.store(KEY, &secret).await, Ok(()), "{damage}");
        assert_eq!(store.read(KEY).await, Ok(Some(secret)), "{damage}");
        assert_eq!(set_aside(&file), Some(bytes), "{damage}");
        assert_eq!(file.names(), ["test.keyring", "test.keyring.unreadable"]);
    }
}

#[tokio::test]
async fn a_delete_replaces_a_file_that_cannot_be_read() {
    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    for bytes in [Vec::new(), damage_the_token_alone(&file).await] {
        std::fs::write(file.path(), &bytes).unwrap();
        assert_eq!(store.read(KEY).await, Err(SecretError::Failed));
        assert_eq!(file.bytes().as_ref(), Some(&bytes));

        assert_eq!(store.delete(KEY).await, Ok(()));
        assert_eq!(store.read(KEY).await, Ok(None));
        // Not set aside: a token may be in it.
        assert_eq!(file.names(), ["test.keyring"]);
    }
}

#[tokio::test]
async fn a_delete_removes_the_file_set_aside() {
    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    let secret = Secret::new(FAKE_TOKEN);

    // With no file, with a file that has the token, and with one that has not.
    for stored in [false, true, false] {
        std::fs::write(aside_of(&file), "an old token, maybe").unwrap();
        if stored {
            store.store(KEY, &secret).await.unwrap();
            assert!(aside_of(&file).exists());
        }
        assert_eq!(store.delete(KEY).await, Ok(()));
        assert_eq!(store.read(KEY).await, Ok(None));
        assert!(!aside_of(&file).exists());
    }
}

#[tokio::test]
async fn a_delete_that_leaves_the_file_set_aside_is_an_error() {
    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    // A folder in its place, which is not removed as a file is.
    std::fs::create_dir(aside_of(&file)).unwrap();
    assert_eq!(store.delete(KEY).await, Err(SecretError::Failed));
    store.store(KEY, &Secret::new(FAKE_TOKEN)).await.unwrap();
    let good = file.bytes().unwrap();
    for bytes in [good, b"damaged".to_vec()] {
        std::fs::write(file.path(), bytes).unwrap();
        assert_eq!(store.delete(KEY).await, Err(SecretError::Failed));
        // The token of the file itself is gone all the same.
        assert_eq!(store.read(KEY).await, Ok(None));
    }
    assert_eq!(file.names(), ["test.keyring", "test.keyring.unreadable"]);
    std::fs::remove_dir(aside_of(&file)).unwrap();
    assert_eq!(store.delete(KEY).await, Ok(()));
}

#[tokio::test]
async fn a_file_of_another_secret_is_replaced() {
    let secret = Secret::new(OTHER_FAKE_TOKEN);
    for wanted in [Some(secret), None] {
        let file = TestKeyring::new(Kind::File);
        let old = Secret::new(FAKE_TOKEN);
        file.store().store(KEY, &old).await.unwrap();
        let bytes = file.bytes();

        let store = file.store_with("another-fake-password");
        // Twice: the first failure spoils nothing.
        for _ in 0..2 {
            assert_eq!(store.read(KEY).await, Err(SecretError::Failed));
        }
        assert_eq!(file.bytes(), bytes);
        let done = match &wanted {
            Some(secret) => store.store(KEY, secret).await,
            None => store.delete(KEY).await,
        };
        assert_eq!(done, Ok(()));
        // A delete does not keep the old one: the old token is in it.
        assert_eq!(set_aside(&file), bytes.filter(|_| wanted.is_some()));
        assert_eq!(store.read(KEY).await, Ok(wanted));
    }
}

#[tokio::test]
async fn a_file_the_system_does_not_read_is_not_set_aside() {
    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    std::fs::create_dir(file.path()).unwrap();
    std::fs::write(aside_of(&file), "an older one").unwrap();
    let secret = Secret::new(FAKE_TOKEN);
    assert_eq!(store.read(KEY).await, Err(SecretError::Failed));
    assert_eq!(store.store(KEY, &secret).await, Err(SecretError::Failed));
    assert_eq!(store.delete(KEY).await, Err(SecretError::Failed));
    // And a write that fails cleans up too, but for the one aside.
    assert_eq!(file.names(), ["test.keyring", "test.keyring.unreadable"]);
    assert!(file.path().is_dir());
    assert_eq!(set_aside(&file).unwrap(), b"an older one");
}

/// What a child process of a test finds in its environment.
const CHILD_FILE: &str = "LECTERN_TEST_KEYRING";
const CHILD_CALL: &str = "LECTERN_TEST_CALL";

/// Runs the test binary again for the one test `name`, through `program`, which
/// sets the process up. Returns what it printed.
fn run_again(program: &mut Command, name: &str) -> String {
    let child = one_test(program, name).output().unwrap();
    let output = String::from_utf8_lossy(&child.stdout);
    let errors = String::from_utf8_lossy(&child.stderr);
    assert!(child.status.success(), "{output}{errors}");
    assert!(output.contains("test result: ok. 1 passed"), "{output}");
    output.into_owned()
}

/// The arguments that run the test binary again for one test.
fn one_test<'a>(program: &'a mut Command, name: &str) -> &'a mut Command {
    program
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "--nocapture"])
        .arg(format!("secrets::keyring::tests::{name}"))
}

/// A limit on the size of every file the process writes: past it a write
/// fails, as on a full disk. The test runs itself again under that limit.
#[tokio::test]
async fn a_write_on_a_full_disk_is_an_error_and_changes_nothing() {
    if let Some(path) = std::env::var_os(CHILD_FILE) {
        let log = LogCapture::default();
        let _guard = tracing::subscriber::set_default(log.clone());
        let store = store_on(path.into(), Kind::File, FAKE_PASSWORD);
        let done = match std::env::var(CHILD_CALL).unwrap().as_str() {
            "delete" => store.delete(KEY).await,
            length => {
                let secret = "x".repeat(length.parse().unwrap());
                store.store(KEY, &Secret::new(secret)).await
            }
        };
        assert_eq!(done, Err(SecretError::Failed));
        println!("{:?}", log.take());
        return;
    }

    let (cut, not_made) = ("not written whole", "input or output");
    // The limit is in blocks of 512 bytes, and a call is the length of the
    // secret to store, or a delete. With two blocks the old file can be copied,
    // and the new one is cut. The last case is the only one where `oo7` itself
    // reports the error, at the write after the one that failed: `tokio` writes
    // two MiB at a time. Its new file would fit, without the other item.
    for (limit, call, there, kind) in [
        ("0", "20", "nothing", cut),
        ("0", "20", "a secret", not_made),
        ("0", "delete", "a secret", not_made),
        ("0", "20", "a damaged file", not_made),
        ("0", "delete", "a damaged file", not_made),
        ("2", "2000", "nothing", cut),
        ("2", "2000", "a secret", cut),
        ("2", "2000", "a damaged file", cut),
        ("4400", "2200000", "a large item", not_made),
    ] {
        println!("limit {limit}, call {call}, {there} before");
        let file = TestKeyring::new(Kind::File);
        match there {
            "nothing" => {}
            "a secret" => {
                let secret = Secret::new(FAKE_TOKEN);
                file.store().store(KEY, &secret).await.unwrap();
            }
            "a damaged file" => std::fs::write(file.path(), "damaged").unwrap(),
            _ => {
                let keyring = file.open().await;
                let secret = oo7::Secret::blob(vec![b'x'; 2_200_000]);
                let item = keyring.create_item("Large", &[("large", "yes")], secret, false);
                item.await.unwrap();
            }
        }
        let before = file.bytes();

        let script = "trap '' XFSZ; ulimit -f \"$0\"; exec \"$@\"";
        let mut shell = Command::new("sh");
        shell
            .args(["-c", script, limit])
            .env(CHILD_FILE, file.path())
            .env(CHILD_CALL, call);
        let output = run_again(
            &mut shell,
            "a_write_on_a_full_disk_is_an_error_and_changes_nothing",
        );
        assert!(output.contains(&format!("{:?}", failure(kind))), "{output}");

        // Two MiB of bytes are no message for a failed test.
        let unchanged = file.bytes() == before;
        assert!(unchanged, "the file changed");
        // And no file half written, which would hold the secret, encrypted.
        assert_eq!(file.names().len(), usize::from(before.is_some()));
    }
}

#[tokio::test]
async fn a_write_leaves_the_file_alone_in_its_folder() {
    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    let work = file.folder.path().join("test.keyring.writing");
    for secret in [FAKE_TOKEN, OTHER_FAKE_TOKEN] {
        // What a write that a crash stopped may leave.
        std::fs::create_dir(&work).unwrap();
        std::fs::write(work.join("copy.keyring"), "cut").unwrap();
        std::fs::write(work.join(".tmpkeyring0123456789abcdef"), "cut").unwrap();

        let secret = Secret::new(secret);
        store.store(KEY, &secret).await.unwrap();
        assert_eq!(store.read(KEY).await, Ok(Some(secret)));
        assert_eq!(file.names(), ["test.keyring"]);
    }
    let mode = file.path().metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    std::fs::create_dir(&work).unwrap();
    store.delete(KEY).await.unwrap();
    assert_eq!(file.names(), ["test.keyring"]);
}

/// The test runs itself again, with the folders of the app in the environment:
/// `oo7` reads it too, and `set_var` is unsafe.
#[tokio::test]
async fn the_default_file_is_the_one_oo7_uses() {
    if let Some(folder) = std::env::var_os(CHILD_FILE) {
        let path = default_path().unwrap();
        assert_eq!(path, PathBuf::from(folder));
        // `oo7` does not tell the path it uses in the sandbox, but tells this
        // one, in a folder beside it. It opens nothing: nothing is there.
        let password = oo7::Secret::text(FAKE_PASSWORD);
        let named = file::UnlockedKeyring::open("default", Some(password));
        let named = named.await.unwrap();
        let expected = path.parent().unwrap().join("v1/default.keyring");
        assert_eq!(named.path(), Some(expected.as_path()));
        return;
    }

    let folder = tempfile::tempdir().unwrap();
    // As in the Flatpak, then without its variable.
    for (data, expected) in [
        (Some("data"), "data/keyrings/default.keyring"),
        (None, ".local/share/keyrings/default.keyring"),
    ] {
        let mut child = Command::new("env");
        child
            .env("HOME", folder.path())
            .env_remove("XDG_DATA_HOME")
            .envs(data.map(|data| ("XDG_DATA_HOME", folder.path().join(data))))
            .env(CHILD_FILE, folder.path().join(expected));
        run_again(&mut child, "the_default_file_is_the_one_oo7_uses");
    }
}

#[tokio::test]
async fn a_write_that_does_not_read_back_is_an_error_and_changes_nothing() {
    let file = TestKeyring::new(Kind::File);
    // One attribute more, which this store never writes: `oo7` does not replace
    // the item, and a search finds it first.
    let [application, service] = attributes(KEY);
    let attributes = [application, service, ("another", "attribute")];
    file.open()
        .await
        .create_item("Other", &attributes, FAKE_TOKEN, false)
        .await
        .unwrap();
    let before = file.bytes();

    let store = file.store();
    let secret = Secret::new(OTHER_FAKE_TOKEN);
    assert_eq!(store.store(KEY, &secret).await, Err(SecretError::Failed));
    assert_eq!(file.bytes(), before);
    assert_eq!(file.names(), ["test.keyring"]);

    // Disconnecting takes both away, and then all is well again.
    assert_eq!(store.delete(KEY).await, Ok(()));
    assert_eq!(store.store(KEY, &secret).await, Ok(()));
    assert_eq!(store.read(KEY).await, Ok(Some(secret)));
}

/// Far more than any call here takes.
const PATIENCE: Duration = Duration::from_secs(30);

/// The answer of a call that must not wait for what the test holds.
async fn at_once<T>(call: impl Future<Output = T>) -> T {
    let answer = tokio::time::timeout(PATIENCE, call).await;
    answer.expect("the call waits")
}

/// Makes the next call that opens the keyring file wait there: a pipe is in
/// its place. Returns the bytes of the file, for `go_on`.
fn stop_at_the_file(file: &TestKeyring) -> Vec<u8> {
    let bytes = file.bytes().unwrap();
    std::fs::remove_file(file.path()).unwrap();
    let made = Command::new("mkfifo").arg(file.path()).status();
    assert!(made.unwrap().success());
    bytes
}

/// Waits until a call, of this process or another, stopped at the file.
async fn stopped(file: &TestKeyring) -> std::fs::File {
    // `O_NONBLOCK`: with nobody at the other end, an error and no wait.
    let mut options = OpenOptions::new();
    options.write(true).custom_flags(0o4000);
    let opened = async {
        loop {
            match options.open(file.path()) {
                Ok(pipe) => break pipe,
                Err(_) => tokio::time::sleep(Duration::from_millis(1)).await,
            }
        }
    };
    at_once(opened).await
}

/// Puts the file back, and gives its bytes to the call that stopped.
fn go_on(file: &TestKeyring, mut pipe: std::fs::File, bytes: &[u8]) {
    put_back(file, bytes);
    pipe.write_all(bytes).unwrap();
}

fn put_back(file: &TestKeyring, bytes: &[u8]) {
    let whole = file.folder.path().join("whole");
    std::fs::write(&whole, bytes).unwrap();
    std::fs::rename(whole, file.path()).unwrap();
}

#[tokio::test]
async fn a_read_keeps_its_turn_to_the_end() {
    for kind in KINDS {
        let file = TestKeyring::new(kind);
        let store = file.store();
        let secret = Secret::new(FAKE_TOKEN);
        store.store(KEY, &secret).await.unwrap();

        let bytes = stop_at_the_file(&file);
        let look = async {
            let pipe = stopped(&file).await;
            let kept = store.turn.try_lock().is_err();
            go_on(&file, pipe, &bytes);
            kept
        };
        let (read, kept) = tokio::join!(store.read(KEY), look);
        assert_eq!(read, Ok(Some(secret)));
        assert!(kept);
        assert!(store.turn.try_lock().is_ok());
    }
}

#[tokio::test]
async fn a_folder_that_stays_does_not_change_the_answer() {
    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    store.store(KEY, &Secret::new(FAKE_TOKEN)).await.unwrap();

    let stuck = file.folder.path().join("test.keyring.writing/stuck");
    let mode = |mode| std::fs::set_permissions(&stuck, PermissionsExt::from_mode(mode));
    let bytes = stop_at_the_file(&file);
    let secret = Secret::new(OTHER_FAKE_TOKEN);
    let plant = async {
        let pipe = stopped(&file).await;
        // Nobody can remove it, but root.
        std::fs::create_dir(&stuck).unwrap();
        std::fs::write(stuck.join("file"), "").unwrap();
        mode(0o500).unwrap();
        go_on(&file, pipe, &bytes);
    };
    let (stored, ()) = tokio::join!(store.store(KEY, &secret), plant);
    assert_eq!(stored, Ok(()));
    assert_eq!(store.read(KEY).await, Ok(Some(secret)));
    if stuck.exists() {
        // The next write does not start before the folder is gone.
        assert!(store.delete(KEY).await.is_err());
        mode(0o700).unwrap();
        assert_eq!(store.delete(KEY).await, Ok(()));
    }
    assert_eq!(file.names(), ["test.keyring"]);
}

/// A file the call must not touch, in the folder of the write under way.
fn plant(file: &TestKeyring) -> PathBuf {
    let planted = file.folder.path().join("test.keyring.writing/.tmpkeyring");
    std::fs::write(&planted, "cut").unwrap();
    planted
}

#[tokio::test]
async fn a_write_fails_at_once_while_another_store_writes() {
    let file = TestKeyring::new(Kind::File);
    let (first, second) = (file.store(), file.store());
    first.store(KEY, &Secret::new(FAKE_TOKEN)).await.unwrap();

    let bytes = stop_at_the_file(&file);
    let secret = Secret::new(OTHER_FAKE_TOKEN);
    let meanwhile = async {
        let pipe = stopped(&file).await;
        let planted = plant(&file);
        std::fs::write(aside_of(&file), "an older one").unwrap();
        let another = Secret::new("a-third-fake-token");
        let stored = at_once(second.store(KEY, &another)).await;
        assert_eq!(stored, Err(SecretError::Failed));
        let deleted = at_once(second.delete(KEY)).await;
        assert_eq!(deleted, Err(SecretError::Failed));
        assert!(planted.exists());
        assert!(aside_of(&file).exists());
        go_on(&file, pipe, &bytes);
    };
    let (stored, ()) = tokio::join!(first.store(KEY, &secret), meanwhile);
    assert_eq!(stored, Ok(()));
    assert_eq!(second.read(KEY).await, Ok(Some(secret)));
    // Each may write again.
    assert_eq!(second.delete(KEY).await, Ok(()));
    assert_eq!(first.read(KEY).await, Ok(None));
    assert_eq!(file.names(), ["test.keyring"]);
}

#[tokio::test]
async fn a_write_elsewhere_stops_no_read() {
    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    let secret = Secret::new(FAKE_TOKEN);
    store.store(KEY, &secret).await.unwrap();

    let folder = std::fs::File::open(file.folder.path()).unwrap();
    folder.lock().unwrap();
    let read = at_once(store.read(KEY)).await;
    assert_eq!(read, Ok(Some(secret.clone())));
    let stored = at_once(store.store(KEY, &secret)).await;
    assert_eq!(stored, Err(SecretError::Failed));
    folder.unlock().unwrap();
    assert_eq!(store.store(KEY, &secret).await, Ok(()));
}

/// The test runs itself again, and kills that process in the middle of a write.
#[tokio::test]
async fn a_write_that_was_killed_does_not_stop_the_next_one() {
    if let Some(path) = std::env::var_os(CHILD_FILE) {
        let store = store_on(path.into(), Kind::File, FAKE_PASSWORD);
        let stored = store.store(KEY, &Secret::new("never-written")).await;
        panic!("it was not killed: {stored:?}");
    }

    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    let secret = Secret::new(FAKE_TOKEN);
    store.store(KEY, &secret).await.unwrap();

    let bytes = stop_at_the_file(&file);
    let name = "a_write_that_was_killed_does_not_stop_the_next_one";
    let mut child = one_test(&mut Command::new("env"), name)
        .env(CHILD_FILE, file.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pipe = stopped(&file).await;
    plant(&file);
    let other = Secret::new(OTHER_FAKE_TOKEN);
    let stored = at_once(store.store(KEY, &other)).await;
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(stored, Err(SecretError::Failed));

    drop(pipe);
    put_back(&file, &bytes);
    assert_eq!(store.read(KEY).await, Ok(Some(secret)));
    assert_eq!(store.store(KEY, &other).await, Ok(()));
    assert_eq!(store.read(KEY).await, Ok(Some(other)));
    assert_eq!(file.names(), ["test.keyring"]);
}

#[tokio::test]
async fn the_next_write_waits_for_one_whose_call_was_dropped() {
    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    store.store(KEY, &Secret::new(FAKE_TOKEN)).await.unwrap();

    let bytes = stop_at_the_file(&file);
    let dropped = Secret::new("a-third-fake-token");
    let pipe = tokio::select! {
        stored = store.store(KEY, &dropped) => panic!("it did not stop: {stored:?}"),
        pipe = stopped(&file) => pipe,
    };
    let secret = Secret::new(OTHER_FAKE_TOKEN);
    let go = async { go_on(&file, pipe, &bytes) };
    let (stored, ()) = tokio::join!(store.store(KEY, &secret), go);
    assert_eq!(stored, Ok(()));
    assert_eq!(store.read(KEY).await, Ok(Some(secret)));
}

/// Polls a call until it waits for the nth time, then drops it.
async fn drop_at_wait(nth: u32, call: impl Future<Output = Result<(), SecretError>>) {
    let mut call = std::pin::pin!(call);
    let mut waits = 0;
    poll_fn(|context| {
        if call.as_mut().poll(context).is_pending() {
            waits += 1;
            if waits < nth {
                return Poll::Pending;
            }
        }
        Poll::Ready(())
    })
    .await;
}

#[tokio::test]
async fn a_write_runs_to_its_end_when_its_call_is_dropped() {
    let file = TestKeyring::new(Kind::File);
    let store = file.store();
    for (nth, secret) in (1..=3).zip([FAKE_TOKEN, OTHER_FAKE_TOKEN, FAKE_TOKEN]) {
        let secret = Secret::new(secret);
        drop_at_wait(nth, store.store(KEY, &secret)).await;
        assert_eq!(store.read(KEY).await, Ok(Some(secret)), "{nth}");
        assert_eq!(file.names(), ["test.keyring"]);
    }
    drop_at_wait(1, store.delete(KEY)).await;
    assert_eq!(store.read(KEY).await, Ok(None));
}

/// Every event and span of every crate, on the thread that sets it: one text
/// each, with all its fields.
#[derive(Clone, Default)]
struct LogCapture(Arc<StdMutex<Vec<String>>>);

impl LogCapture {
    fn add(&self, record: impl FnOnce(&mut Fields)) {
        let mut fields = Fields(String::new());
        record(&mut fields);
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(fields.0);
    }

    /// What was logged since the last look.
    fn take(&self) -> Vec<String> {
        mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
        let _ = write!(self.0, "{}={value:?};", field.name());
    }
}

impl tracing::Subscriber for LogCapture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        self.add(|fields| span.record(fields));
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        self.add(|fields| values.record(fields));
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        self.add(|fields| event.record(fields));
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

/// What the log has after one failed call.
fn failure(kind: &str) -> [String; 1] {
    [format!("message=the keyring failed;kind={kind:?};")]
}

#[tokio::test]
async fn the_log_has_the_kind_of_a_failure_and_nothing_else() {
    for kind in KINDS {
        // The second dispatcher keeps a test running in parallel, with none, from
        // turning the events off for every thread.
        let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let log = LogCapture::default();
        let _guard = tracing::subscriber::set_default(log.clone());

        let file = TestKeyring::new(kind);
        let store = file.store();
        let secret = Secret::new(FAKE_TOKEN);
        assert_eq!(store.store(KEY, &secret).await, Ok(()));
        assert_eq!(store.read(KEY).await, Ok(Some(secret.clone())));
        assert_eq!(store.delete(KEY).await, Ok(()));
        assert_eq!(store.read(KEY).await, Ok(None));
        assert_eq!(log.take(), [""; 0]);

        let other = "wrong secret, or one damaged item";
        store.store(KEY, &secret).await.unwrap();
        let wrong = file.store_with("another-fake-password");
        assert!(wrong.read(KEY).await.is_err());
        assert_eq!(log.take(), failure(other));

        let stored = wrong.store(KEY, &secret).await;
        if kind == Kind::File {
            assert_eq!(stored, Ok(()));
            let message = "the keyring file cannot be read, and a new one took its place";
            let replaced = |kind| [format!("message={message};kind={kind:?};")];
            assert_eq!(log.take(), replaced(other));
            std::fs::write(file.path(), "").unwrap();
            assert_eq!(wrong.delete(KEY).await, Ok(()));
            assert_eq!(log.take(), replaced("damaged file"));
            std::fs::create_dir(aside_of(&file)).unwrap();
            assert!(wrong.delete(KEY).await.is_err());
            assert_eq!(log.take(), failure("the file set aside stays"));
            let folder = std::fs::File::open(file.folder.path()).unwrap();
            folder.lock().unwrap();
            assert!(at_once(store.store(KEY, &secret)).await.is_err());
            assert_eq!(log.take(), failure("another write is under way"));
        } else {
            assert!(stored.is_err());
            assert_eq!(log.take(), failure(other));
            assert!(wrong.delete(KEY).await.is_err());
            assert_eq!(log.take(), failure(other));
        }

        std::fs::write(file.path(), "").unwrap();
        assert!(store.read(KEY).await.is_err());
        assert_eq!(log.take(), failure("damaged file"));
    }
}
