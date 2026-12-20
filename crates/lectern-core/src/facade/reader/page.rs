// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `open_article`: the text of an article, made into its page, which the core
//! keeps in `Inner::last_page` for `resolve` to serve. Written by TAR-092
//! (`reader/page.rs` has the generator; this file reads the text from the
//! library and the sizes of the images from the cache, with
//! `ImageCache::find_id` and `image_size`). The promise is in
//! [`ReaderDoor::open_article`](super::ReaderDoor::open_article).
//!
//! The generator is a function of its arguments, which it does not read from
//! anywhere: this is where the library and the cache are read, and the work
//! of the generator, which takes as long as the article is long, is done on a
//! thread for blocking work and not on the runtime.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::PathBuf;

use crate::content::images::ImageCache;
use crate::facade::app::{locked, Core};
use crate::facade::task::Attempt;
use crate::facade::FacadeError;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::content::{self, Text};
use crate::library::types::ItemId;
use crate::library::{items, LibraryError};
use crate::reader::page::{self, Header, ImageSizes, Page};
use crate::reader::scheme::ImageId;
use crate::reader::ReaderError;
use crate::secrets::SecretStore;

/// How many of the images that an article cites are looked for in the cache.
/// An article that cites more shows the first ones with their sizes and the
/// others as their alternative text: a list of a hundred thousand addresses
/// must not be a hundred thousand reads of the disk.
const MAX_IMAGES_LOOKED_FOR: usize = 2_000;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn open_article(&self, item: ItemId, header: Header) -> Attempt<Page> {
        // Numbered here, when the call is made, and not when it begins to
        // work: the page kept is that of the call made last.
        let number = self.ask_page();
        let stored = self.read(move |connection| {
            let found = items::get(connection, item)?;
            Ok((found, content::get(connection, item)?))
        });
        let cache = locked(&self.inner.heavy)
            .as_ref()
            .map(|heavy| heavy.images.clone());
        let core = self.clone();
        Attempt::spawn(&self.inner.runtime, async move {
            let (found, text) = match stored.await {
                // A text that cannot be read is a text that is not there.
                Err(FacadeError::Library(LibraryError::InvalidData)) => {
                    return Err(ReaderError::Page.into());
                }
                other => other?,
            };
            let Text::Ready(text) = text else {
                return Err(ReaderError::Page.into());
            };
            let sizes = match &cache {
                Some(cache) => sizes_of(cache, &text.images).await,
                None => ImageSizes::new(),
            };
            let page =
                tokio::task::spawn_blocking(move || page::render(&found, &text, &sizes, &header))
                    .await
                    // Only a runtime that is shutting down drops the work.
                    .map_err(|_| FacadeError::Closed)??;
            core.keep_page(number, item, page.clone());
            Ok(page)
        })
    }
}

/// The sizes of the images, by id, of those that the cache has: `None` for one
/// that is there and whose header does not say its size. One that is not there,
/// one that cannot be read, and one over the limit of pixels (the cache stored
/// it before there was a limit) are not in the map, and the page shows their
/// alternative text.
async fn sizes_of(cache: &ImageCache, addresses: &[String]) -> ImageSizes {
    let mut sizes = ImageSizes::new();
    for address in addresses.iter().take(MAX_IMAGES_LOOKED_FOR) {
        let Some(id) = ImageId::of(address) else {
            continue;
        };
        if sizes.contains_key(&id) {
            continue;
        }
        let Ok(Some(found)) = cache.find_id(&id).await else {
            continue;
        };
        if let Some(size) = size_of(found.path).await {
            sizes.insert(id, size);
        }
    }
    sizes
}

