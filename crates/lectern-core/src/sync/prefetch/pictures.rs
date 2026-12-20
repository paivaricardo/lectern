// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The images of one item, and the cache folder they go to.
//!
//! **Every address, every time.** The library keeps the images of an item as
//! a whole: its cover and the images of its text are pending until
//! [`fetched`](images::fetched) says that nothing is left to try. So each try
//! asks the cache for every address of the item, the ones it has included:
//! that makes no request, and it is the only thing that makes an image new for
//! [`ImageCache::retain`](crate::content::images::ImageCache::retain), so
//! that the next cleaning keeps it. An image that never comes (a 404) is asked
//! again as long as another of the same article waits, and costs nothing.
//!
//! **A host that does not answer is asked once.** At the first timeout, or
//! failure to connect or to resolve the name, the other images of the item
//! on the same host are left for the next try, which the failure has already
//! postponed: one mute host would hold the cycle for a timeout of each image,
//! and an article with sixty of them for an hour. Another host is not
//! spared.
//!
//! **Each try begins at another image.** What is left for the next try must
//! get there: if the list began at the same image every time, one that never
//! answers would be the first asked, and silence its host, in every try, and
//! the good ones of that host would never be. So the list begins where the
//! count of the failed tries says, `attempts` places on, and goes round: in as
//! many tries as there are images each of them was the first.
//!
//! **A full disk stops the images.** [`ContentError::Io`] says nothing of the
//! image, and the next ones fail as this one did, so the cycle ends its images
//! there, and the item is not charged a try.
//!
//! **A lost cache.** The library cannot see the files, and takes the images as
//! downloaded once it is told so. When the folder is lost (the user deleted
//! it, or the library came from another computer), the library has to be told
//! to download them all again, which [`images::refetch_all`] does and which
//! gives back every attempt and every wait. So it is done once for each loss,
//! and not for each cycle that finds the folder missing, which the first
//! download would mend: a cycle in which every download fails would begin
//! again for ever. The folder holds a marker, written right after the call;
//! a folder without it is a loss. The call comes before any download of the
//! session, with none in flight, and before an open article downloads one:
//! every download of the [`Prefetcher`] waits for it.
//!
//! The session remembers that it called it, so that a marker that cannot be
//! written (a full disk) is tried again, and the library is told once.
//! A folder lost while the app runs is found by the next session.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use jiff::SignedDuration;
use url::Url;

use super::policy::{decide_image, does_not_answer, kind, Decision};
use super::{later, Arrival, Flags, Prefetcher};
use crate::content::ContentError;
use crate::library::images::{self, Unfetched};
use crate::library::LibraryError;
use crate::sync::SyncError;

/// The name of the marker in the folder of the cache. It is not the name of
/// any image, so the cache never touches it.
const MARKER: &str = ".lectern-cache";

/// The host and the port of an address, if it has a host.
fn host_of(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    let port = url.port_or_known_default()?;
    Some(format!("{}:{port}", url.host_str()?))
}

/// The addresses of an item, beginning `attempts` places on and going round:
/// each try asks the same ones, in another order.
fn begun_at(addresses: &[String], attempts: u32) -> impl Iterator<Item = &String> {
    let first = usize::try_from(attempts)
        .unwrap_or_default()
        .checked_rem(addresses.len())
        .unwrap_or_default();
    let (before, from) = addresses.split_at(first);
    from.iter().chain(before)
}

/// What the work for the images of an item came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// Every image is there, or cannot be had.
    Done,
    /// Some failed in a way that may pass: the item waits.
    Postponed,
    /// The cycle's images were stopped before this item was tried.
    Left,
    /// The folder could not be written.
    Stopped(io::ErrorKind),
    /// The library failed.
    Fatal(LibraryError),
}

impl Prefetcher {
    /// Downloads the images of `item`, and tells the library how it went.
    pub(super) async fn pictures(&self, item: Unfetched, flags: &Flags) -> End {
        if let Err(error) = self.ensure_cache().await {
            return flags.stop_images(&error);
        }
        let mut wait: Option<SignedDuration> = None;
        // Whether an image of the item was not in the cache and is now: only
        // that is news for whoever shows the item.
        let mut came = false;
        // The hosts that did not answer: asking each of their images would
        // hold the cycle, one timeout after the other.
        let mut silent = HashSet::new();
        for address in begun_at(&item.addresses, item.attempts) {
            if flags.images_stopped.load(Ordering::Relaxed) {
                return End::Left;
            }
            let host = host_of(address);
            if host.as_ref().is_some_and(|host| silent.contains(host)) {
                continue;
            }
            let there = flags.listens() && self.here(address).await;
            match self.cache.download(address).await {
                Ok(_) => came |= !there && flags.listens(),
                Err(ContentError::Io(kind)) => {
                    return flags.stop_images(&SyncError::Content(ContentError::Io(kind)));
                }
                Err(error) => {
                    tracing::debug!(%error, "an image could not be downloaded");
                    if let (true, Some(host)) = (does_not_answer(&error), host) {
                        silent.insert(host);
                    }
                    if let Decision::Retry(longer) = decide_image(kind(&error), item.attempts) {
                        wait = wait.max(Some(longer));
                    }
                }
            }
        }
        let id = item.id;
        let end = self.pictures_told(item, wait).await;
        if came && matches!(end, End::Done | End::Postponed) {
            flags.arrive(id, Arrival::Images);
        }
        end
    }

