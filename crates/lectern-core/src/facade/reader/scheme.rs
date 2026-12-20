// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `resolve`: the `lectern://` scheme as the core answers it. Written by
//! TAR-091 (`reader/scheme.rs`, `assets.rs` and `csp.rs` hold the rules; this
//! file asks `Inner::last_page` for the article, the cache of images
//! (`ImageCache::find_id`) for an image, `Paths::reader` (`assets::find`) for
//! a file of the reader and `Paths::shipped_fonts` and `Paths::fonts`
//! (`fonts::read`) for a font). The promise is in
//! [`ReaderDoor::resolve`](super::ReaderDoor::resolve).

use tokio::sync::Semaphore;

use super::super::app::locked;
use crate::content::images::media_type;
use crate::facade::app::Core;
use crate::facade::task::Attempt;
use crate::facade::FacadeError;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::types::ItemId;
use crate::reader::scheme::{self, Found, ImageId, Response, Route};
use crate::reader::{assets, csp, fonts, ReaderError};
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn resolve(&self, address: String) -> Attempt<Response> {
        if self.inner.life.is_closing() {
            return Attempt::ready(Err(FacadeError::Closed));
        }
        let core = self.clone();
        Attempt::spawn(
            &self.inner.runtime,
            async move { core.serve(address).await },
        )
    }

    /// The answer for an address: a `404` for what is not exactly one of the four
    /// routes (an address that is too long among them) and for what is not
    /// there, and the headers of what it is for what is.
    async fn serve(&self, address: String) -> Result<Response, FacadeError> {
        let Ok(route) = Route::parse(&address) else {
            return Ok(scheme::bare(404));
        };
        let found = self.found(&route).await?;
        Ok(scheme::answer(&route, found)?)
    }

    /// What the route names, from where it lives: the page that `open_article`
    /// made last, a file of the installed `reader/`, an image of the cache, a
    /// font of the two folders. `None` when it is not there. A failure of the
    /// disk is an error: the core itself failed.
    async fn found(&self, route: &Route) -> Result<Option<Found>, FacadeError> {
        match route {
            Route::Article(item) => Ok(self.last_page_of(*item)),
            Route::Asset(path) => {
                let folder = self.inner.paths.reader.clone();
                let path = path.clone();
                self.blocking(move || assets::find(&folder, &path)).await
            }
            Route::Image(id) => self.image_of(id).await,
            Route::Font(file) => {
                let shipped = self.inner.paths.shipped_fonts.clone();
                let imported = self.inner.paths.fonts.clone();
                let file = file.clone();
                self.blocking(move || fonts::read(&shipped, &imported, &file))
                    .await
            }
        }
    }

    /// The page of the article if it is the one that was opened last.
    fn last_page_of(&self, item: ItemId) -> Option<Found> {
        let page = self.kept_page(item)?;
        Some(Found {
            mime: csp::HTML.to_owned(),
            body: page.html.clone().into_bytes(),
        })
    }

    /// The image in the cache with this id and its bytes, never decoded here.
    /// The file is read once and its type is the one its own bytes say (the
    /// cache looks at the first of them, as [`media_type`] does): a file that
    /// is changed between the cache's look and the reading is the file that
    /// was read, whatever it is.
    async fn image_of(&self, id: &ImageId) -> Result<Option<Found>, FacadeError> {
        let Some(cache) = locked(&self.inner.heavy)
            .as_ref()
            .map(|heavy| heavy.images.clone())
        else {
            return Ok(None);
        };
        let Some(image) = cache.find_id(id).await? else {
            return Ok(None);
        };
        let path = image.path;
        let body = self.blocking(move || assets::read_plain(&path)).await?;
        Ok(body.and_then(|body| {
            let mime = media_type(&body)?;
            Some(Found {
                mime: mime.to_owned(),
                body,
            })
        }))
    }

    /// Runs a read of the disk off the thread that polls, with no more than
    /// [`MAX_READS`] at once: a page that asks for a thousand images does not
    /// get a thread, and a body in memory, for each of them.
    async fn blocking<T: Send + 'static>(
        &self,
        read: impl FnOnce() -> Result<T, ReaderError> + Send + 'static,
    ) -> Result<T, FacadeError> {
        let turn = READS.acquire().await.map_err(|_| FacadeError::Closed)?;
        let read = self.inner.runtime.spawn_blocking(move || {
            let result = read();
            drop(turn);
            result
        });
        read.await
            .map_err(|_| FacadeError::Closed)?
            .map_err(FacadeError::from)
    }
}

/// The most reads of a file that the scheme does at one time.
const MAX_READS: usize = 8;