/// The size that the first bytes of the file at `path` say; the outer `None`
/// when the file cannot be read or has too many pixels to be shown.
async fn size_of(path: PathBuf) -> Option<Option<(u32, u32)>> {
    let head = tokio::task::spawn_blocking(move || -> io::Result<Vec<u8>> {
        let mut head = Vec::new();
        File::open(path)?
            .take(page::HEAD_BYTES as u64)
            .read_to_end(&mut head)?;
        Ok(head)
    })
    .await
    .ok()?
    .ok()?;
    match page::image_size(&head) {
        Ok(Some((width, height)))
            if u64::from(width) * u64::from(height) > page::MAX_IMAGE_PIXELS =>
        {
            None
        }
        Ok(size) => Some(size),
        Err(_) => Some(None),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use jiff::Timestamp;
    use mockito::Server;

    use super::*;
    use crate::facade::items::support::{text, World};
    use crate::library::types::{ContentSource, Residence};

    /// The first bytes of a PNG that says it is `width` by `height`.
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(width.to_be_bytes());
        png.extend(height.to_be_bytes());
        png.extend(b"\x08\x06\0\0\0 and the rest");
        png
    }

    /// An article with `markdown` for its text, in a world with its cache.
    async fn article(world: &World, markdown: &str, images: &[&str]) -> ItemId {
        let item = world.article(Residence::Local, 100).await;
        let mut stored = text(markdown);
        stored.images = images.iter().map(|image| (*image).to_owned()).collect();
        world
            .sql(move |connection| content::store(connection, item, &stored))
            .await;
        item
    }

    #[tokio::test]
    async fn the_page_of_an_article_is_made_from_its_text_and_kept_for_resolve() {
        let world = World::new().await;
        world.install_heavy();
        let item = article(&world, "# Walnut\n\nA *desk* of walnut.\n", &[]).await;
        let header = Header {
            source: Some("Example News".to_owned()),
            ..Header::default()
        };

        let page = world.core.open_article(item, header).await.expect("a page");

        assert!(page.html.starts_with("<!doctype html>"), "{}", page.html);
        assert!(page.html.contains("A <em>desk</em> of walnut."));
        assert!(page.html.contains("Example News"));
        assert!(page
            .html
            .contains("<h1 class=\"reader-title\" dir=\"auto\">Article 100</h1>"));
        assert_eq!(
            world.core.kept_page(item).as_deref(),
            Some(&page),
            "the page kept is the one that was answered"
        );
        // Another article is not the one that was opened.
        assert!(world.core.kept_page(ItemId(404)).is_none());
    }

    #[tokio::test]
    async fn the_page_kept_is_that_of_the_call_made_last_whichever_ends_first() {
        let world = World::new().await;
        world.install_heavy();
        let one = article(&world, "One.", &[]).await;
        let two = world.article(Residence::Local, 200).await;
        world
            .sql(move |c| content::store(c, two, &text("Two.")))
            .await;

        // Made in this order; the answers are awaited in the other.
        let first = world.core.open_article(one, Header::default());
        let second = world.core.open_article(two, Header::default());
        assert!(second.await.is_ok());
        assert!(first.await.is_ok());
        assert!(world.core.kept_page(one).is_none());
        assert!(world.core.kept_page(two).is_some());

        // And in the order they were made.
        let first = world.core.open_article(one, Header::default());
        let second = world.core.open_article(two, Header::default());
        assert!(first.await.is_ok());
        assert!(second.await.is_ok());
        assert!(world.core.kept_page(one).is_none());
        assert!(world.core.kept_page(two).is_some());

        // Asking for the first again is asking for it last.
        assert!(world
            .core
            .open_article(one, Header::default())
            .await
            .is_ok());
        assert!(world.core.kept_page(one).is_some());
        assert!(world.core.kept_page(two).is_none());
    }

    #[tokio::test]
    async fn an_article_with_no_text_or_with_a_text_that_cannot_be_read_is_a_page_error() {
        let world = World::new().await;
        world.install_heavy();
        // Never fetched.
        let none = world.article(Residence::Local, 100).await;
        // Marked as not to be had.
        let gone = world.article(Residence::Local, 200).await;
        world
            .sql(move |c| {
                content::mark_unavailable(c, gone, ContentSource::Local, Timestamp::UNIX_EPOCH)
            })
            .await;
        // Damaged.
        let damaged = world.article(Residence::Local, 300).await;
        world
            .sql(move |c| content::store(c, damaged, &text("Text.")))
            .await;
        world
            .sql(move |c| {
                c.pragma_update(None, "ignore_check_constraints", true)?;
                c.execute(
                    "UPDATE content SET images = CAST(x'5b22ff225d' AS TEXT) WHERE item_id = ?1",
                    [damaged],
                )?;
                c.pragma_update(None, "ignore_check_constraints", false)?;
                Ok(())
            })
            .await;
        for item in [none, gone, damaged] {
            assert_eq!(
                world.core.open_article(item, Header::default()).await,
                Err(FacadeError::Reader(ReaderError::Page)),
                "{item:?}"
            );
            assert!(world.core.kept_page(item).is_none());
        }
        // An article that is not in the library is not there.
        assert_eq!(
            world
                .core
                .open_article(ItemId(404), Header::default())
                .await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
    }

    #[tokio::test]
    async fn a_text_over_the_limit_of_the_page_is_a_page_error_and_keeps_nothing() {
        let world = World::new().await;
        world.install_heavy();
        let item = article(&world, &"a ".repeat(9 * 1024 * 1024), &[]).await;
        assert_eq!(
            world.core.open_article(item, Header::default()).await,
            Err(FacadeError::Reader(ReaderError::Page))
        );
        assert!(world.core.kept_page(item).is_none());
    }

    #[tokio::test]
    async fn the_images_of_the_cache_are_shown_with_their_sizes_and_the_others_are_their_text() {
        let world = World::new().await;
        let cache = world.install_heavy();
        let mut server = Server::new_async().await;
        let mut address = |path: &str, body: Vec<u8>| {
            server.mock("GET", path).with_body(body).create();
            format!("{}{path}", server.url())
        };
        let sized = address("/sized.png", png(640, 480));
        // Not a size that its header has.
        let unsized_ = address("/unsized.png", b"\x89PNG\r\n\x1a\n and the rest".to_vec());
        let absent = format!("{}/absent.png", server.url());
        for address in [&sized, &unsized_] {
            cache.download(address).await.expect("an image");
        }
        // One that the cache kept before there was a limit, and one that cannot
        // be read, which is a folder.
        let big = format!("{}/big.png", server.url());
        let folder = world.folder.path().join("images");
        let name = |address: &str| ImageId::of(address).expect("an id").as_str().to_owned();
        fs::write(folder.join(name(&big)), png(16_383, 16_383)).expect("a file");
        let unreadable = format!("{}/unreadable.png", server.url());
        fs::create_dir(folder.join(name(&unreadable))).expect("a folder");
        let markdown = format!(
            "![sized]({sized}) ![unsized]({unsized_}) ![absent]({absent}) ![big]({big}) \
             ![unreadable]({unreadable})\n"
        );
        let item = article(
            &world,
            &markdown,
            &[&sized, &unsized_, &absent, &big, &unreadable, &sized],
        )
        .await;

        let page = world
            .core
            .open_article(item, Header::default())
            .await
            .expect("a page");

        let image = |address: &str| format!("lectern://image/{}", name(address));
        let html = &page.html;
        assert!(
            html.contains(&format!(
                "<img src=\"{}\" alt=\"sized\" width=\"640\" height=\"480\"",
                image(&sized)
            )),
            "{html}"
        );
        assert!(
            html.contains(&format!(
                "<img src=\"{}\" alt=\"unsized\" loading",
                image(&unsized_)
            )),
            "{html}"
        );
        for gone in ["absent", "big", "unreadable"] {
            assert!(!html.contains(&format!("alt=\"{gone}\"")), "{gone}: {html}");
            assert!(html.contains(gone), "{gone}: {html}");
        }
        // The address of the source never goes into the page.
        assert!(!html.contains("http://"), "{html}");
        assert_eq!(html.matches("<img").count(), 2, "{html}");
    }

    #[tokio::test]
    async fn without_a_cache_the_page_is_made_with_the_text_of_its_images() {
        let world = World::new().await;
        // No `install_heavy`: the startup could not build the cache.
        let item = article(
            &world,
            "![a picture](https://example.org/a.png)\n",
            &["https://example.org/a.png"],
        )
        .await;
        let page = world
            .core
            .open_article(item, Header::default())
            .await
            .expect("a page");
        assert!(page.html.contains("a picture"));
        assert!(!page.html.contains("<img"));
    }

    #[tokio::test]
    async fn a_core_that_closed_answers_closed_and_keeps_nothing() {
        let world = World::new().await;
        world.install_heavy();
        let item = article(&world, "Text.", &[]).await;
        world.core.close().await.expect("a core that closes");
        assert_eq!(
            world.core.open_article(item, Header::default()).await,
            Err(FacadeError::Closed)
        );
        assert!(world.core.kept_page(item).is_none());
    }
}
