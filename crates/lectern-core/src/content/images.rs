// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The images of the articles, kept on disk to read offline: the reader
//! makes no request, so an image it shows is in this cache or is not shown.
//! Written by TAR-042.
//!
//! An [`ImageCache`] is a folder the caller gives, with one file for each
//! image, and everything in it can be downloaded again: deleting the folder,
//! even while Lectern runs, loses nothing else. Which images to download, and
//! when to try again, is the prefetch's decision (TAR-059); which are still
//! used, the library's, which [`ImageCache::retain`] is told.
//!
//! **Running it.** No call but [`ImageCache::new`] blocks: each does its work
//! on the disk in tokio's threads for blocking work. They need a tokio
//! runtime with I/O and time on, as the API client does.
//!
//! **The address** goes into every call as the article has it. Two addresses
//! are the same image when [`Url`] writes them the same, without their
//! fragments: the case of the host, the default port and a space written as
//! `%20` make no difference; the scheme, the case of the path and the query
//! do. The file's name is the SHA-256 of that, which no caller needs to know:
//! whoever has an address asks [`ImageCache::find`] for it.
//!
//! **The type** is read from the first bytes of the file, when it comes and
//! when it is found, and not stored: servers are wrong about it too often.
//! Only what the reader can show is kept: PNG, JPEG, GIF, WebP, AVIF, JPEG
//! XL, BMP, ICO and SVG.
//!
//! **An article chooses the addresses**, and nothing checks where they lead:
//! one can make Lectern send a GET to this computer or to the local network,
//! as a browser does for any `<img>`. The answer goes nowhere but into the
//! cache, and only if it is an image.
//!
//! **An SVG is kept as it came**, and can hold scripts and addresses of other
//! sites. An `<img>` runs none and loads none, so the reader (Stage 4) shows
//! an image only there: never inside the article's own HTML, in a frame or an
//! `<object>`, or as a page by itself.

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write as _};
use std::fs::{self, DirEntry, File, Metadata};
use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, SystemTime};

use reqwest::{Client, ClientBuilder};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use url::Url;

use super::{download, ContentError};
use crate::reader::assets::open_inside;
use crate::reader::page;
use crate::reader::scheme::ImageId;

/// The types a download accepts. Some servers convert an image to AVIF or
/// WebP, which are smaller, only for who names them.
const ACCEPT_IMAGE: &str = "image/avif,image/webp,image/*,*/*;q=0.8";

/// The largest image the cache keeps: 20 MiB, room for a photo as it left
/// the camera or a long animation. It is in memory while it comes.
const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;

/// The folder, inside the cache's, of the images being written.
const PARTIAL: &str = "partial";

/// How long a file is new, and [`ImageCache::retain`] leaves it alone.
const NEW_FOR: Duration = Duration::from_hours(1);

/// How much of an image its type is read from: an SVG can have a long
/// comment or DOCTYPE before its root element.
const HEAD_BYTES: usize = 8 * 1024;

/// The images of the articles, kept in a folder of their own.
///
/// Cheap to clone: every clone has the same HTTP client, whose connections
/// it reuses, and waits for the same downloads. Build one and clone it.
#[derive(Clone)]
pub struct ImageCache {
    folder: Arc<Path>,
    http: Client,
    turns: Turns,
    files: Files,
}

/// The downloads under way, by the name of their file. Each holds a lock
/// while it lasts, and an entry whose lock nobody has any more is dropped by
/// the next download.
type Turns = Arc<Mutex<HashMap<String, Weak<AsyncMutex<()>>>>>;

/// Held, in the threads for blocking work, while a file is put in its place,
/// is found by a download, or is checked and removed by a cleaning: without
/// it, a cleaning could take a file just after a download counted on it.
type Files = Arc<Mutex<()>>;

/// An image in the cache.
#[derive(Clone, PartialEq, Eq)]
pub struct CachedImage {
    /// Its file, only to be read. It has all that the server sent, and stays
    /// so while it is open, even if the image is removed or downloaded again
    /// meanwhile.
    pub path: PathBuf,
    /// What its bytes say it is, such as `image/png`, whatever the server
    /// said.
    pub media_type: &'static str,
}

// Neither the folder, which names the user, nor the file goes into the
// output.
impl fmt::Debug for ImageCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageCache").finish_non_exhaustive()
    }
}

impl fmt::Debug for CachedImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CachedImage")
            .field("media_type", &self.media_type)
            .finish_non_exhaustive()
    }
}

impl ImageCache {
    /// The cache in `folder`, which is for it alone. The folder is not
    /// touched: the first download creates it.
    ///
    /// This one blocks, for some milliseconds: the HTTP client reads the
    /// system's certificates.
    pub fn new(folder: impl Into<PathBuf>) -> Result<Self, ContentError> {
        Self::with_http(folder, download::builder(ACCEPT_IMAGE))
    }

    /// The cache in `folder` whose HTTP client `http` builds.
    fn with_http(folder: impl Into<PathBuf>, http: ClientBuilder) -> Result<Self, ContentError> {
        Ok(Self {
            folder: folder.into().into(),
            http: http.build().map_err(|_| ContentError::Setup)?,
            turns: Turns::default(),
            files: Files::default(),
        })
    }

    /// Downloads the image at `address`, unless it is already here, and
    /// returns it.
    ///
    /// Two calls for the same image at once make one request: the second
    /// waits for the first, and tries by itself if that one failed. A request
    /// takes 60 s at most, and is made once: there is no second try after a
    /// 429 or a 5xx.
    ///
    /// Dropping the future stops the download, and nothing is kept; only an
    /// image already being written still gets to the disk.
    ///
    /// An image already here is new again for [`retain`](Self::retain).
    ///
    /// Only what came to its end is kept. An answer that gives no length and
    /// is cut by a closed connection looks like one that ended, though, and
    /// what came of it is kept, if it begins as an image. A server that
    /// compresses the image, when the request asks it not to, is refused as
    /// one that sent something else.
    ///
    /// # When to try again
    ///
    /// **Never** after an error that is for good:
    ///
    /// - [`ContentError::NotWebAddress`];
    /// - [`ContentError::TooLarge`]: over 20 MiB;
    /// - [`ContentError::TooManyPixels`]: its header says it has more pixels
    ///   than the reader can draw
    ///   ([`MAX_IMAGE_PIXELS`](crate::reader::page::MAX_IMAGE_PIXELS)), and it is
    ///   not kept;
    /// - [`ContentError::Status`] with a 404 or a 410.
    ///
    /// **A few times, on different days**, and then never, after one that is
    /// most often for good, but may be of the moment:
    ///
    /// - [`ContentError::NotImage`]: the server sent something else, whatever
    ///   it calls it. But the Wi-Fi of a hotel answers every `http` address
    ///   with its login page, and a server in trouble with an empty 200: one
    ///   bad hour must not give up every image;
    /// - [`ContentError::Status`] with any other 4xx, such as the 403 of a
    ///   site that refuses Lectern for now, or the 407 of a proxy.
    ///
    /// **Again**, after the others:
    ///
    /// - [`ContentError::Request`], and [`ContentError::Status`] with anything
    ///   but a 4xx, or with a 408, a 425 or a 429, which ask for a later try.
    ///   A site that is gone for ever also looks like this, so the caller
    ///   waits longer after each try;
    /// - [`ContentError::Io`]: the image could not be written. It says nothing
    ///   of the image, and the next ones may fail too, as on a full disk.
    pub async fn download(&self, address: &str) -> Result<CachedImage, ContentError> {
        let url = image_address(address).ok_or(ContentError::NotWebAddress)?;
        let name = file_name(&url);
        let _turn = self.turn(&name).await;
        let (path, files) = (self.folder.join(&name), Arc::clone(&self.files));
        let kept = on_disk(move || {
            let _held = hold(&files);
            let image = open(path)?;
            if let Some(image) = &image {
                // Best effort: the image is here all the same.
                let _ = renew(&image.path);
            }
            Ok(image)
        });
        // A file that cannot be read is like one that is not there: the new
        // one takes its place.
        if let Ok(Some(image)) = kept.await {
            return Ok(image);
        }
        let (body, media_type) = fetch(&self.http, url, MAX_IMAGE_BYTES).await?;
        tracing::debug!(bytes = body.len(), media_type, "downloaded an image");
        // A file of a few kilobytes can say that it is sixteen thousand pixels
        // on each side, and drawing it takes gigabytes (the review of
        // TAR-075): it is not kept. The size is read from the header and the
        // file is not decoded.
        let head = body.get(..page::HEAD_BYTES).unwrap_or(&body);
        if let Ok(Some((width, height))) = page::image_size(head) {
            if u64::from(width) * u64::from(height) > page::MAX_IMAGE_PIXELS {
                return Err(ContentError::TooManyPixels {
                    limit: page::MAX_IMAGE_PIXELS,
                });
            }
        }
        let (folder, files) = (Arc::clone(&self.folder), Arc::clone(&self.files));
        let path = on_disk(move || store(&folder, &files, &name, &body)).await?;
        Ok(CachedImage { path, media_type })
    }

    /// The image at `address`, if it is here; this never goes to the network.
    ///
    /// `None` also when `address` is not one an image can have, and when the
    /// file does not begin as an image (it is empty, say), which the next
    /// [`download`](Self::download) mends. Damage further on is not noticed.
    ///
    /// This does not make the image new for [`retain`](Self::retain), so it
    /// is for who shows an image. Who wants to keep one for an article, as
    /// the prefetch does, asks [`download`](Self::download) for it, also when
    /// it is here: that makes no request.
    pub async fn find(&self, address: &str) -> Result<Option<CachedImage>, ContentError> {
        let Some(url) = image_address(address) else {
            return Ok(None);
        };
        let path = self.folder.join(file_name(&url));
        on_disk(move || open(path)).await
    }