    /// Whether the image at `address` is in the cache already. Never goes to
    /// the network; a file that cannot be read is not there.
    async fn here(&self, address: &str) -> bool {
        matches!(self.cache.find(address).await, Ok(Some(_)))
    }

    /// Tells the library how it went for `item`: nothing is left to try, or
    /// it waits as long as `wait`.
    pub(super) async fn pictures_told(&self, item: Unfetched, wait: Option<SignedDuration>) -> End {
        let now = self.now();
        let saved = self
            .library
            .call(move |connection| match wait {
                None => images::fetched(connection, &item),
                Some(wait) => images::postpone(connection, &item, later(now, wait)),
            })
            .await;
        match (saved, wait) {
            (Err(error), _) => End::Fatal(error),
            (Ok(()), None) => End::Done,
            (Ok(()), Some(_)) => End::Postponed,
        }
    }

    /// Calls [`images::refetch_all`] once for each loss of the cache folder,
    /// and leaves the folder with its marker, before the first download.
    /// Concurrent callers wait for the one that does it.
    pub(super) async fn ensure_cache(&self) -> Result<(), SyncError> {
        let session = &self.session;
        session
            .checked
            .get_or_try_init(|| async {
                if self.marked().await? {
                    return Ok(());
                }
                session
                    .refetched
                    .get_or_try_init(|| async {
                        self.library
                            .call(|connection| images::refetch_all(connection))
                            .await
                            .map_err(SyncError::from)
                    })
                    .await?;
                self.write_marker().await
            })
            .await
            .map(|&()| ())
    }

    /// Whether the folder of the cache holds the marker.
    async fn marked(&self) -> Result<bool, SyncError> {
        let marker = self.cache_folder.join(MARKER);
        let found = tokio::task::spawn_blocking(move || marker.try_exists())
            .await
            .unwrap_or(Err(io::ErrorKind::Other.into()));
        found.map_err(|error| SyncError::Content(ContentError::Io(error.kind())))
    }

    /// Creates the folder with the marker in it.
    async fn write_marker(&self) -> Result<(), SyncError> {
        let folder = PathBuf::clone(&self.cache_folder);
        let written = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&folder)?;
            std::fs::write(folder.join(MARKER), b"Lectern's cache of images.\n")
        })
        .await
        .unwrap_or(Err(io::ErrorKind::Other.into()));
        written.map_err(|error| SyncError::Content(ContentError::Io(error.kind())))
    }
}

#[cfg(test)]
mod tests {
    use super::{begun_at, host_of};

    #[test]
    fn each_try_begins_at_another_image_and_goes_round() {
        let list: Vec<String> = ["a", "b", "c"].map(str::to_owned).to_vec();
        let order = |attempts| {
            begun_at(&list, attempts)
                .map(String::as_str)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(0), ["a", "b", "c"]);
        assert_eq!(order(1), ["b", "c", "a"]);
        assert_eq!(order(2), ["c", "a", "b"]);
        assert_eq!(order(3), ["a", "b", "c"]);
        assert_eq!(order(4), ["b", "c", "a"]);
        assert_eq!(order(u32::MAX - 1), ["c", "a", "b"]);
        let one = ["a".to_owned()];
        assert_eq!(begun_at(&one, 5).count(), 1);
        assert_eq!(begun_at(&[], 5).count(), 0);
    }

    #[test]
    fn a_host_is_told_by_its_name_and_its_port() {
        let host = |address| host_of(address);
        assert_eq!(
            host("https://a.example/1.png"),
            host("https://a.example/2.png")
        );
        assert_eq!(
            host("https://a.example/1.png"),
            host("https://a.example:443/x")
        );
        assert_ne!(
            host("https://a.example/1.png"),
            host("https://b.example/1.png")
        );
        assert_ne!(
            host("http://a.example:81/1.png"),
            host("http://a.example:82/1.png")
        );
        assert_eq!(host("not an address"), None);
        assert_eq!(host("data:image/png;base64,AAAA"), None);
    }
}