/// The turns of those reads, for every core of the process: it is the disk's
/// limit and not the core's.
static READS: Semaphore = Semaphore::const_new(MAX_READS);

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::sync::Arc;

    use jiff::Timestamp;
    use tempfile::TempDir;
    use tokio::runtime::Handle;

    use super::*;
    use crate::content::fetch::Fetcher;
    use crate::content::images::ImageCache;
    use crate::facade::app::Heavy;
    use crate::facade::paths::Paths;
    use crate::facade::state::Network;
    use crate::instapaper::fake::{FakeConnector, FakeInstapaper};
    use crate::library::connection::Library;
    use crate::library::types::TextDirection;
    use crate::reader::page::Page;
    use crate::secrets::MemorySecretStore;
    use crate::sync::prefetch::Prefetcher;

    type TestCore = Core<FakeConnector, MemorySecretStore>;

    /// A core whose folders are in a folder of its own, with the cache of images
    /// built as the startup builds it.
    async fn world() -> (TestCore, TempDir) {
        let folder = tempfile::tempdir().expect("a folder");
        let fake = FakeInstapaper::new();
        let core = TestCore::from_library(
            Library::open_in_memory().await.expect("a library"),
            Paths::in_memory(folder.path().join("images")),
            Handle::current(),
            fake.connector(),
            Arc::new(MemorySecretStore::default()),
            Arc::new(Timestamp::now),
            Network::Offline,
        )
        .await
        .expect("a core");
        let images = folder.path().join("images");
        let cache = ImageCache::new(&images).expect("a cache");
        let prefetcher = Prefetcher::new(
            core.library().expect("a library"),
            Fetcher::new().expect("a fetcher"),
            cache.clone(),
            &images,
        );
        *locked(&core.inner.heavy) = Some(Heavy {
            prefetcher,
            images: cache,
        });
        (core, folder)
    }

    fn page(html: &str) -> Page {
        Page {
            html: html.to_owned(),
            language: None,
            direction: TextDirection::LeftToRight,
        }
    }

    async fn found(core: &TestCore, route: &Route) -> Option<Found> {
        core.found(route).await.expect("no failure")
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    #[tokio::test]
    async fn the_article_is_the_page_that_was_opened_last_and_no_other() {
        let (core, _folder) = world().await;
        let route = |id| Route::Article(ItemId(id));
        assert_eq!(found(&core, &route(5)).await, None);
        assert!(core.keep_page(1, ItemId(5), page("<p>five")));
        let got = found(&core, &route(5)).await.expect("the page");
        assert_eq!(got.mime, "text/html; charset=utf-8");
        assert_eq!(got.body, b"<p>five");
        assert_eq!(found(&core, &route(6)).await, None);
        assert_eq!(found(&core, &route(0)).await, None);
        // A page that replaces it takes its place; the old one is gone.
        assert!(core.keep_page(2, ItemId(6), page("<p>six")));
        assert_eq!(found(&core, &route(5)).await, None);
        assert_eq!(found(&core, &route(6)).await.expect("six").body, b"<p>six");
        // And what is answered is the page with the article's headers.
        let route = Route::Article(ItemId(6));
        let answer = scheme::answer(&route, found(&core, &route).await).expect("an answer");
        assert_eq!(answer.status, 200);
        assert_eq!(answer.headers, csp::headers_of(csp::Kind::Article));
    }

    #[tokio::test]
    async fn a_file_of_the_installed_folder_is_served_and_nothing_outside_it() {
        let (core, folder) = world().await;
        let reader = folder.path().join("reader");
        fs::create_dir_all(reader.join("vendor")).expect("folders");
        fs::write(reader.join("shell.html"), b"<p>shell").expect("a file");
        fs::write(reader.join("vendor/view.js"), b"export {}").expect("a file");
        fs::write(reader.join("notes.md"), b"x").expect("a file");
        fs::write(folder.path().join("secret.js"), b"SECRET").expect("a file");
        symlink(folder.path().join("secret.js"), reader.join("leak.js")).expect("a link");
        let asset = |path: &str| Route::Asset(path.to_owned());
        let shell = found(&core, &asset("shell.html")).await.expect("the shell");
        assert_eq!(
            (shell.mime.as_str(), shell.body),
            (csp::HTML, b"<p>shell".to_vec())
        );
        let script = found(&core, &asset("vendor/view.js"))
            .await
            .expect("a script");
        assert_eq!(script.mime, csp::JAVASCRIPT);
        for path in [
            "missing.js",
            "notes.md",
            "leak.js",
            "../secret.js",
            "vendor",
        ] {
            assert_eq!(found(&core, &asset(path)).await, None, "{path}");
        }
        // A core whose folder is not there has no files, and no error.
        let (alone, _other) = world().await;
        assert_eq!(found(&alone, &asset("shell.html")).await, None);
    }

    #[tokio::test]
    async fn an_image_of_the_cache_is_served_by_its_id_with_the_type_of_its_bytes() {
        let (core, folder) = world().await;
        let id = ImageId::of("https://a.test/b.png").expect("an id");
        let images = folder.path().join("images");
        fs::create_dir_all(&images).expect("a folder");
        let mut file = PNG.to_vec();
        file.extend_from_slice(b"rest of the picture");
        fs::write(images.join(id.as_str()), &file).expect("a file");
        let got = found(&core, &Route::Image(id.clone()))
            .await
            .expect("the image");
        assert_eq!(got.mime, "image/png");
        assert_eq!(got.body, file);
        let answer = scheme::answer(&Route::Image(id.clone()), Some(got)).expect("an answer");
        assert_eq!(answer.status, 200);
        assert_eq!(answer.headers, csp::headers_of(csp::Kind::Inert));
        // An id that the cache does not have, and one whose file is not an image.
        let other = ImageId::of("https://a.test/c.png").expect("an id");
        assert_eq!(found(&core, &Route::Image(other.clone())).await, None);
        fs::write(images.join(other.as_str()), b"<script>alert(1)</script>").expect("a file");
        assert_eq!(found(&core, &Route::Image(other)).await, None);
        // A link in its place leads nowhere.
        let third = ImageId::of("https://a.test/d.png").expect("an id");
        fs::write(folder.path().join("secret"), PNG).expect("a file");
        symlink(folder.path().join("secret"), images.join(third.as_str())).expect("a link");
        assert_eq!(found(&core, &Route::Image(third)).await, None);
        // With no cache (the startup could not build it) there is no image.
        *locked(&core.inner.heavy) = None;
        assert_eq!(found(&core, &Route::Image(id)).await, None);
    }

    #[tokio::test]
    async fn an_svg_of_the_cache_is_served_with_the_sandbox() {
        let (core, folder) = world().await;
        let id = ImageId::of("https://a.test/b.svg").expect("an id");
        let images = folder.path().join("images");
        fs::create_dir_all(&images).expect("a folder");
        fs::write(
            images.join(id.as_str()),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>1</script></svg>",
        )
        .expect("a file");
        let route = Route::Image(id);
        let answer = scheme::answer(&route, found(&core, &route).await).expect("an answer");
        assert_eq!(
            (answer.status, answer.mime.as_str()),
            (200, "image/svg+xml")
        );
        assert_eq!(answer.headers, csp::headers_of(csp::Kind::Inert));
    }

    #[tokio::test]
    async fn an_address_that_is_too_long_or_not_ours_is_a_404_with_no_body() {
        let (core, _folder) = world().await;
        let long = format!("lectern://reader/{}", "a".repeat(100_000));
        let answer = core.resolve(long).await.expect("an answer");
        assert_eq!(answer.status, 404);
        assert!(answer.body.is_empty());
        for address in [
            "",
            "http://example.test/",
            "lectern://evil/x",
            "lectern://reader/../x",
        ] {
            let answer = core.resolve(address.to_owned()).await.expect("an answer");
            assert_eq!(answer.status, 404, "{address:?}");
            assert!(answer.body.is_empty());
            assert_eq!(answer.headers, csp::bare_headers());
        }
    }

    #[tokio::test]
    async fn the_page_of_a_core_that_is_closing_is_an_error_and_not_an_answer() {
        let (core, _folder) = world().await;
        core.inner.life.begin_closing();
        assert_eq!(
            core.resolve("lectern://reader/shell.html".to_owned()).await,
            Err(FacadeError::Closed)
        );
    }

    #[tokio::test]
    async fn every_hostile_address_is_a_404_with_no_body_and_nothing_is_read() {
        let (core, folder) = world().await;
        // Something to steal beside the reader and inside it.
        let reader = folder.path().join("reader");
        fs::create_dir_all(reader.join("vendor")).expect("folders");
        fs::write(reader.join("shell.html"), b"<p>shell").expect("a file");
        fs::write(folder.path().join("secret.js"), b"SECRET").expect("a file");
        for address in crate::reader::scheme::hostile::HOSTILE {
            let answer = core.resolve(address.to_owned()).await.expect("an answer");
            assert_eq!(answer.status, 404, "{address:?}");
            assert!(answer.body.is_empty(), "{address:?}");
            assert_eq!(answer.headers, csp::bare_headers(), "{address:?}");
        }
        // The same core serves the good one beside them.
        let good = core
            .resolve("lectern://reader/shell.html".to_owned())
            .await
            .expect("an answer");
        assert_eq!((good.status, good.body.as_slice()), (200, &b"<p>shell"[..]));
        assert_eq!(good.headers, csp::headers_of(csp::Kind::Shell));
    }

    #[tokio::test]
    async fn an_address_goes_end_to_end_to_the_page_the_file_and_the_image() {
        let (core, folder) = world().await;
        assert!(core.keep_page(1, ItemId(5), page("<p>five")));
        let got = core
            .resolve("lectern://reader/article/5".to_owned())
            .await
            .expect("an answer");
        assert_eq!(got.status, 200);
        assert_eq!(got.mime, "text/html; charset=utf-8");
        assert_eq!(got.headers, csp::headers_of(csp::Kind::Article));
        for other in ["lectern://reader/article/6", "lectern://reader/article/05"] {
            assert_eq!(
                core.resolve(other.to_owned())
                    .await
                    .expect("an answer")
                    .status,
                404
            );
        }
        let id = ImageId::of("https://a.test/b.png").expect("an id");
        let images = folder.path().join("images");
        fs::create_dir_all(&images).expect("a folder");
        fs::write(images.join(id.as_str()), PNG).expect("a file");
        let image = core
            .resolve(Route::Image(id).address().expect("an address"))
            .await
            .expect("an answer");
        assert_eq!((image.status, image.mime.as_str()), (200, "image/png"));
        assert_eq!(image.body, PNG);
        // The address of the source is no route: the page cannot ask for it.
        let by_address = core
            .resolve("lectern://image/https%3A%2F%2Fa.test%2Fb.png".to_owned())
            .await
            .expect("an answer");
        assert_eq!(by_address.status, 404);
    }

    #[tokio::test]
    async fn a_read_is_done_off_the_thread_that_polls() {
        let (core, _folder) = world().await;
        let polling = std::thread::current().id();
        let id = core
            .blocking(|| Ok(std::thread::current().id()))
            .await
            .expect("a read");
        assert_ne!(id, polling);
    }

    #[tokio::test]
    async fn eight_reads_are_at_once_in_the_disk_and_never_more() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        use std::sync::{Condvar, Mutex};
        use std::time::Duration;
        let (core, _folder) = world().await;
        // Forty reads ask at once. The first eight wait for each other, so that
        // the ceiling is reached, and the others come after: no read is among
        // more than eight. (The wait ends by itself if the ceiling is lower, so
        // that a broken limit is a failure and not a hang.)
        let active = Arc::new((Mutex::new(0_usize), Condvar::new()));
        let most = Arc::new(AtomicUsize::new(0));
        let reached = Arc::new(AtomicBool::new(false));
        let mut reads = tokio::task::JoinSet::new();
        for _ in 0..40 {
            let (core, active, most, reached) =
                (core.clone(), active.clone(), most.clone(), reached.clone());
            reads.spawn(async move {
                core.blocking(move || {
                    let (count, signal) = &*active;
                    let mut now = count.lock().expect("a lock");
                    *now += 1;
                    most.fetch_max(*now, SeqCst);
                    if *now == 8 {
                        reached.store(true, SeqCst);
                        signal.notify_all();
                    }
                    let (mut now, _) = signal
                        .wait_timeout_while(now, Duration::from_secs(5), |now| {
                            *now < 8 && !reached.load(SeqCst)
                        })
                        .expect("a wait");
                    // Leave after the others have seen the count.
                    std::thread::sleep(Duration::from_millis(1));
                    *now -= 1;
                    Ok(())
                })
                .await
            });
        }
        while let Some(done) = reads.join_next().await {
            done.expect("a task").expect("a read");
        }
        assert!(reached.load(SeqCst));
        assert_eq!(most.load(SeqCst), 8);
    }

    #[tokio::test]
    async fn a_failure_of_the_disk_is_an_error_of_the_core_and_not_a_404() {
        let (core, folder) = world().await;
        let reader = folder.path().join("reader");
        fs::create_dir_all(&reader).expect("a folder");
        // Two links that lead to each other: no answer about the file.
        symlink("b", reader.join("a")).expect("a link");
        symlink("a", reader.join("b")).expect("a link");
        let got = core.resolve("lectern://reader/a/x.js".to_owned()).await;
        assert!(matches!(got, Err(FacadeError::Io(_))), "{got:?}");
        // What is merely not there is a 404.
        let got = core.resolve("lectern://reader/c/x.js".to_owned()).await;
        assert_eq!(got.expect("an answer").status, 404);
    }

    /// An image that changes between the look of the cache at its type and the
    /// reading of its bytes: a PNG and an SVG take turns in the same place. What
    /// is served says what it is by its own bytes, never by the other.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_image_is_served_with_the_type_of_the_bytes_that_are_served() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let (core, folder) = world().await;
        let id = ImageId::of("https://a.test/b.png").expect("an id");
        let images = folder.path().join("images");
        fs::create_dir_all(&images).expect("a folder");
        let place = images.join(id.as_str());
        let svg: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>1</script></svg>";
        fs::write(&place, PNG).expect("a file");
        let stop = Arc::new(AtomicBool::new(false));
        let (flag, outer, target) = (stop.clone(), folder.path().to_owned(), place.clone());
        let swapper = std::thread::spawn(move || {
            while !flag.load(SeqCst) {
                for bytes in [svg, PNG] {
                    fs::write(outer.join("next"), bytes).expect("a file");
                    fs::rename(outer.join("next"), &target).expect("a rename");
                }
            }
        });
        let address = Route::Image(id).address().expect("an address");
        let mut served = 0;
        for _ in 0..5_000 {
            let got = core.resolve(address.clone()).await.expect("an answer");
            if got.status != 200 {
                continue;
            }
            served += 1;
            let mime = if got.body.starts_with(b"<svg") {
                "image/svg+xml"
            } else {
                "image/png"
            };
            assert_eq!(got.mime, mime);
            assert_eq!(got.headers, csp::headers_of(csp::Kind::Inert));
        }
        stop.store(true, SeqCst);
        swapper.join().expect("the swapper");
        assert!(served > 0);
    }

    /// The file of the cache swapped for a link to a file outside while it is
    /// read: what the link leads to is never served.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_image_swapped_for_a_link_while_it_is_read_never_gives_what_it_leads_to() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let (core, folder) = world().await;
        let id = ImageId::of("https://a.test/b.png").expect("an id");
        let images = folder.path().join("images");
        fs::create_dir_all(&images).expect("a folder");
        let place = images.join(id.as_str());
        let mut secret = PNG.to_vec();
        secret.extend_from_slice(b"SECRET");
        fs::write(folder.path().join("secret.png"), &secret).expect("a file");
        fs::write(folder.path().join("good.png"), PNG).expect("a file");
        let stop = Arc::new(AtomicBool::new(false));
        let (flag, outer, target) = (stop.clone(), folder.path().to_owned(), place.clone());
        let swapper = std::thread::spawn(move || {
            while !flag.load(SeqCst) {
                let _ = symlink(outer.join("secret.png"), outer.join("next"));
                let _ = fs::rename(outer.join("next"), &target);
                let _ = fs::hard_link(outer.join("good.png"), outer.join("next"));
                let _ = fs::rename(outer.join("next"), &target);
            }
        });
        let address = Route::Image(id).address().expect("an address");
        let mut leaked = false;
        for _ in 0..20_000 {
            let got = core.resolve(address.clone()).await;
            leaked |= got.is_ok_and(|got| got.body.ends_with(b"SECRET"));
        }
        stop.store(true, SeqCst);
        swapper.join().expect("the swapper");
        assert!(!leaked);
    }

    /// Waits for `fonts::read` (TAR-093): until it is built, a font is an error
    /// that says so. It is the test of the two folders and their order.
    #[tokio::test]
    async fn a_font_is_the_shipped_one_before_the_imported_one() {
        let (core, _folder) = world().await;
        let (shipped, imported) = (
            core.inner.paths.shipped_fonts.clone(),
            core.inner.paths.fonts.clone(),
        );
        fs::create_dir_all(&shipped).expect("a folder");
        fs::create_dir_all(&imported).expect("a folder");
        let name = |digit: &str, extension: &str| format!("{}.{extension}", digit.repeat(64));
        fs::write(shipped.join(name("a", "ttf")), b"shipped").expect("a file");
        fs::write(imported.join(name("a", "ttf")), b"imported").expect("a file");
        fs::write(imported.join(name("b", "ttf")), b"imported only").expect("a file");
        fs::write(shipped.join(name("c", "ttf")), b"shipped only").expect("a file");
        let body = |digit: &str| {
            let address = format!("lectern://fonts/{}", name(digit, "ttf"));
            let core = core.clone();
            async move { core.resolve(address).await.expect("an answer") }
        };
        assert_eq!(body("a").await.body, b"shipped");
        assert_eq!(body("b").await.body, b"imported only");
        assert_eq!(body("c").await.body, b"shipped only");
        assert_eq!(body("d").await.status, 404);
    }
}