    /// The image whose file is called `id`, the name that [`id_of`] gives an
    /// address: what the reader's `lectern://image/<id>` asks for, so that the
    /// address of the source never goes into the page. `None` when there is
    /// no such file, or it does not begin as an image, as for
    /// [`find`](Self::find).
    pub async fn find_id(&self, id: &ImageId) -> Result<Option<CachedImage>, ContentError> {
        let path = self.folder.join(id.as_str());
        on_disk(move || open(path)).await
    }

    /// Removes every image but those of `used`, the addresses that the
    /// library still cites, and what a crash left half written. It touches
    /// nothing else in the folder.
    ///
    /// **An empty `used` empties the cache**, but for what is new. That is
    /// right for an empty library, and it is also what a caller's mistake
    /// would do: a list that could not be read is an error, never an empty
    /// list.
    ///
    /// **No article is stored between the reading of the list and the end of
    /// this call.** The list does not have what such an article cites, and an
    /// old image of it, left by an article deleted before, is safe only once
    /// [`download`](Self::download) was asked for it. If this call gets there
    /// first, the image is downloaded again, or lost with a site that is
    /// gone. So the caller cleans before a sync starts, and never while a
    /// deletion can be undone.
    ///
    /// What was less than an hour old when the call started stays. The age
    /// counts from when the image was written or last asked of
    /// [`download`](Self::download), so downloads can go on meanwhile, and
    /// none loses the image it was just given. A file from the future (the
    /// clock went back) counts from now on. When the clock jumps ahead, a new
    /// image can be taken for an old one.
    ///
    /// A file that cannot be removed does not stop the others: the first
    /// error comes back after all were tried. Once it begins, it goes to the
    /// end, even if the future is dropped. With 100,000 addresses and as many
    /// images it takes less than a second, and some seconds if it has to
    /// remove them all.
    pub async fn retain(&self, used: Vec<String>) -> Result<(), ContentError> {
        let (folder, files) = (Arc::clone(&self.folder), Arc::clone(&self.files));
        // Once, and not for each file: the computer may be suspended meanwhile,
        // and every image be hours older when it wakes up.
        let now = SystemTime::now();
        on_disk(move || {
            let used: HashSet<String> = used
                .iter()
                .filter_map(|address| image_address(address))
                .map(|url| file_name(&url))
                .collect();
            let remove_old = |file: &DirEntry| {
                let path = file.path();
                let _held = hold(&files);
                if is_old(&path, now)? {
                    fs::remove_file(path)?;
                }
                Ok(())
            };
            let images = for_each_file(&folder, is_image, |name, file, _| {
                if used.contains(name) {
                    Ok(())
                } else {
                    remove_old(file)
                }
            });
            let leftovers = for_each_file(&folder.join(PARTIAL), is_partial, |_, file, _| {
                remove_old(file)
            });
            images.and(leftovers)
        })
        .await
    }

    /// The bytes of all the images together.
    pub async fn size(&self) -> Result<u64, ContentError> {
        let folder = Arc::clone(&self.folder);
        on_disk(move || {
            let mut size = 0;
            for_each_file(&folder, is_image, |_, _, metadata| {
                size += metadata.len();
                Ok(())
            })?;
            Ok(size)
        })
        .await
    }

    /// Waits until no other download of the image called `name` is under
    /// way, and holds back the next ones until the answer is dropped.
    async fn turn(&self, name: &str) -> OwnedMutexGuard<()> {
        let turn = {
            let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
            turns.retain(|_, turn| turn.strong_count() > 0);
            let turn = turns.get(name).and_then(Weak::upgrade).unwrap_or_default();
            turns.insert(name.to_owned(), Arc::downgrade(&turn));
            turn
        };
        turn.lock_owned().await
    }
}

/// Downloads the image at `url`, at most `limit` bytes of it, and says what
/// it is.
async fn fetch(
    http: &Client,
    url: Url,
    limit: usize,
) -> Result<(Vec<u8>, &'static str), ContentError> {
    let response = download::get(http, url).await?;

    // What the server calls an image may not be one, and what it has no name
    // for may be: the bytes decide below. Anything else is refused at once.
    let other_type = download::declared_type(response.headers())
        .filter(|media_type| !media_type.starts_with("image/"));
    if other_type
        .as_ref()
        .is_some_and(|media_type| !media_type.ends_with("/octet-stream"))
    {
        return Err(ContentError::NotImage(other_type));
    }

    let body = download::body(response, limit).await?;
    match media_type(&body) {
        Some(media_type) => Ok((body, media_type)),
        None => Err(ContentError::NotImage(other_type)),
    }
}

/// Runs `work` on one of tokio's threads for blocking work. Its error keeps
/// only the kind.
async fn on_disk<T, F>(work: F) -> Result<T, ContentError>
where
    F: FnOnce() -> io::Result<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        // The work never panics: only a runtime that is shutting down drops it.
        .unwrap_or_else(|_| Err(io::ErrorKind::Other.into()))
        .map_err(|error| ContentError::Io(error.kind()))
}

/// Opens the file at `path`; `None` when there is none, or when what is there
/// is not a file. The cache never puts anything else there, and it must not be
/// opened: a link could lead to a file of the user's, and a FIFO could keep
/// the caller waiting for ever. The check is made on the open handle, as
/// [`open_inside`] does for every file the core opens for a stranger's name.
fn open_file(path: &Path) -> io::Result<Option<File>> {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => open_inside(folder, Path::new(name)),
        _ => Ok(None),
    }
}

/// The image in the file at `path`; `None` when there is no file, or it does
/// not begin as an image.
fn open(path: PathBuf) -> io::Result<Option<CachedImage>> {
    let Some(file) = open_file(&path)? else {
        return Ok(None);
    };
    let mut head = Vec::new();
    file.take(HEAD_BYTES as u64).read_to_end(&mut head)?;
    Ok(media_type(&head).map(|media_type| CachedImage { path, media_type }))
}

/// Holds the files of the cache until the answer is dropped (see [`Files`]).
fn hold(files: &Mutex<()>) -> MutexGuard<'_, ()> {
    files.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes an image called `name` in `folder`, whole or not at all, in place
/// of the one already there, and returns its path.
///
/// It goes to a file of its own in [`PARTIAL`] first, and then, by a rename,
/// to its place: a crash, a power cut or a full disk leaves at most that
/// file, which nobody reads. The sync comes before the rename, or a power
/// cut could leave the name with no bytes.
fn store(folder: &Path, files: &Mutex<()>, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let partial = folder.join(PARTIAL);
    fs::create_dir_all(&partial)?;
    // Another Lectern may be writing the same image, and in a sandbox both
    // can have the same process ID, so the name is random: std seeds each
    // `RandomState` from the system.
    let random = RandomState::new().build_hasher().finish();
    let partial = partial.join(format!("{name}-{random:016x}"));
    let path = folder.join(name);
    let stored = write(&partial, bytes).and_then(|()| {
        let _held = hold(files);
        fs::rename(&partial, &path)
    });
    if stored.is_err() {
        // Best effort: what stays is a leftover, for `retain`.
        let _ = fs::remove_file(&partial);
    }
    stored.map(|()| path)
}

/// Writes a new file and waits for it to reach the disk.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Whether the file at `path` was no longer new at `now`, when the cleaning
/// started. One from after that came meanwhile, or was written before the
/// clock went back, nobody knows when, so it counts as written now: neither a
/// new one is taken for old, nor an old one for new until the clock gets
/// there again.
fn is_old(path: &Path, now: SystemTime) -> io::Result<bool> {
    if let Ok(age) = now.duration_since(fs::metadata(path)?.modified()?) {
        Ok(age >= NEW_FOR)
    } else {
        renew(path)?;
        Ok(false)
    }
}

/// Makes the file at `path` as new as one just written.
fn renew(path: &Path) -> io::Result<()> {
    match open_file(path)? {
        Some(file) => file.set_modified(SystemTime::now()),
        None => Ok(()),
    }
}

/// Calls `each` for every file in `folder` whose name `is_own` takes for one
/// of the cache's. No folder has no files, and one that goes away meanwhile
/// is no error. Any other error does not stop the rest, and the first comes
/// back in the end.
fn for_each_file(
    folder: &Path,
    is_own: impl Fn(&str) -> bool,
    mut each: impl FnMut(&str, &DirEntry, &Metadata) -> io::Result<()>,
) -> io::Result<()> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    let mut result = Ok(());
    for entry in entries {
        let done = entry.and_then(|entry| {
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| is_own(name)) else {
                return Ok(());
            };
            let metadata = entry.metadata()?;
            if !metadata.is_file() {
                return Ok(());
            }
            each(name, &entry, &metadata)
        });
        match done {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            done => result = result.and(done),
        }
    }
    result
}

/// Whether `name` is one that [`file_name`] gives: what an
/// [`ImageId`] holds.
pub(crate) fn is_image(name: &str) -> bool {
    is_hexadecimal(name, 64)
}

/// Whether `name` is one that [`store`] gives to a file in [`PARTIAL`].
fn is_partial(name: &str) -> bool {
    name.split_once('-')
        .is_some_and(|(image, random)| is_image(image) && is_hexadecimal(random, 16))
}

/// Whether `text` is a number of `digits` digits in lower case hexadecimal.
fn is_hexadecimal(text: &str, digits: usize) -> bool {
    text.len() == digits
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The address the cache knows the image at `address` by: as [`Url`] writes
/// it, without its fragment, which no server sees; `None` when it is not an
/// `http` or `https` one.
fn image_address(address: &str) -> Option<Url> {
    let mut url = Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

/// The name of the file of the image at `address`, the one [`ImageCache`]
/// keeps it in: 64 digits of lower case hexadecimal, the SHA-256 of the address
/// as [`Url`] writes it. `None` when `address` is not an `http` or `https` one.
/// It is the whole of [`ImageId`](crate::reader::scheme::ImageId): the id is the
/// name, and [`ImageCache::find_id`] asks for it.
pub(crate) fn id_of(address: &str) -> Option<String> {
    image_address(address).map(|url| file_name(&url))
}

/// The name of the file of the image at `url`, which [`image_address`] gave:
/// the SHA-256 of the address, in hexadecimal.
fn file_name(url: &Url) -> String {
    let mut name = String::new();
    for byte in Sha256::digest(url.as_str()) {
        // Writing to a `String` does not fail.
        let _ = write!(name, "{byte:02x}");
    }
    name
}

/// The media type of the image that begins with `bytes`, or `None` when it
/// is not one the reader can show.
///
/// The formats are those `WebKitGTK` reads in the GNOME 51 runtime. Only the
/// first [`HEAD_BYTES`] count, so that a whole image and its head always get
/// the same answer.
pub(crate) fn media_type(bytes: &[u8]) -> Option<&'static str> {
    let head = bytes.get(..HEAD_BYTES).unwrap_or(bytes);
    match head {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        // Bare, or in a container.
        [0xff, 0x0a, ..] | [0, 0, 0, 12, b'J', b'X', b'L', b' ', b'\r', b'\n', 0x87, b'\n', ..] => {
            Some("image/jxl")
        }
        [0, 0, 1, 0, ..] => Some("image/x-icon"),
        [a, b, c, d, b'f', b't', b'y', b'p', brands @ ..]
            if has_avif_brand(brands, u32::from_be_bytes([*a, *b, *c, *d])) =>
        {
            Some("image/avif")
        }
        // "BM" could begin a text, so the size of the second header, one of a
        // few, counts too.
        [b'B', b'M', rest @ ..]
            if matches!(
                rest.get(12..16),
                Some([12 | 40 | 52 | 56 | 64 | 108 | 124, 0, 0, 0])
            ) =>
        {
            Some("image/bmp")
        }
        _ if is_svg(head) => Some("image/svg+xml"),
        _ => None,
    }
}

/// Whether an ISO media file is an AVIF: `brands` is what follows the name
/// of its first box, `size` bytes long, and lists the brands in fours.
/// `avif` may be the major one, or come after a general one such as `mif1`.
fn has_avif_brand(brands: &[u8], size: u32) -> bool {
    // The size counts itself and the name of the box.
    let length = usize::try_from(size)
        .unwrap_or(usize::MAX)
        .saturating_sub(8);
    brands
        .get(..length)
        .unwrap_or(brands)
        .as_chunks()
        .0
        .iter()
        .any(|brand| matches!(brand, b"avif" | b"avis"))
}

/// Whether `text` is an XML document whose root element is `svg`, with a
/// prefix or without: some tools write `<ns0:svg>`.
fn is_svg(text: &[u8]) -> bool {
    svg_root_tag(text).is_some()
}

/// The text of an SVG from the `<` of its root element on, which is where its
/// start tag, and its `width` and `height`, begin; `None` when `text` is not
/// an XML document whose root is `svg` (see [`is_svg`]).
pub(crate) fn svg_root_tag(text: &[u8]) -> Option<&[u8]> {
    let tag = root_tag(text)?;
    let name = root_name(tag)?;
    (name.rsplit(|byte| *byte == b':').next() == Some(b"svg")).then_some(tag)
}

/// The name of the element that starts `tag`, which begins with its `<`.
fn root_name(tag: &[u8]) -> Option<&[u8]> {
    let tag = tag.strip_prefix(b"<")?;
    let end = tag
        .iter()
        .position(|byte| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/'))?;
    tag.get(..end)
}

/// `text` from the `<` of its root element, past the byte order mark, the
/// declaration, the comments and the DOCTYPE.
fn root_tag(text: &[u8]) -> Option<&[u8]> {
    let mut rest = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    loop {
        rest = rest.trim_ascii_start();
        rest = if rest.starts_with(b"<!--") {
            after(rest, b"-->")?
        } else if rest.starts_with(b"<?") {
            after(rest, b"?>")?
        } else if rest.starts_with(b"<!DOCTYPE") {
            after_doctype(rest)?
        } else {
            rest.strip_prefix(b"<")?;
            return Some(rest);
        }
    }
}

/// What follows the DOCTYPE that `text` begins with. It can hold a subset in
/// brackets, as Illustrator writes, whose comments and quoted values may have
/// a `>` or a `]`.
fn after_doctype(mut text: &[u8]) -> Option<&[u8]> {
    let mut in_subset = false;
    loop {
        text = match text {
            [b'<', b'!', b'-', b'-', ..] => after(text, b"-->")?,
            [b'"', rest @ ..] => after(rest, b"\"")?,
            [b'\'', rest @ ..] => after(rest, b"'")?,
            [b'>', rest @ ..] if !in_subset => return Some(rest),
            [byte, rest @ ..] => {
                match byte {
                    b'[' => in_subset = true,
                    b']' => in_subset = false,
                    _ => {}
                }
                rest
            }
            [] => return None,
        };
    }
}

/// What follows the first `end` in `text`.
fn after<'a>(text: &'a [u8], end: &[u8]) -> Option<&'a [u8]> {
    let at = text.windows(end.len()).position(|window| window == end)?;
    text.get(at + end.len()..)
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt as _;
    use std::pin::pin;
    use std::process::Command;
    use std::sync::Barrier;
    use std::thread;

    use mockito::{Matcher, Server};
    use tempfile::TempDir;
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
    use tokio::time::{timeout, Instant};

    use super::*;
    use crate::net::{RequestFailure, USER_AGENT};
    use crate::testing::LogCapture;

    /// The name of the file of the image at `address`.
    fn name(address: &str) -> Option<String> {
        image_address(address).map(|url| file_name(&url))
    }

    // --- The name of an image -----------------------------------------------

    /// The hash is `sha256sum`'s. With another rule, every image kept so far
    /// would be downloaded again, and the old files would stay for ever.
    #[test]
    fn an_image_is_named_by_the_sha_256_of_its_address() {
        assert_eq!(
            name("https://example.org/Photos/a.png?w=640&h=480").as_deref(),
            Some("e1df042e7f46baff944f0ed083fb1a189c140e041de25e665990051f79ef0734")
        );
    }

    #[test]
    fn addresses_of_the_same_image_have_one_name() {
        let same = name("https://example.org/Photos/a%20b.png?w=1&h=2");
        assert!(same.is_some());
        for address in [
            "https://example.org/Photos/a%20b.png?w=1&h=2#top",
            "https://example.org/Photos/a%20b.png?w=1&h=2#",
            "https://example.org:443/Photos/a%20b.png?w=1&h=2",
            "HTTPS://Example.ORG/Photos/a%20b.png?w=1&h=2",
            "https://example.org/Photos/a b.png?w=1&h=2",
            "https://example.org/x/../Photos/./a%20b.png?w=1&h=2",
            "  https://example.org/Photos/a%20b.png?w=1&h=2\n",
        ] {
            assert_eq!(name(address), same, "{address}");
        }
    }

    #[test]
    fn addresses_of_other_images_have_other_names() {
        let one = name("https://example.org/Photos/a.png?w=1&h=2");
        for address in [
            "http://example.org/Photos/a.png?w=1&h=2",
            "https://www.example.org/Photos/a.png?w=1&h=2",
            "https://example.org:8443/Photos/a.png?w=1&h=2",
            "https://example.org/photos/a.png?w=1&h=2",
            "https://example.org/Photos/a.png?h=2&w=1",
            "https://example.org/Photos/a.png",
        ] {
            assert!(name(address).is_some(), "{address}");
            assert_ne!(name(address), one, "{address}");
        }
    }

    #[test]
    fn only_a_web_address_has_a_name() {
        for address in [
            "ftp://example.org/a.png",
            "file:///etc/passwd",
            "data:image/png;base64,iVBORw0KGgo=",
            "javascript:alert(1)",
            "lectern://image/a.png",
            "//example.org/a.png",
            "/a.png",
            "a.png",
            "https://",
            "",
        ] {
            assert_eq!(name(address), None, "{address}");
        }
    }

    // --- The type of an image -----------------------------------------------

    /// The start of an ISO media file of the `major` brand, which says that it
    /// can be read as the `others` too.
    fn iso_media(major: [u8; 4], others: &[[u8; 4]]) -> Vec<u8> {
        let size = 16 + 4 * u8::try_from(others.len()).unwrap();
        let mut file = vec![0, 0, 0, size];
        file.extend_from_slice(b"ftyp");
        file.extend_from_slice(&major);
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&others.concat());
        // The next box is not a brand.
        file.extend_from_slice(b"\0\0\0\x08avif");
        file
    }

    /// The start of a BMP whose second header has `size` bytes.
    fn bmp(size: u8) -> Vec<u8> {
        let mut file = b"BM\x46\0\0\0\0\0\0\0\x36\0\0\0".to_vec();
        file.extend_from_slice(&[size, 0, 0, 0, 2, 0, 0, 0]);
        file
    }

    #[test]
    fn the_type_comes_from_the_first_bytes() {
        for (file, expected) in [
            (&b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"[..], "image/png"),
            (b"\xff\xd8\xff\xe0\0\x10JFIF", "image/jpeg"),
            (b"\xff\xd8\xff\xdb", "image/jpeg"),
            (b"GIF87a\x01\0", "image/gif"),
            (b"GIF89a\x01\0", "image/gif"),
            (b"RIFF\x24\0\0\0WEBPVP8 ", "image/webp"),
            (b"\xff\x0a\xfa\x1f", "image/jxl"),
            (b"\0\0\0\x0cJXL \r\n\x87\n\0\0\0\x14ftypjxl ", "image/jxl"),
            (b"\0\0\x01\0\x01\0\x10\x10", "image/x-icon"),
            (&iso_media(*b"avif", &[*b"mif1", *b"miaf"]), "image/avif"),
            (&iso_media(*b"avis", &[]), "image/avif"),
            (&iso_media(*b"mif1", &[*b"miaf", *b"avif"]), "image/avif"),
            (&bmp(40), "image/bmp"),
            (&bmp(124), "image/bmp"),
        ] {
            assert_eq!(media_type(file), Some(expected), "{}", file.escape_ascii());
        }
    }

    #[test]
    fn what_only_looks_like_an_image_has_no_type() {
        for file in [
            &b""[..],
            b"\x89PNG",
            b"\xff\xd8",
            b"GIF",
            b"GIF90a\x01\0",
            b"RIFF\x24\0\0\0WAVEfmt ",
            b"RIFF\x24\0\0\0",
            b"\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
            // HEIC, and an MP4: the reader shows neither.
            &iso_media(*b"heic", &[*b"mif1"]),
            &iso_media(*b"isom", &[*b"mp42"]),
            b"\0\0\0\x1cftyp",
            b"II*\0\x08\0\0\0",
            b"BMW announced a new car today, and it is electric",
            b"BM",
            &bmp(41),
            b"Not found",
            br#"{"error": "not found"}"#,
            b"%PDF-1.7",
        ] {
            assert_eq!(media_type(file), None, "{}", file.escape_ascii());
        }
    }

    #[test]
    fn an_svg_is_known_by_its_root_element() {
        let illustrator = r#"<?xml version="1.0" encoding="utf-8"?>
            <!-- Generator: Adobe Illustrator, don't ask > -->
            <!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "svg11.dtd" [
                <!-- an ']' and a '>' that don't end it -->
                <!ENTITY ns_svg "http://www.w3.org/2000/svg">
                <!ENTITY odd "]>">
            ]>
            <svg xmlns="&ns_svg;"/>"#;
        // The name of the root element ends with the 8 KiB that count.
        let commented = format!("<!--{}--><svg/>", "x".repeat(8192 - 12));
        for file in [
            "<svg xmlns=\"http://www.w3.org/2000/svg\">",
            "<svg>",
            "<svg/>",
            "<svg\nwidth='1'>",
            "\u{feff}<svg>",
            "\n  <svg>",
            "<?xml version='1.0'?><svg>",
            "<!DOCTYPE svg><svg>",
            "<ns0:svg xmlns:ns0=\"http://www.w3.org/2000/svg\">",
            illustrator,
            &commented,
        ] {
            assert_eq!(media_type(file.as_bytes()), Some("image/svg+xml"), "{file}");
        }
    }

    #[test]
    fn text_with_an_svg_in_it_is_not_one() {
        // An SVG, but past the 8 KiB that count.
        let late = format!("<!--{}--><svg/>", "x".repeat(8192 - 11));
        for file in [
            "<!doctype html><svg>",
            "<!DOCTYPE html><html><svg></svg></html>",
            "<html><body><svg></svg></body></html>",
            "<!-- <svg> --><html>",
            "<!-- <svg>",
            "<?xml version='1.0'?><rss><svg/></rss>",
            "<?xml version='1.0'",
            "<!DOCTYPE svg [ <!ENTITY a '<svg>'>",
            "<!DOCTYPE svg \"<svg>",
            "<svgz>",
            "<svg:g>",
            "<svg",
            "<",
            "svg>",
            "not found: <svg>",
            &late,
        ] {
            assert_eq!(media_type(file.as_bytes()), None, "{file}");
        }
    }

    // --- The download -------------------------------------------------------

    type TestResult = Result<(), Box<dyn Error>>;

    /// Where the test servers have the image. Nothing of it may be shown.
    const PHOTO: &str = "/private/photo.png?token=abc123";

    /// An image, as far as its first bytes tell.
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and the rest of the image";

    /// A cache in a folder that is not there yet, inside a temporary one.
    fn cache() -> Result<(TempDir, ImageCache), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let cache = ImageCache::new(dir.path().join("images"))?;
        Ok((dir, cache))
    }

    /// Every file under `folder`, by its path from there, in order.
    fn files(folder: &Path) -> io::Result<Vec<String>> {
        let mut files = Vec::new();
        let mut folders = vec![folder.to_owned()];
        while let Some(current) = folders.pop() {
            for entry in fs::read_dir(current)? {
                let path = entry?.path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let name = path.strip_prefix(folder).unwrap();
                    files.push(name.to_str().unwrap().to_owned());
                }
            }
        }
        files.sort();
        Ok(files)
    }

    /// The file an address has in the cache's folder.
    fn file_of(cache: &ImageCache, address: &str) -> PathBuf {
        cache.folder.join(name(address).unwrap())
    }

    /// Keeps `bytes` as the image at `address`, with no download.
    fn keep(cache: &ImageCache, address: &str, bytes: &[u8]) -> io::Result<()> {
        fs::create_dir_all(&cache.folder)?;
        fs::write(file_of(cache, address), bytes)
    }

    /// Checks that `shown` has no part of the address of the photo in a
    /// test server, of its file or of the cache's folder.
    fn assert_private(shown: &str, cache: &ImageCache, address: &str) {
        let file = name(address).unwrap();
        let port = Url::parse(address).unwrap().port().unwrap().to_string();
        let folder = cache.folder.to_str().unwrap();
        for hidden in [
            "127.0.0.1",
            "http",
            "private",
            "photo",
            "token",
            "abc123",
            "images",
            &port,
            &file,
            folder,
        ] {
            assert!(!shown.contains(hidden), "{hidden:?} is in {shown}");
        }
    }

    /// Downloads the photo of the server at `url`, which must fail and leave
    /// nothing on the disk, and returns the error, which must show nothing
    /// private.
    async fn error_from(url: &str) -> Result<ContentError, Box<dyn Error>> {
        let (dir, cache) = cache()?;
        let address = format!("{url}{PHOTO}");
        let Err(error) = cache.download(&address).await else {
            return Err("the download succeeded".into());
        };
        assert_eq!(files(dir.path())?, [""; 0]);
        assert_private(&format!("{error} {error:?}"), &cache, &address);
        Ok(error)
    }

    /// An answer that closes the connection, or one that stays open and
    /// says nothing more.
    enum Answer {
        Closed(Vec<u8>),
        Open(Vec<u8>),
    }

    /// A server for what mockito cannot do: it answers one request for each
    /// connection, in turn, byte for byte.
    struct RawServer {
        url: String,
        /// Gets a message when each request has come whole.
        requests: UnboundedReceiver<()>,
        /// Closes the connections left open when it is dropped.
        _open: std::sync::mpsc::Sender<()>,
    }

    impl RawServer {
        fn start(answers: Vec<Answer>) -> io::Result<Self> {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let url = format!("http://{}", listener.local_addr()?);
            let (asked, requests) = unbounded_channel();
            let (open, dropped) = std::sync::mpsc::channel::<()>();
            thread::spawn(move || -> io::Result<()> {
                let mut left_open = Vec::new();
                for answer in answers {
                    let (mut stream, _) = listener.accept()?;
                    let mut request = Vec::new();
                    let mut byte = [0];
                    while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte)? > 0 {
                        request.push(byte[0]);
                    }
                    let _ = asked.send(());
                    match answer {
                        Answer::Closed(bytes) => stream.write_all(&bytes)?,
                        Answer::Open(bytes) => {
                            stream.write_all(&bytes)?;
                            left_open.push(stream);
                        }
                    }
                }
                let _ = dropped.recv();
                Ok(())
            });
            Ok(Self {
                url,
                requests,
                _open: open,
            })
        }

        /// Waits for the next request.
        async fn asked(&mut self) -> TestResult {
            timeout(Duration::from_secs(30), self.requests.recv())
                .await?
                .ok_or("the server stopped")?;
            Ok(())
        }
    }

    /// A whole answer with the image.
    fn png_answer() -> Vec<u8> {
        let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", PNG.len());
        [head.as_bytes(), PNG].concat()
    }

    #[tokio::test]
    async fn an_image_is_downloaded_once_and_found() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", PHOTO)
            .with_header("content-type", "image/png")
            .with_body(PNG)
            .expect(1)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url());

        assert_eq!(cache.find(&address).await?, None);
        let image = cache.download(&address).await?;

        assert_eq!(image.path, file_of(&cache, &address));
        assert_eq!(image.media_type, "image/png");
        assert_eq!(fs::read(&image.path)?, PNG);
        assert_eq!(files(&cache.folder)?, [name(&address).unwrap()]);
        // The same image, with no other request.
        assert_eq!(cache.find(&address).await?, Some(image.clone()));
        assert_eq!(cache.download(&address).await?, image);
        assert_eq!(cache.download(&format!("{address}#top")).await?, image);
        mock.assert_async().await;
        Ok(())
    }

    #[tokio::test]
    async fn the_request_names_lectern_and_asks_for_an_image() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", PHOTO)
            .match_header("user-agent", USER_AGENT)
            .match_header("accept", "image/avif,image/webp,image/*,*/*;q=0.8")
            .match_header("accept-encoding", "identity")
            .match_header("referer", Matcher::Missing)
            .match_header("cookie", Matcher::Missing)
            .with_body(PNG)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;

        cache.download(&format!("{}{PHOTO}", server.url())).await?;

        mock.assert_async().await;
        Ok(())
    }

    #[tokio::test]
    async fn only_a_web_address_is_downloaded_or_found() -> TestResult {
        let (dir, cache) = cache()?;
        for address in ["ftp://example.org/a.png", "file:///etc/passwd", "a.png", ""] {
            assert_eq!(
                cache.download(address).await,
                Err(ContentError::NotWebAddress),
                "{address}"
            );
            assert_eq!(cache.find(address).await, Ok(None), "{address}");
        }
        assert_eq!(files(dir.path())?, [""; 0]);
        Ok(())
    }

    #[tokio::test]
    async fn a_redirect_is_followed_with_no_referer() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_status(302)
            .with_header("location", "/moved.gif")
            .create_async()
            .await;
        let moved = server
            .mock("GET", "/moved.gif")
            .match_header("referer", Matcher::Missing)
            .with_body("GIF89a")
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url());

        let image = cache.download(&address).await?;

        moved.assert_async().await;
        assert_eq!(image.media_type, "image/gif");
        // Kept under the address the article has, not the one it led to.
        assert_eq!(cache.find(&address).await?, Some(image));
        let moved = format!("{}/moved.gif", server.url());
        assert_eq!(cache.find(&moved).await?, None);
        Ok(())
    }

    #[tokio::test]
    async fn a_redirect_to_itself_ends() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_status(301)
            .with_header("location", PHOTO)
            .create_async()
            .await;

        assert_eq!(
            error_from(&server.url()).await?,
            ContentError::Request(RequestFailure::Redirects)
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_redirect_out_of_the_web_is_refused() -> TestResult {
        for location in [
            "file:///etc/passwd",
            "ftp://127.0.0.1/private/a.png",
            "data:image/png;base64,iVBORw0KGgo=",
        ] {
            let mut server = Server::new_async().await;
            server
                .mock("GET", PHOTO)
                .with_status(302)
                .with_header("location", location)
                .create_async()
                .await;

            let error = error_from(&server.url()).await?;

            assert!(
                matches!(error, ContentError::Request(_) | ContentError::Status(302)),
                "{location}: {error:?}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_status_other_than_a_success_is_an_error() -> TestResult {
        // A 206 is a success, but with only a part of the image.
        for status in [206, 300, 304, 403, 404, 410, 429, 500, 503] {
            let mut server = Server::new_async().await;
            // Some sites send an image with the error.
            server
                .mock("GET", PHOTO)
                .with_status(status.into())
                .with_header("content-type", "image/png")
                .with_body(PNG)
                .create_async()
                .await;

            assert_eq!(
                error_from(&server.url()).await?,
                ContentError::Status(status)
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_refused_connection_is_a_failed_request() -> TestResult {
        // Port 1, which no test binds: a port bound and then closed could go
        // to the server of a test running in parallel.
        assert_eq!(
            error_from("http://127.0.0.1:1").await?,
            ContentError::Request(RequestFailure::Connect(Some(
                io::ErrorKind::ConnectionRefused
            )))
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_body_that_breaks_is_not_kept() -> TestResult {
        // The beginning of an image, and the connection closes.
        let answer = [b"HTTP/1.1 200 OK\r\ncontent-length: 999\r\n\r\n", PNG].concat();
        let server = RawServer::start(vec![Answer::Closed(answer)])?;

        assert_eq!(
            error_from(&server.url).await?,
            ContentError::Request(RequestFailure::Body)
        );
        Ok(())
    }

    // --- The type -----------------------------------------------------------

    /// The image server at work: what the server says the type is, and what
    /// comes of an image sent as that.
    #[tokio::test]
    async fn the_declared_type_is_an_image_or_unknown() -> TestResult {
        let refused = |media_type: &str| Err(ContentError::NotImage(Some(media_type.to_owned())));
        for (declared, expected) in [
            (None, Ok("image/png")),
            (Some(""), Ok("image/png")),
            (Some("image/png"), Ok("image/png")),
            // Wrong, but an image: the bytes say which.
            (Some("image/jpeg; charset=utf-8"), Ok("image/png")),
            (Some("IMAGE/X-UNKNOWN"), Ok("image/png")),
            (Some("application/octet-stream"), Ok("image/png")),
            (Some("binary/octet-stream"), Ok("image/png")),
            // Not a media type at all.
            (Some("png"), Ok("image/png")),
            (Some("image/png, image/png"), Ok("image/png")),
            (Some("a photo/of a cat"), Ok("image/png")),
            (Some("text/html; charset=utf-8"), refused("text/html")),
            (Some("Text/Plain"), refused("text/plain")),
            (Some("application/json"), refused("application/json")),
            (Some("video/mp4"), refused("video/mp4")),
        ] {
            let mut server = Server::new_async().await;
            let mut mock = server.mock("GET", PHOTO).with_body(PNG);
            if let Some(declared) = declared {
                mock = mock.with_header("content-type", declared);
            }
            mock.create_async().await;
            let (dir, cache) = cache()?;

            let image = cache.download(&format!("{}{PHOTO}", server.url())).await;

            assert_eq!(files(dir.path())?.len(), usize::from(image.is_ok()));
            assert_eq!(
                image.map(|image| image.media_type),
                expected,
                "{declared:?}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_body_that_is_not_an_image_is_refused_whatever_its_type() -> TestResult {
        for (declared, body, expected) in [
            ("image/png", "<!doctype html><title>Not found</title>", None),
            ("image/jpeg", r#"{"error": "not found"}"#, None),
            ("image/png", "", None),
            ("image/tiff", "II*\0\x08\0\0\0", None),
            (
                "application/octet-stream",
                "%PDF-1.7",
                Some("application/octet-stream"),
            ),
            // Not a media type: the error does not repeat it.
            ("private photo/abc123", "<html>", None),
        ] {
            let mut server = Server::new_async().await;
            server
                .mock("GET", PHOTO)
                .with_header("content-type", declared)
                .with_body(body)
                .create_async()
                .await;

            assert_eq!(
                error_from(&server.url()).await?,
                ContentError::NotImage(expected.map(str::to_owned)),
                "{declared}: {body}"
            );
        }
        // Nothing declared, and nothing sent.
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_status(204)
            .create_async()
            .await;
        assert_eq!(
            error_from(&server.url()).await?,
            ContentError::NotImage(None)
        );
        Ok(())
    }

    /// Nobody asked for it, but some servers compress all the same.
    #[tokio::test]
    async fn a_compressed_image_is_refused() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_header("content-type", "image/svg+xml")
            .with_header("content-encoding", "gzip")
            // How every gzip begins.
            .with_body(b"\x1f\x8b\x08\0\0\0\0\0\0\x03 and the rest")
            .create_async()
            .await;

        assert_eq!(
            error_from(&server.url()).await?,
            ContentError::NotImage(None)
        );
        Ok(())
    }

    /// The declared type is enough to refuse it: the body never comes.
    #[tokio::test]
    async fn a_body_of_another_type_is_not_waited_for() -> TestResult {
        let answer = b"HTTP/1.1 200 OK\r\ncontent-type: video/mp4\r\ncontent-length: 999\r\n\r\n";
        let server = RawServer::start(vec![Answer::Open(answer.to_vec())])?;

        assert_eq!(
            error_from(&server.url).await?,
            ContentError::NotImage(Some("video/mp4".to_owned()))
        );
        Ok(())
    }

    // --- The size -----------------------------------------------------------

    #[tokio::test]
    async fn an_image_announced_too_large_is_refused_before_it_comes() -> TestResult {
        const LIMIT: usize = 20 * 1024 * 1024;
        let length = LIMIT + 1;
        let answer = format!("HTTP/1.1 200 OK\r\ncontent-length: {length}\r\n\r\n");
        let server = RawServer::start(vec![Answer::Open(answer.into_bytes())])?;

        assert_eq!(
            error_from(&server.url).await?,
            ContentError::TooLarge {
                limit: LIMIT,
                announced: Some(u64::try_from(length)?),
            }
        );
        Ok(())
    }

    /// A PNG that is the signature and the header that says its size, and
    /// nothing else: what the file has is not what it says.
    fn png_of(width: u32, height: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(width.to_be_bytes());
        png.extend(height.to_be_bytes());
        png.extend(b"\x08\x06\0\0\0 and the rest");
        png
    }

    #[tokio::test]
    async fn an_image_that_says_it_has_too_many_pixels_is_not_kept() -> TestResult {
        let limit = page::MAX_IMAGE_PIXELS;
        // The photo of a camera, and the bomb of TAR-075, a few bytes that say
        // they are 16,383 by 16,383, and sides that overflow what they are
        // multiplied in.
        for (width, height) in [
            (6_001, 6_000),
            (16_383, 16_383),
            (1, 36_000_001),
            (u32::MAX, u32::MAX),
        ] {
            let mut server = Server::new_async().await;
            server
                .mock("GET", PHOTO)
                .with_header("content-type", "image/png")
                .with_body(png_of(width, height))
                .create_async()
                .await;
            assert_eq!(
                error_from(&server.url()).await?,
                ContentError::TooManyPixels { limit },
                "{width} by {height}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn an_image_with_the_most_pixels_that_there_may_be_is_kept() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_body(png_of(6_000, 6_000))
            .create_async()
            .await;
        // And one whose size is not in its header, which nobody can say.
        server
            .mock("GET", "/unknown.png")
            .with_body(PNG)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        for path in [PHOTO, "/unknown.png"] {
            let image = cache.download(&format!("{}{path}", server.url())).await?;
            assert_eq!(image.media_type, "image/png", "{path}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn the_limit_is_counted_while_the_body_comes() -> TestResult {
        let mut server = Server::new_async().await;
        // In chunks, so that nothing announces the length.
        server
            .mock("GET", "/chunks")
            .with_chunked_body(|body| {
                for half in PNG.chunks(PNG.len() / 2 + 1) {
                    body.write_all(half)?;
                }
                Ok(())
            })
            .create_async()
            .await;
        server
            .mock("GET", "/whole")
            .with_body(PNG)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        for (path, announced) in [("/chunks", None), ("/whole", Some(PNG.len() as u64))] {
            let url = Url::parse(&format!("{}{path}", server.url()))?;
            let fetch = |limit| fetch(&cache.http, url.clone(), limit);

            assert_eq!(fetch(PNG.len()).await, Ok((PNG.to_vec(), "image/png")));
            let limit = PNG.len() - 1;
            assert_eq!(
                fetch(limit).await,
                Err(ContentError::TooLarge { limit, announced })
            );
        }
        Ok(())
    }

    // --- The timeouts -------------------------------------------------------

    #[tokio::test(start_paused = true)]
    async fn a_server_that_never_answers_times_out() -> TestResult {
        // The kernel accepts the connection into the backlog, and nobody
        // ever reads it; the paused clock jumps to the timeout.
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", listener.local_addr()?);

        let start = Instant::now();
        // Without a timeout of its own, the test fails instead of hanging.
        let error = tokio::time::timeout(Duration::from_mins(5), error_from(&url)).await??;

        assert_eq!(error, ContentError::Request(RequestFailure::Timeout));
        assert_eq!(start.elapsed(), Duration::from_secs(60));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_never_completes_times_out() -> TestResult {
        // The connection includes the TLS handshake, which nobody answers.
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("https://{}", listener.local_addr()?);

        let start = Instant::now();
        let error = error_from(&url).await?;

        assert_eq!(error, ContentError::Request(RequestFailure::Timeout));
        assert_eq!(start.elapsed(), Duration::from_secs(15));
        Ok(())
    }

    /// The timeout counts the body too: a server cannot hold a download by
    /// stopping in the middle.
    #[tokio::test]
    async fn a_body_that_stops_coming_times_out() -> TestResult {
        let answer = [b"HTTP/1.1 200 OK\r\ncontent-length: 999\r\n\r\n", PNG].concat();
        let mut server = RawServer::start(vec![Answer::Open(answer)])?;
        let dir = tempfile::tempdir()?;
        let http = download::builder(ACCEPT_IMAGE).timeout(Duration::from_millis(500));
        let cache = ImageCache::with_http(dir.path().join("images"), http)?;

        let result = cache.download(&format!("{}{PHOTO}", server.url)).await;

        server.asked().await?;
        assert_eq!(result, Err(ContentError::Request(RequestFailure::Timeout)));
        assert_eq!(files(dir.path())?, [""; 0]);
        Ok(())
    }

    // --- At the same time ---------------------------------------------------

    #[tokio::test]
    async fn two_downloads_at_once_make_one_request() -> TestResult {
        let mut server = Server::new_async().await;
        let photo = server
            .mock("GET", PHOTO)
            .with_body(PNG)
            .expect(1)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url());
        let other = cache.clone();

        let (one, two) = tokio::join!(cache.download(&address), other.download(&address));

        photo.assert_async().await;
        assert_eq!(one?, two?);
        // Nothing is left of the wait.
        drop(cache.turn("another").await);
        assert_eq!(cache.turns.lock().unwrap().len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn a_download_does_not_wait_for_another_image() -> TestResult {
        // The first request is never answered.
        let mut server =
            RawServer::start(vec![Answer::Open(Vec::new()), Answer::Closed(png_answer())])?;
        let (_dir, cache) = cache()?;
        let slow = tokio::spawn({
            let cache = cache.clone();
            let address = format!("{}/slow.png", server.url);
            async move { cache.download(&address).await }
        });
        server.asked().await?;

        let image = cache.download(&format!("{}{PHOTO}", server.url)).await?;

        assert_eq!(fs::read(image.path)?, PNG);
        assert!(!slow.is_finished());
        slow.abort();
        Ok(())
    }

    #[tokio::test]
    async fn a_download_that_failed_is_tried_by_the_one_waiting() -> TestResult {
        let mut server = Server::new_async().await;
        let failed = server
            .mock("GET", PHOTO)
            .with_status(503)
            .expect(1)
            .create_async()
            .await;
        let answered = server
            .mock("GET", PHOTO)
            .with_body(PNG)
            .expect(1)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url());

        let (one, two) = tokio::join!(cache.download(&address), cache.download(&address));

        assert_eq!(one, Err(ContentError::Status(503)));
        assert_eq!(fs::read(two?.path)?, PNG);
        failed.assert_async().await;
        answered.assert_async().await;
        Ok(())
    }

    #[tokio::test]
    async fn a_download_that_was_dropped_does_not_hold_the_next() -> TestResult {
        // The first request is never answered.
        let mut server =
            RawServer::start(vec![Answer::Open(Vec::new()), Answer::Closed(png_answer())])?;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url);
        let dropped = tokio::spawn({
            let (cache, address) = (cache.clone(), address.clone());
            async move { cache.download(&address).await }
        });
        server.asked().await?;

        let (image, ()) = tokio::join!(cache.download(&address), async {
            // The other is waiting by now.
            tokio::task::yield_now().await;
            dropped.abort();
        });

        assert_eq!(fs::read(image?.path)?, PNG);
        Ok(())
    }

    /// Two caches on one folder share nothing in memory, as two processes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_caches_in_one_folder_keep_a_whole_image() -> TestResult {
        let large = [PNG.to_vec(), vec![7; 300_000]].concat();
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_body(&large)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url());
        for _ in 0..5 {
            let downloads: Vec<_> = (0..4)
                .map(|_| {
                    let cache = ImageCache::new(&*cache.folder).unwrap();
                    let address = address.clone();
                    tokio::spawn(async move { cache.download(&address).await })
                })
                .collect();
            for download in downloads {
                assert_eq!(fs::read(download.await??.path)?, large);
            }
            assert_eq!(files(&cache.folder)?, [name(&address).unwrap()]);
            fs::remove_file(file_of(&cache, &address))?;
        }
        Ok(())
    }

    /// The same, with every write beginning at the same moment.
    #[test]
    fn writes_of_one_image_at_once_do_not_meet() -> TestResult {
        let dir = tempfile::tempdir()?;
        let start = Barrier::new(4);
        let image = vec![7; 300_000];
        // Counted, not asserted: the other threads would wait for ever for
        // one that panics.
        let write = || {
            start.wait();
            store(dir.path(), &Mutex::new(()), "image", &image)
                .and_then(fs::read)
                .is_ok_and(|read| read == image)
        };
        let whole = thread::scope(|scope| {
            [(); 4]
                .map(|()| scope.spawn(|| (0..25).filter(|_| write()).count()))
                .map(|writes| writes.join().unwrap())
        });
        assert_eq!(whole, [25; 4]);
        assert_eq!(files(dir.path())?, ["image"]);
        Ok(())
    }

    // --- The disk -----------------------------------------------------------

    #[tokio::test]
    async fn a_folder_that_is_not_there_is_an_empty_cache() -> TestResult {
        let (dir, cache) = cache()?;
        let address = "https://example.org/a.png";

        assert_eq!(cache.find(address).await, Ok(None));
        assert_eq!(cache.size().await, Ok(0));
        assert_eq!(cache.retain(Vec::new()).await, Ok(()));
        // Only a download creates it.
        assert!(!dir.path().join("images").exists());
        Ok(())
    }

    #[tokio::test]
    async fn a_cache_deleted_while_lectern_runs_starts_over() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", PHOTO)
            .with_body(PNG)
            .expect(2)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url());
        cache.download(&address).await?;

        fs::remove_dir_all(&cache.folder)?;

        assert_eq!(cache.find(&address).await, Ok(None));
        assert_eq!(fs::read(cache.download(&address).await?.path)?, PNG);
        mock.assert_async().await;
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_that_cannot_be_used_is_an_error() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_body(PNG)
            .create_async()
            .await;
        let address = format!("{}{PHOTO}", server.url());
        // Not for root either, as a folder without write permission would be.
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("file"), "")?;
        let cache = ImageCache::new(dir.path().join("file/images"))?;

        let error = ContentError::Io(io::ErrorKind::NotADirectory);
        assert_private(&format!("{error} {error:?}"), &cache, &address);
        assert_eq!(cache.download(&address).await, Err(error.clone()));
        assert_eq!(cache.find(&address).await, Err(error.clone()));
        assert_eq!(cache.size().await, Err(error.clone()));
        assert_eq!(cache.retain(vec![address]).await, Err(error));
        Ok(())
    }

    #[tokio::test]
    async fn a_damaged_file_is_not_found_and_is_downloaded_again() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_body(PNG)
            .create_async()
            .await;
        let address = format!("{}{PHOTO}", server.url());
        for damaged in [&b""[..], &[0; 4096], b"<html>"] {
            let (_dir, cache) = cache()?;
            let path = file_of(&cache, &address);
            keep(&cache, &address, damaged)?;
            // Whoever is reading the old file goes on reading it.
            let mut old = File::open(&path)?;

            assert_eq!(cache.find(&address).await, Ok(None));
            let image = cache.download(&address).await?;

            assert_eq!(fs::read(&path)?, PNG);
            assert_eq!(cache.find(&address).await, Ok(Some(image)));
            let mut read = Vec::new();
            old.read_to_end(&mut read)?;
            assert_eq!(read, damaged);
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_file_that_cannot_be_read_is_downloaded_again() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_body(PNG)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url());
        let path = file_of(&cache, &address);
        // Root reads it all the same, and finds no image in it.
        keep(&cache, &address, b"")?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000))?;

        cache.download(&address).await?;

        assert_eq!(fs::read(&path)?, PNG);
        Ok(())
    }

    /// A link could lead to a file of the user's, and opening a FIFO could
    /// wait for ever.
    #[tokio::test]
    async fn only_a_file_of_the_cache_is_opened() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_body(PNG)
            .create_async()
            .await;
        let address = format!("{}{PHOTO}", server.url());

        let (dir, cache) = cache()?;
        let path = file_of(&cache, &address);
        fs::create_dir(&cache.folder)?;
        let outside = dir.path().join("outside.gif");
        fs::write(&outside, "GIF89a")?;
        let written = SystemTime::UNIX_EPOCH + Duration::from_hours(1);
        File::open(&outside)?.set_modified(written)?;
        std::os::unix::fs::symlink(&outside, &path)?;
        assert_eq!(cache.find(&address).await, Ok(None));
        renew(&path)?;
        cache.download(&address).await?;
        assert!(!path.is_symlink());
        assert_eq!(fs::read(&path)?, PNG);
        assert_eq!(fs::read(&outside)?, b"GIF89a");
        assert_eq!(fs::metadata(&outside)?.modified()?, written);

        fs::remove_file(&path)?;
        assert!(Command::new("mkfifo").arg(&path).status()?.success());
        // With an image in it, so that whoever opens it does not wait.
        let mut fifo = File::options().read(true).write(true).open(&path)?;
        fifo.write_all(&[b"GIF89a", &[0; HEAD_BYTES][..]].concat())?;
        assert_eq!(cache.find(&address).await, Ok(None));
        cache.download(&address).await?;
        assert_eq!(fs::read(&path)?, PNG);
        Ok(())
    }

    /// An SVG can have that much before its root element.
    #[tokio::test]
    async fn a_file_is_known_by_the_whole_of_its_head() -> TestResult {
        let (_dir, cache) = cache()?;
        let address = "https://example.org/a.svg";
        let comment = "x".repeat(HEAD_BYTES - "<!----><svg>".len());
        keep(
            &cache,
            address,
            format!("<!--{comment}--><svg></svg>").as_bytes(),
        )?;

        let image = cache.find(address).await?.ok_or("not found")?;

        assert_eq!(image.media_type, "image/svg+xml");
        Ok(())
    }

    /// Set, with the cache's folder and the image's address, in the process
    /// that `a_write_that_fails_keeps_what_was_there` starts.
    const FULL_DISK: [&str; 2] = ["LECTERN_TEST_FOLDER", "LECTERN_TEST_ADDRESS"];

    /// The test runs itself again in a process that cannot write one byte to
    /// a file, as on a full disk.
    #[tokio::test]
    async fn a_write_that_fails_keeps_what_was_there() -> TestResult {
        if let [Ok(folder), Ok(address)] = FULL_DISK.map(std::env::var) {
            let result = ImageCache::new(folder)?.download(&address).await;
            assert_eq!(result, Err(ContentError::Io(io::ErrorKind::FileTooLarge)));
            return Ok(());
        }

        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", PHOTO)
            .with_body(PNG)
            .expect(1)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url());
        // Not an image, or it would not be downloaded.
        keep(&cache, &address, b"what was there")?;
        let output = Command::new("sh")
            .args(["-c", r#"trap '' XFSZ; ulimit -f 0; exec "$@""#, "sh"])
            .arg(std::env::current_exe()?)
            .args([
                "--exact",
                "content::images::tests::a_write_that_fails_keeps_what_was_there",
            ])
            .env(FULL_DISK[0], &*cache.folder)
            .env(FULL_DISK[1], &address)
            .output()?;

        let shown = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{shown}");
        assert!(shown.contains("1 passed"), "{shown}");
        mock.assert_async().await;
        assert_eq!(files(&cache.folder)?, [name(&address).unwrap()]);
        assert_eq!(fs::read(file_of(&cache, &address))?, b"what was there");
        Ok(())
    }

    #[tokio::test]
    async fn an_image_that_cannot_take_its_place_leaves_nothing() -> TestResult {
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_body(PNG)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url());
        // A folder where the file goes.
        fs::create_dir_all(file_of(&cache, &address))?;

        let result = cache.download(&address).await;

        assert_eq!(result, Err(ContentError::Io(io::ErrorKind::IsADirectory)));
        assert_eq!(files(&cache.folder)?, [""; 0]);
        Ok(())
    }

    // --- Cleaning and measuring ---------------------------------------------

    const MINUTE: Duration = Duration::from_mins(1);

    /// Says that the file at `path` was written at `time`.
    fn date(path: &Path, time: SystemTime) -> io::Result<()> {
        File::open(path)?.set_modified(time)
    }

    /// Keeps the image at `address`, written `age` ago, and returns its path.
    fn keep_for(cache: &ImageCache, address: &str, age: Duration) -> io::Result<PathBuf> {
        keep(cache, address, PNG)?;
        let path = file_of(cache, address);
        date(&path, SystemTime::now() - age)?;
        Ok(path)
    }

    #[tokio::test]
    async fn cleaning_leaves_the_images_still_used() -> TestResult {
        let (_dir, cache) = cache()?;
        let [one, two, three, four] =
            ["one", "two", "three", "four"].map(|name| format!("https://example.org/{name}.png"));
        for address in [&one, &two, &three, &four] {
            keep_for(&cache, address, 2 * 60 * MINUTE)?;
        }

        cache
            .retain(vec![
                "https://example.org/never-downloaded.png".to_owned(),
                "not an address".to_owned(),
                one.clone(),
                // The same image, written in another way.
                format!("HTTPS://EXAMPLE.org:443/{}#top", "three.png"),
                one.clone(),
            ])
            .await?;

        let mut kept = [name(&one).unwrap(), name(&three).unwrap()];
        kept.sort();
        assert_eq!(files(&cache.folder)?, kept);
        assert!(cache.find(&one).await?.is_some());
        assert_eq!(cache.find(&two).await?, None);
        Ok(())
    }

    /// An empty library uses none.
    #[tokio::test]
    async fn with_no_image_used_only_the_new_ones_stay() -> TestResult {
        let (_dir, cache) = cache()?;
        let new = keep_for(&cache, "https://example.org/new.png", 59 * MINUTE)?;
        let old = keep_for(&cache, "https://example.org/old.png", 61 * MINUTE)?;
        // What an image being written, or a crash, has in `partial`.
        let partial = cache.folder.join(PARTIAL);
        fs::create_dir(&partial)?;
        let file = name("https://example.org/a.png").unwrap();
        let writing = partial.join(format!("{file}-0123456789abcdef"));
        let leftover = partial.join(format!("{file}-fedcba9876543210"));
        for (path, age) in [(&writing, 59), (&leftover, 61)] {
            fs::write(path, PNG)?;
            date(path, SystemTime::now() - age * MINUTE)?;
        }

        cache.retain(Vec::new()).await?;

        assert!(new.exists() && writing.exists());
        assert!(!old.exists() && !leftover.exists());
        Ok(())
    }

    /// The clock went back after the file was written: it counts as new from
    /// now on, and not until the clock gets there again.
    #[tokio::test]
    async fn a_file_from_the_future_is_new_for_one_more_hour() -> TestResult {
        let (_dir, cache) = cache()?;
        let address = "https://example.org/a.png";
        for ahead in [MINUTE, 365 * 24 * 60 * MINUTE] {
            let image = keep_for(&cache, address, Duration::ZERO)?;
            date(&image, SystemTime::now() + ahead)?;

            cache.retain(Vec::new()).await?;

            let written = fs::metadata(&image)?.modified()?;
            assert!(written <= SystemTime::now());
            assert!(written.elapsed()? < MINUTE);
            date(&image, written - 61 * MINUTE)?;
            cache.retain(Vec::new()).await?;
            assert!(!image.exists());
        }
        Ok(())
    }

    /// A laptop suspended in the middle of a cleaning wakes up with every
    /// image hours older.
    #[test]
    fn an_image_is_as_old_as_when_the_cleaning_started() -> TestResult {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()?;
        runtime.block_on(async {
            let (_dir, cache) = cache()?;
            // The only thread for blocking work is taken, so it waits there.
            let (release, released) = std::sync::mpsc::channel::<()>();
            let busy = tokio::task::spawn_blocking(move || released.recv());
            let mut cleaning = pin!(cache.retain(Vec::new()));
            let wait = Duration::from_millis(20);
            assert!(timeout(wait, &mut cleaning).await.is_err());

            // Old from now on, but not yet when it started.
            let image = keep_for(&cache, "https://example.org/a.png", NEW_FOR)?;
            drop(release);
            assert!(busy.await?.is_err());
            cleaning.await?;

            assert!(image.exists());
            Ok(())
        })
    }

    #[tokio::test]
    async fn cleaning_touches_nothing_else_in_the_folder() -> TestResult {
        let (dir, cache) = cache()?;
        let image = name("https://example.org/a.png").unwrap();
        let partial = cache.folder.join(PARTIAL);
        fs::create_dir_all(&partial)?;
        let outside = dir.path().join("outside");
        let others = [
            outside.clone(),
            cache.folder.join("notes.txt"),
            cache.folder.join(image.to_uppercase()),
            cache.folder.join(format!("{image}.png")),
            cache.folder.join(format!("{image}0")),
            cache.folder.join(&image[1..]),
            cache.folder.join(format!("{image}-0123456789abcdef")),
            partial.join("notes.txt"),
            partial.join(&image),
            partial.join(format!("{image}-0123")),
            partial.join(format!("{image}-0123456789ABCDEF")),
        ];
        let day_ago = SystemTime::now() - 24 * 60 * MINUTE;
        for path in &others {
            fs::write(path, PNG)?;
            date(path, day_ago)?;
        }
        // With the names of images, but not files.
        let link = file_of(&cache, "https://example.org/link.png");
        std::os::unix::fs::symlink(&outside, &link)?;
        let folder = file_of(&cache, "https://example.org/folder.png");
        fs::create_dir(&folder)?;
        date(&folder, day_ago)?;

        cache.retain(Vec::new()).await?;

        for path in &others {
            assert!(path.exists(), "{}", path.display());
        }
        assert!(link.is_symlink() && folder.is_dir());
        Ok(())
    }

    #[tokio::test]
    async fn an_image_that_cannot_be_cleaned_does_not_stop_the_rest() -> TestResult {
        let (_dir, cache) = cache()?;
        let address = |image: i32| format!("https://example.org/{image}.png");
        for image in 0..20 {
            keep_for(&cache, &address(image), 61 * MINUTE)?;
        }
        let partial = cache.folder.join(PARTIAL);
        fs::create_dir(&partial)?;
        let leftover = format!("{}-0123456789abcdef", name(&address(0)).unwrap());
        fs::write(partial.join(&leftover), PNG)?;
        date(&partial.join(&leftover), SystemTime::now() - 61 * MINUTE)?;
        // One whose time cannot be put right: nobody may open it, but root.
        let locked = file_of(&cache, &address(10));
        date(&locked, SystemTime::now() + MINUTE)?;
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))?;
        let is_root = File::open(&locked).is_ok();

        let result = cache.retain(Vec::new()).await;

        assert_eq!(files(&cache.folder)?, [name(&address(10)).unwrap()]);
        if !is_root {
            let error = ContentError::Io(io::ErrorKind::PermissionDenied);
            assert_eq!(result, Err(error));
        }
        Ok(())
    }

    /// Two Lecterns can clean the same folder, or somebody can delete it. The
    /// first file takes the others with it, which the folder has listed by
    /// then, and is itself gone when its turn ends.
    #[test]
    fn a_file_that_goes_away_meanwhile_is_no_error() -> TestResult {
        let (_dir, cache) = cache()?;
        for image in 0..20 {
            keep(&cache, &format!("https://example.org/{image}.png"), PNG)?;
        }

        let mut calls = 0;
        for_each_file(&cache.folder, is_image, |_, file, _| {
            calls += 1;
            for name in files(&cache.folder)? {
                fs::remove_file(cache.folder.join(name))?;
            }
            fs::remove_file(file.path())
        })?;

        assert_eq!(calls, 1);
        Ok(())
    }

    #[tokio::test]
    async fn a_failure_in_partial_is_an_error_after_the_images_are_cleaned() -> TestResult {
        let (_dir, cache) = cache()?;
        let image = keep_for(&cache, "https://example.org/a.png", 61 * MINUTE)?;
        // A file where the folder goes.
        fs::write(cache.folder.join(PARTIAL), "")?;

        let result = cache.retain(Vec::new()).await;

        let error = ContentError::Io(io::ErrorKind::NotADirectory);
        assert_eq!(result, Err(error));
        assert!(!image.exists());
        Ok(())
    }

    /// An old image that an article stored after the list was read has too:
    /// its download finds it here, and the cleaning must not take it.
    #[tokio::test]
    async fn an_image_asked_for_again_is_new_again() -> TestResult {
        let (_dir, cache) = cache()?;
        // Nobody answers there: it must not go to the network.
        let address = "http://127.0.0.1:1/a.png";
        let image = keep_for(&cache, address, 24 * 60 * MINUTE)?;
        cache.find(address).await?;
        assert!(fs::metadata(&image)?.modified()?.elapsed()? > MINUTE);

        cache.download(address).await?;
        cache.retain(Vec::new()).await?;

        assert!(image.exists());
        Ok(())
    }

    /// A cleaning that has looked at an old file must not remove the new one
    /// that comes in its place.
    #[test]
    fn an_image_takes_its_place_only_when_the_files_are_free() -> TestResult {
        let dir = tempfile::tempdir()?;
        let files = Mutex::new(());
        let path = dir.path().join("image");

        let held = files.lock().unwrap();
        let placed = thread::scope(|scope| {
            let placing = scope.spawn(|| store(dir.path(), &files, "image", PNG));
            thread::sleep(Duration::from_millis(200));
            let early = placing.is_finished() || path.exists();
            drop(held);
            (early, placing.join().unwrap())
        });

        assert!(!placed.0);
        assert_eq!(fs::read(placed.1?)?, PNG);
        Ok(())
    }

    /// Holds the files of the cache, as a download does while it puts an
    /// image in its place, and checks that the cleaning looks at the age of a
    /// file, and that a download finds or places one, only after that.
    #[test]
    fn a_download_and_a_cleaning_take_turns_with_the_files() -> TestResult {
        let runtime = tokio::runtime::Runtime::new()?;
        let server = RawServer::start(vec![Answer::Closed(png_answer())])?;
        let (_dir, cache) = cache()?;
        let kept = "http://127.0.0.1:1/kept.png";
        let image = keep_for(&cache, kept, 61 * MINUTE)?;
        let new = format!("{}{PHOTO}", server.url);

        let held = cache.files.lock().unwrap();
        let cleaning = runtime.spawn({
            let cache = cache.clone();
            async move { cache.retain(Vec::new()).await }
        });
        let [found, placed] = [kept.to_owned(), new.clone()].map(|address| {
            let cache = cache.clone();
            runtime.spawn(async move { cache.download(&address).await })
        });
        thread::sleep(Duration::from_millis(200));
        assert!(!cleaning.is_finished() && !found.is_finished() && !placed.is_finished());
        assert!(image.exists() && !file_of(&cache, &new).exists());
        // What the one holding them did: the image is new again.
        date(&image, SystemTime::now())?;
        drop(held);

        runtime.block_on(cleaning)??;
        runtime.block_on(found)??;
        runtime.block_on(placed)??;
        assert!(image.exists() && file_of(&cache, &new).exists());
        Ok(())
    }

    #[tokio::test]
    async fn the_size_is_the_bytes_of_every_image() -> TestResult {
        let (_dir, cache) = cache()?;
        keep(&cache, "https://example.org/one.png", &[1; 1000])?;
        keep(&cache, "https://example.org/two.png", &[2; 234])?;
        // Not images yet.
        fs::create_dir(cache.folder.join(PARTIAL))?;
        fs::write(cache.folder.join(PARTIAL).join("x"), [3; 50])?;
        // Not the cache's, so that no cleaning would take it.
        fs::write(cache.folder.join("notes.txt"), [4; 60])?;

        assert_eq!(cache.size().await, Ok(1234));
        fs::remove_file(file_of(&cache, "https://example.org/one.png"))?;
        assert_eq!(cache.size().await, Ok(234));
        Ok(())
    }

    // --- What the callers count on ------------------------------------------

    /// With the only thread for blocking work taken, every call waits for
    /// it: none does its work on the thread of the async tasks.
    #[test]
    fn no_call_blocks_the_runtime() -> TestResult {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()?;
        runtime.block_on(async {
            let (_dir, cache) = cache()?;
            let address = "https://example.org/a.png";
            keep(&cache, address, PNG)?;
            let (release, released) = std::sync::mpsc::channel::<()>();
            let busy = tokio::task::spawn_blocking(move || released.recv());

            let wait = Duration::from_millis(20);
            assert!(timeout(wait, cache.download(address)).await.is_err());
            assert!(timeout(wait, cache.find(address)).await.is_err());
            assert!(timeout(wait, cache.size()).await.is_err());
            assert!(timeout(wait, cache.retain(Vec::new())).await.is_err());
            assert!(file_of(&cache, address).exists());

            drop(release);
            assert!(busy.await?.is_err());
            Ok(())
        })
    }

    #[tokio::test]
    async fn debug_shows_neither_the_folder_nor_the_file() -> TestResult {
        let (_dir, cache) = cache()?;
        let address = format!("http://127.0.0.1:65535{PHOTO}");
        keep(&cache, &address, PNG)?;
        let image = cache.find(&address).await?;
        assert!(image.is_some());
        assert_private(&format!("{cache:?} {image:?}"), &cache, &address);
        Ok(())
    }

    // --- The log ------------------------------------------------------------

    /// The disk work logs nothing: it runs on other threads, where this
    /// capture would not see it.
    #[tokio::test]
    async fn the_log_shows_nothing_private() -> TestResult {
        let log = LogCapture::start();
        let mut server = Server::new_async().await;
        server
            .mock("GET", PHOTO)
            .with_status(503)
            .expect(1)
            .create_async()
            .await;
        server
            .mock("GET", PHOTO)
            .with_body("<html>")
            .expect(1)
            .create_async()
            .await;
        server
            .mock("GET", PHOTO)
            .with_body(PNG)
            .create_async()
            .await;
        let (_dir, cache) = cache()?;
        let address = format!("{}{PHOTO}", server.url());

        assert!(cache.download(&address).await.is_err());
        assert!(cache.download(&address).await.is_err());
        cache.download(&address).await?;
        cache.size().await?;
        cache.retain(Vec::new()).await?;

        let log = log.text();
        assert!(log.contains("media_type=\"image/png\""), "{log}");
        assert_private(&log, &cache, &address);
        Ok(())
    }
}
