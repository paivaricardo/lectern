// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `list`, `rows`, `item`, `search`, `search_page`, `text`, `image` and
//! `download_again`.
//!
//! The queries are `Attempt`s and are not in a queue: they read the library as
//! it is when they run, and dropping one stops the wait.
//!
//! - **The rows.** A row is made in one place ([`rows_of`]) from the articles
//!   of a page: the state of the texts comes from one query that reads no
//!   Markdown (`content::stored`), the titles of the folders from one list, so
//!   a page of 20,000 articles costs what its own rows cost.
//! - **The search** goes through the gate (`core.inner.search`): the place is
//!   taken in the method, and the guard goes **into the closure of the library
//!   call**, which looks at it first, so a search that the next one replaced
//!   does nothing even when it is already in the library's queue.
//! - **The text** of an article is read from the library. With none, and the
//!   network there, it is fetched from wherever the article is (the parse of
//!   the account when it works and the article lives on Instapaper, its page
//!   otherwise), and the error says why when it cannot be. Offline it is
//!   `NotDownloaded`, not an error. The images come after it, in a task of
//!   their own, and the event `Downloaded` says so **only when something new
//!   came**: the reader asks `image()` again and never `text()`, so nothing
//!   goes round in a circle.
//! - **`download_again`** leaves the stored text where it is until the new one
//!   is there: one write swaps them, so a close, a failure or a delete in the
//!   meantime finds the old one. It does nothing when there is nowhere to fetch
//!   another from.
//! - **The downloads** (the prefetch and the cache of images) are built by the
//!   startup, before the core is handed over: when they are not there, the
//!   building failed, the status says so, and a text that has to be fetched
//!   answers `ContentError::Setup` at once.

use std::collections::HashMap;
use std::sync::Arc;

use rusqlite::Connection;

use super::answer::Search;
use super::app::{locked, Core};
use super::events::{Came, Event};
use super::row::{ArticleText, Page, Row, TextState};
use super::state::{Network, Token};
use super::task::{Attempt, Task};
use super::FacadeError;
use crate::content::images::{CachedImage, ImageCache};
use crate::content::ContentError;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::content::{self, Stored};
use crate::library::items::{self, Cursor};
use crate::library::search::{self, Query, Scope};
use crate::library::types::{FolderId, Item, ItemId, Residence, View};
use crate::library::{folders, images, tags, LibraryError};
use crate::secrets::SecretStore;
use crate::sync::account;
use crate::sync::prefetch::{Fetched, Parse, Prefetcher};

/// The rows of these articles, in their order: the state of each text, the title
/// of each folder and the tags, read for the whole page.
fn rows_of(connection: &Connection, found: Vec<Item>) -> Result<Vec<Row>, LibraryError> {
    let ids: Vec<ItemId> = found.iter().map(|item| item.id).collect();
    let texts = content::stored(connection, &ids)?;
    let titles: HashMap<FolderId, String> = if found.iter().any(|item| item.folder_id.is_some()) {
        folders::list(connection)?
            .into_iter()
            .map(|folder| (folder.id, folder.title))
            .collect()
    } else {
        HashMap::new()
    };
    found
        .into_iter()
        .map(|item| {
            let text = match texts.get(&item.id) {
                Some(Stored::Ready { words }) => TextState::Ready { words: *words },
                Some(Stored::Unavailable) => TextState::Unavailable,
                None => TextState::NotDownloaded,
            };
            Ok(Row {
                tags: tags::of_item(connection, item.id)?,
                folder: item.folder_id.and_then(|id| titles.get(&id).cloned()),
                text,
                item,
            })
        })
        .collect()
}

/// How many of these addresses are in the cache.
async fn present(cache: &ImageCache, addresses: &[String]) -> usize {
    let mut count = 0;
    for address in addresses {
        if matches!(cache.find(address).await, Ok(Some(_))) {
            count += 1;
        }
    }
    count
}

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn list(&self, view: View, after: Option<Cursor>, limit: u32) -> Attempt<Page> {
        let limit = limit.max(1);
        self.read(move |connection| {
            // One more than asked, to know whether there is a next page.
            let mut found = items::list(connection, view, after, limit.saturating_add(1))?;
            let limit = usize::try_from(limit).unwrap_or(usize::MAX);
            let next = (found.len() > limit).then(|| {
                found.truncate(limit);
                found.last().map(Cursor::from)
            });
            Ok(Page {
                rows: rows_of(connection, found)?,
                next: next.flatten(),
            })
        })
    }

    pub(super) fn rows(&self, ids: Vec<ItemId>) -> Attempt<Vec<Row>> {
        self.read(move |connection| {
            let mut found = Vec::with_capacity(ids.len());
            for id in ids {
                match items::get(connection, id) {
                    Ok(item) => found.push(item),
                    // Gone since the screen heard of it.
                    Err(LibraryError::NotFound) => {}
                    Err(error) => return Err(error),
                }
            }
            rows_of(connection, found)
        })
    }

    pub(super) fn item(&self, item: ItemId) -> Attempt<Row> {
        self.read(move |connection| {
            let found = items::get(connection, item)?;
            rows_of(connection, vec![found])?
                .into_iter()
                .next()
                .ok_or(LibraryError::NotFound)
        })
    }

    pub(super) fn search(&self, scope: Scope, typed: String) -> Attempt<Option<Search>> {
        if self.inner.life.is_closing() {
            return Attempt::ready(Err(FacadeError::Closed));
        }
        // Nothing to look for is not a search, and does not replace one. The
        // text is not needed after the query is made from it.
        let query = Query::new(&typed);
        drop(typed);
        let Some(query) = query else {
            return Attempt::ready(Ok(None));
        };
        let library = match self.library() {
            Ok(library) => library,
            Err(error) => return Attempt::ready(Err(error)),
        };
        // The place at the gate, taken here: the searches keep their order,
        // and each one makes the ones before it stale.
        let turn = self.inner.search.begin();
        Attempt::spawn(&self.inner.runtime, async move {
            let Some(guard) = turn.wait().await else {
                return Ok(None);
            };
            let found = library
                .call(move |connection| {
                    // The guard is held by the closure, and looked at first: a
                    // search that was replaced while it waited in the queue of
                    // the library does nothing.
                    if !guard.is_current() {
                        return Ok(None);
                    }
                    search::search(connection, scope, &query).map(Some)
                })
                .await?;
            Ok(found.map(Search::new))
        })
    }

    pub(super) fn search_page(
        &self,
        search: Search,
        start: usize,
        limit: usize,
    ) -> Attempt<Vec<Row>> {
        self.read(move |connection| {
            let found = search.results().page(connection, start, limit)?;
            rows_of(connection, found)
        })
    }

    pub(super) fn text(&self, item: ItemId) -> Attempt<ArticleText> {
        if self.inner.life.is_closing() {
            return Attempt::ready(Err(FacadeError::Closed));
        }
        let core = self.clone();
        Attempt::spawn(&self.inner.runtime, async move { core.text_of(item).await })
    }

    pub(super) fn image(&self, address: String) -> Attempt<Option<CachedImage>> {
        if self.inner.life.is_closing() {
            return Attempt::ready(Err(FacadeError::Closed));
        }
        // With no cache (the startup could not build it) there is no image.
        let Some((_, cache)) = self.heavy_parts() else {
            return Attempt::ready(Ok(None));
        };
        Attempt::spawn(&self.inner.runtime, async move {
            Ok(cache.find(&address).await?)
        })
    }

    pub(super) fn download_again(&self, item: ItemId) -> Task<()> {
        let alive = match self.alive() {
            Ok(alive) => alive,
            Err(error) => return Task::ready(Err(error)),
        };
        // Nothing is changed before this is known.
        if self.network() == Network::Offline {
            return Task::ready(Err(FacadeError::Offline));
        }
        let core = self.clone();
        Task::spawn(&self.inner.runtime, async move {
            let _alive = alive;
            core.fetch_again(item).await
        })
    }

    // --- What the text needs ---------------------------------------------------------

    fn network(&self) -> Network {
        locked(&self.inner.session).network()
    }

    /// The prefetch and the cache of images, which the startup built before it
    /// handed over the core. Not there only if the building failed.
    fn heavy_parts(&self) -> Option<(Prefetcher, ImageCache)> {
        locked(&self.inner.heavy)
            .as_ref()
            .map(|heavy| (heavy.prefetcher.clone(), heavy.images.clone()))
    }

    /// The prefetch, or why there is none.
    fn prefetcher(&self) -> Result<Prefetcher, FacadeError> {
        self.heavy_parts()
            .map(|(prefetcher, _)| prefetcher)
            .ok_or(FacadeError::Content(ContentError::Setup))
    }

    /// The account whose parse gives the text of an article that lives on
    /// Instapaper: only while it is connected, the switch is on and its token
    /// is not refused.
    async fn parse(&self) -> Result<Option<Parse<C::Api>>, FacadeError> {
        let syncing = self.library()?.call(|c| account::is_syncing(c)).await?;
        if !syncing {
            return Ok(None);
        }
        // Only a client whose token works: with it refused the account is not
        // asked for what it would refuse, and the page of the article is
        // fetched instead, as reading goes on.
        let client = {
            let session = locked(&self.inner.session);
            session
                .client()
                .filter(|_| session.token() == Token::Working)
        };
        Ok(client.map(|client| Parse {
            api: client.api,
            account: client.account,
        }))
    }

    async fn text_of(&self, item: ItemId) -> Result<ArticleText, FacadeError> {
        let library = self.library()?;
        let stored = ArticleText::from_library(library.call(move |c| content::get(c, item)).await)?;
        match stored {
            ArticleText::Ready(_) => {
                self.images_later(item);
                return Ok(stored);
            }
            // A damaged text is mended by `download_again`, which the reader
            // offers: opening it does not fetch it over what is there.
            ArticleText::Damaged => return Ok(stored),
            ArticleText::NotDownloaded | ArticleText::Unavailable => {}
        }
        // Offline is not an error (DEC-055).
        if self.network() == Network::Offline {
            return Ok(stored);
        }
        let prefetcher = self.prefetcher()?;
        let parse = self.parse().await?;
        let gate = self.inner.gates.images_read().await;
        let fetched = prefetcher.fetch_text(item, parse.as_ref()).await?;
        drop(gate);
        match fetched {
            Fetched::Stored => self.publish(Event::Downloaded {
                item,
                came: Came::Text,
            }),
            // Someone stored it meanwhile, or the item changed: read it again.
            Fetched::Had | Fetched::Stale => {}
            // The page gives none, or there is nowhere to fetch from.
            Fetched::NoText | Fetched::Nowhere => return Ok(ArticleText::Unavailable),
        }
        let text = ArticleText::from_library(library.call(move |c| content::get(c, item)).await)?;
        if matches!(text, ArticleText::Ready(_)) {
            self.images_later(item);
        }
        Ok(text)
    }

    /// Downloads the images of `item` that are not in the cache, in a task of
    /// their own, and says `Downloaded` if one came.
    ///
    /// The task holds no copy of the core, only a `Weak` one: dropping the last
    /// `AppCore` ends it with the rest.
    fn images_later(&self, item: ItemId) {
        if self.network() == Network::Offline {
            return;
        }
        let (Some((prefetcher, cache)), Ok(library)) = (self.heavy_parts(), self.library()) else {
            return;
        };
        let weak = Arc::downgrade(&self.inner);
        let task = self.inner.runtime.spawn(async move {
            let Ok(Some(pending)) = library.call(move |c| images::of_item(c, item)).await else {
                return;
            };
            let before = present(&cache, &pending.addresses).await;
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let gate = inner.gates.images_read().await;
            drop(inner);
            if prefetcher.fetch_images(item).await.is_err() {
                tracing::debug!("the images of an article did not come");
            }
            drop(gate);
            if present(&cache, &pending.addresses).await > before {
                if let Some(inner) = weak.upgrade() {
                    Core { inner }.publish(Event::Downloaded {
                        item,
                        came: Came::Images,
                    });
                }
            }
        });
        self.track(task.abort_handle());
    }

    async fn fetch_again(&self, item: ItemId) -> Result<(), FacadeError> {
        let library = self.library()?;
        let stored = library.call(move |c| items::get(c, item)).await?;
        let prefetcher = self.prefetcher()?;
        let parse = self.parse().await?;
        // With no source the text that is stored is all there is, and it
        // stays: only a bookmark that Instapaper holds privately has none.
        let lives_there = stored.residence == Residence::Instapaper && stored.remote_id.is_some();
        if !(stored.url.is_some() || (parse.is_some() && lives_there)) {
            return Ok(());
        }
        let gate = self.inner.gates.images_read().await;
        // The text that is stored stays until the new one takes its place, in
        // one write; if none comes it stays.
        let fetched = prefetcher.fetch_text_again(item, parse.as_ref()).await;
        drop(gate);
        match fetched {
            Ok(Fetched::Stored) => {
                self.publish(Event::Downloaded {
                    item,
                    came: Came::Text,
                });
                self.images_later(item);
                Ok(())
            }
            // The article was deleted, or changed, meanwhile: the text that
            // is there is what the next cycle will look at.
            Ok(Fetched::Had | Fetched::Nowhere | Fetched::Stale) => Ok(()),
            Ok(Fetched::NoText) => Err(FacadeError::Content(ContentError::Empty)),
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use mockito::Server;
    use tokio::time::timeout;

    use super::super::events::{Came, Event, Events, SyncEvent};
    use super::super::input::Destination;
    use super::super::items::support::{drained, text, World, START};
    use super::super::row::TextState;
    use super::super::state::Network;
    use super::super::FacadeError;
    use super::*;
    use crate::content::ContentError;
    use crate::instapaper::fake::{Endpoint, FakeInstapaper, NewBookmark};
    use crate::instapaper::types::BookmarkId;
    use crate::library::types::{ContentSource, Origin, Residence};
    use crate::library::{content, items, tags};
    use crate::secrets::Secret;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and the rest of the image";

    fn article_page(title: &str, extra: &str) -> String {
        let paragraph = "The walnut desk stood by the window, where the morning light fell on \
                         its worn brass handles and on the books that nobody had opened for \
                         years, and the lamp beside it hummed. "
            .repeat(3);
        format!(
            "<html><head><title>{title}</title></head><body><article><h1>{title}</h1>\
             <p>{paragraph}</p><p>{paragraph}</p><p>{paragraph}</p>{extra}</article></body></html>"
        )
    }

    /// An article of the library that has an address on `server`.
    async fn local_at(world: &World, server: &str, path: &str, saved: i64) -> ItemId {
        let url = format!("{server}{path}");
        world
            .sql(move |c| {
                let mut new = items::NewItem::new(
                    Origin::Url,
                    Residence::Local,
                    jiff::Timestamp::from_second(saved).expect("a time"),
                );
                new.url = Some(url);
                Ok(items::upsert(c, &new)?.0)
            })
            .await
    }

    async fn stored_text(world: &World, item: ItemId) -> content::Text {
        world.sql(move |c| content::get(c, item)).await
    }

    /// The next `Downloaded` of `item`, or nothing for a while.
    async fn downloaded(events: &mut Events, item: ItemId) -> Option<Came> {
        loop {
            match timeout(Duration::from_secs(3), events.next()).await {
                Ok(Some(Event::Downloaded { item: it, came })) if it == item => return Some(came),
                Ok(Some(_)) => {}
                _ => return None,
            }
        }
    }

    /// Every `Downloaded` that comes in a short while.
    async fn all_downloaded(events: &mut Events) -> Vec<(ItemId, Came)> {
        drained(events)
            .await
            .into_iter()
            .filter_map(|event| match event {
                Event::Downloaded { item, came } => Some((item, came)),
                _ => None,
            })
            .collect()
    }

    // --- list, rows and item -----------------------------------------------------

    #[tokio::test]
    async fn a_list_comes_in_pages_with_the_folder_the_text_and_the_tags_of_each_row() {
        let world = World::online().await;
        let mut ids = Vec::new();
        for saved in 1..=5 {
            ids.push(world.article(Residence::Local, 100 + saved).await);
        }
        let work = world.folder("Work", Residence::Local).await;
        let (ready, unavailable, in_work) = (ids[4], ids[3], ids[0]);
        world
            .sql(move |c| {
                content::store(c, ready, &text("one two three four"))?;
                content::mark_unavailable(
                    c,
                    unavailable,
                    ContentSource::Local,
                    jiff::Timestamp::from_second(START).expect("a time"),
                )?;
                let tag = tags::create(c, "rust")?;
                tags::add_to_item(c, ready, tag)?;
                items::set_place(
                    c,
                    in_work,
                    items::Place {
                        archived: false,
                        folder_id: Some(work),
                    },
                )?;
                Ok(())
            })
            .await;
        // Inbox has four: the one in the folder is not there.
        let first = world.core.list(View::Inbox, None, 3).await.expect("a page");
        assert_eq!(first.rows.len(), 3);
        assert_eq!(first.rows[0].item.id, ids[4]);
        assert_eq!(first.rows[0].text, TextState::Ready { words: Some(4) });
        assert_eq!(
            first.rows[0]
                .tags
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            ["rust"]
        );
        assert_eq!(first.rows[1].text, TextState::Unavailable);
        assert_eq!(first.rows[2].text, TextState::NotDownloaded);
        assert!(first.next.is_some());
        let second = world
            .core
            .list(View::Inbox, first.next, 3)
            .await
            .expect("a page");
        assert_eq!(
            second
                .rows
                .iter()
                .map(|row| row.item.id)
                .collect::<Vec<_>>(),
            [ids[1]]
        );
        assert_eq!(second.next, None);
        // A page that is exactly the rest has no next either, and one that is
        // exactly full with one more behind it has.
        let all = world.core.list(View::Inbox, None, 4).await.expect("a page");
        assert_eq!((all.rows.len(), all.next), (4, None));
        let last = world
            .core
            .list(View::Inbox, first.next, 1)
            .await
            .expect("a page");
        assert_eq!((last.rows.len(), last.next), (1, None));
        let two = world.core.list(View::Inbox, None, 2).await.expect("a page");
        assert_eq!(two.rows.len(), 2);
        assert!(two.next.is_some());
        let folder = world
            .core
            .list(View::Folder(work), None, 10)
            .await
            .expect("a page");
        assert_eq!(folder.rows.len(), 1);
        assert_eq!(folder.rows[0].folder.as_deref(), Some("Work"));
        assert_eq!(
            folder.rows[0].placed().destination,
            Destination::Folder(work)
        );
        // A page of no rows has no next, and a limit of nothing is one row.
        let one = world.core.list(View::Inbox, None, 0).await.expect("a page");
        assert_eq!(one.rows.len(), 1);
        assert!(one.next.is_some());
    }

    #[tokio::test]
    async fn rows_keep_the_order_asked_and_skip_what_is_gone_and_item_says_not_found() {
        let world = World::online().await;
        let one = world.article(Residence::Local, 101).await;
        let two = world.article(Residence::Local, 102).await;
        let rows = world
            .core
            .rows(vec![two, ItemId(404), one])
            .await
            .expect("rows");
        assert_eq!(
            rows.iter().map(|row| row.item.id).collect::<Vec<_>>(),
            [two, one]
        );
        assert_eq!(world.core.rows(Vec::new()).await.expect("rows"), []);
        assert_eq!(world.core.item(one).await.expect("a row").item.id, one);
        assert_eq!(
            world.core.item(ItemId(404)).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
    }

    /// Damages the text of `item`: the library answers `InvalidData` when it
    /// reads it, and still says that it is ready when it only counts.
    async fn damage(world: &World, item: ItemId) {
        world
            .sql(move |c| {
                c.pragma_update(None, "ignore_check_constraints", true)?;
                c.execute(
                    "UPDATE content SET images = CAST(x'5b22ff225d' AS TEXT) WHERE item_id = ?1",
                    [item],
                )?;
                c.pragma_update(None, "ignore_check_constraints", false)?;
                Ok(())
            })
            .await;
    }

    #[tokio::test]
    async fn a_list_a_row_and_a_page_of_a_search_never_read_the_texts() {
        let world = World::online().await;
        let item = world.article(Residence::Local, 100).await;
        world
            .sql(move |c| content::store(c, item, &text("walnut desk text")))
            .await;
        damage(&world, item).await;
        // The reader finds the text damaged...
        assert_eq!(world.core.text(item).await, Ok(ArticleText::Damaged));
        // ...and the lists do not read it at all.
        let page = world
            .core
            .list(View::Inbox, None, 10)
            .await
            .expect("a page");
        assert_eq!(page.rows[0].text, TextState::Ready { words: Some(3) });
        let rows = world.core.rows(vec![item]).await.expect("rows");
        assert_eq!(rows[0].text, TextState::Ready { words: Some(3) });
        assert_eq!(
            world.core.item(item).await.expect("a row").text,
            TextState::Ready { words: Some(3) }
        );
    }

    // --- search ------------------------------------------------------------------------

    async fn titled(world: &World, saved: i64, title: &'static str) -> ItemId {
        let item = world.article(Residence::Local, saved).await;
        world
            .sql(move |c| {
                c.execute(
                    "UPDATE items SET title = ?2 WHERE id = ?1",
                    rusqlite::params![item, title],
                )?;
                Ok(())
            })
            .await;
        item
    }

    #[tokio::test]
    async fn a_search_finds_in_pages_and_what_has_nothing_to_look_for_is_none() {
        let world = World::online().await;
        let one = titled(&world, 101, "Walnut desks").await;
        let two = titled(&world, 102, "Walnut chairs").await;
        titled(&world, 103, "Something else").await;
        assert_eq!(
            world.core.search(Scope::Library, "  ... ".to_owned()).await,
            Ok(None)
        );
        assert_eq!(
            world.core.search(Scope::Library, String::new()).await,
            Ok(None)
        );
        let search = world
            .core
            .search(Scope::Library, "walnut".to_owned())
            .await
            .expect("a search")
            .expect("one");
        assert_eq!(search.count(), 2);
        let first = world
            .core
            .search_page(search.clone(), 0, 1)
            .await
            .expect("a page");
        let second = world
            .core
            .search_page(search.clone(), 1, 1)
            .await
            .expect("a page");
        let mut found: Vec<ItemId> = first.iter().chain(&second).map(|row| row.item.id).collect();
        found.sort();
        assert_eq!(found, [one, two]);
        // An article deleted since is not in its page.
        world.core.delete(one).await.expect("deleted");
        let page = world.core.search_page(search, 0, 10).await.expect("a page");
        assert_eq!(
            page.iter().map(|row| row.item.id).collect::<Vec<_>>(),
            [two]
        );
        // The scope narrows it.
        let archive = world
            .core
            .search(Scope::Section(View::Archive), "walnut".to_owned())
            .await
            .expect("a search")
            .expect("one");
        assert_eq!(archive.count(), 0);
    }

    #[tokio::test]
    async fn a_burst_of_eight_searches_runs_at_most_two_and_the_replaced_answer_none() {
        let world = World::online().await;
        titled(&world, 101, "Walnut desks").await;
        // The library is busy: the searches queue up behind it.
        let library = world.core.library().expect("a library");
        let busy = tokio::spawn(async move {
            library
                .call(|_| {
                    std::thread::sleep(Duration::from_millis(400));
                    Ok(())
                })
                .await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut searches = Vec::new();
        for _ in 0..8 {
            searches.push(world.core.search(Scope::Library, "walnut".to_owned()));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut ran = 0;
        let mut answers = Vec::new();
        for search in searches {
            let answer = search.await.expect("an answer");
            if answer.is_some() {
                ran += 1;
            }
            answers.push(answer.is_some());
        }
        busy.await.expect("the busy call").expect("the busy call");
        assert!(ran <= 2, "{ran} of 8 searches ran: {answers:?}");
        assert!(answers[7], "the last one is the one that counts");
    }

    // --- text -----------------------------------------------------------------------------

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_search_asked_last_is_the_one_that_runs_whatever_task_starts_first() {
        let world = World::online().await;
        titled(&world, 101, "Walnut desks").await;
        for round in 0..300 {
            // The gate is held, so neither search can begin to run before both
            // are asked: the first is then stale, and only the order in which
            // they were asked says which one it is.
            let held = world
                .core
                .inner
                .search
                .begin()
                .wait()
                .await
                .expect("a guard");
            let first = world.core.search(Scope::Library, "walnut".to_owned());
            let second = world.core.search(Scope::Library, "walnut".to_owned());
            drop(held);
            let (first, second) = (first.await, second.await);
            assert_eq!(first, Ok(None), "round {round}: the first was replaced");
            assert!(matches!(second, Ok(Some(_))), "round {round}: {second:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_search_replaced_while_it_waits_in_the_queue_of_the_library_does_not_run() {
        let world = World::online().await;
        // Every one of 12,000 articles has what is looked for, so that a search
        // that runs takes a while.
        world
            .sql(|c| {
                c.execute_batch("BEGIN")?;
                for saved in 1..=12_000 {
                    let mut new = items::NewItem::new(
                        Origin::Url,
                        Residence::Local,
                        jiff::Timestamp::from_second(START + saved).expect("a time"),
                    );
                    new.url = Some(format!("https://example.org/{saved}"));
                    new.title = Some(format!("Oak desk number {saved}"));
                    items::upsert(c, &new)?;
                }
                c.execute_batch("COMMIT")?;
                Ok(())
            })
            .await;
        let one = {
            let began = std::time::Instant::now();
            world
                .core
                .search(Scope::Library, "oak".to_owned())
                .await
                .expect("a search");
            began.elapsed()
        };
        assert!(
            one > Duration::from_millis(10),
            "a search is too quick to tell: {one:?}"
        );
        // The library is busy while the screen asks eight times, each time
        // dropping the search that the new one replaces.
        let library = world.core.library().expect("a library");
        let free = Arc::new(std::sync::Mutex::new(None));
        let ends = Arc::clone(&free);
        let busy = tokio::spawn(async move {
            library
                .call(move |_| {
                    std::thread::sleep(Duration::from_millis(300));
                    *ends.lock().expect("a lock") = Some(std::time::Instant::now());
                    Ok(())
                })
                .await
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        let mut current = None;
        for _ in 0..8 {
            drop(current.take());
            current = Some(world.core.search(Scope::Library, "oak".to_owned()));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let answer = current.expect("a search").await.expect("an answer");
        let answered = std::time::Instant::now();
        busy.await.expect("the busy call").expect("the busy call");
        assert!(answer.is_some());
        let after = answered.duration_since(free.lock().expect("a lock").expect("the call ended"));
        assert!(
            after < one * 6,
            "the searches that were replaced ran: {after:?} after the library was free, one takes {one:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn of_the_searches_asked_in_a_row_only_the_last_one_runs() {
        let world = World::online().await;
        world
            .sql(|c| {
                for saved in 1..=50 {
                    let mut new = items::NewItem::new(
                        Origin::Url,
                        Residence::Local,
                        jiff::Timestamp::from_second(START + saved).expect("a time"),
                    );
                    new.url = Some(format!("https://example.org/{saved}"));
                    new.title = Some(format!("Oak desk number {saved}"));
                    items::upsert(c, &new)?;
                }
                Ok(())
            })
            .await;
        // The library is busy while the searches are asked, so the first one
        // is in its queue when the others replace it.
        let library = world.core.library().expect("a library");
        let busy = tokio::spawn(async move {
            library
                .call(move |_| {
                    std::thread::sleep(Duration::from_millis(300));
                    Ok(())
                })
                .await
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        let mut asked = Vec::new();
        for _ in 0..8 {
            asked.push(world.core.search(Scope::Library, "oak".to_owned()));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut answers = Vec::new();
        for search in asked {
            answers.push(search.await.expect("an answer"));
        }
        busy.await.expect("the busy call").expect("the busy call");
        let ran = answers.iter().filter(|answer| answer.is_some()).count();
        assert_eq!(ran, 1, "the searches that ran: {ran}");
        assert!(answers[7].is_some(), "the last one is the one that ran");
    }

    #[tokio::test]
    async fn a_stored_text_is_ready_and_asks_for_nothing_even_offline() {
        let world = World::with_network(Network::Offline).await;
        world.install_heavy();
        let item = world.article(Residence::Local, 100).await;
        world
            .sql(move |c| content::store(c, item, &text("Some text of the article")))
            .await;
        let ArticleText::Ready(ready) = world.core.text(item).await.expect("a text") else {
            panic!("a text to read");
        };
        assert_eq!(ready.markdown, "Some text of the article");
        assert_eq!(world.fake.calls(), []);
        assert_eq!(
            world.core.text(ItemId(404)).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
    }

    #[tokio::test]
    async fn an_article_with_no_text_is_not_downloaded_offline_and_is_no_error() {
        let world = World::with_network(Network::Offline).await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let page = server
            .mock("GET", "/post")
            .with_body(article_page("The desk", ""))
            .expect(0)
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        assert_eq!(world.core.text(item).await, Ok(ArticleText::NotDownloaded));
        page.assert_async().await;
    }

    #[tokio::test]
    async fn an_article_with_no_text_is_fetched_from_its_page_and_told_once() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let page = server
            .mock("GET", "/post")
            .with_header("content-type", "text/html")
            .with_body(article_page("The desk", ""))
            .expect(1)
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        let mut events = world.events().await;
        let ArticleText::Ready(ready) = world.core.text(item).await.expect("a text") else {
            panic!("a text to read");
        };
        assert!(ready.markdown.contains("walnut desk"));
        assert!(matches!(
            stored_text(&world, item).await,
            content::Text::Ready(_)
        ));
        assert_eq!(downloaded(&mut events, item).await, Some(Came::Text));
        // The second open reads the library: no request, and no event.
        assert!(matches!(
            world.core.text(item).await,
            Ok(ArticleText::Ready(_))
        ));
        assert_eq!(all_downloaded(&mut events).await, []);
        page.assert_async().await;
        assert_eq!(world.fake.calls(), [], "no account: no call");
    }

    #[tokio::test]
    async fn an_article_on_instapaper_with_the_switch_off_is_fetched_from_its_page_too() {
        let world = World::connected_online().await;
        world.switch(false).await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let page = server
            .mock("GET", "/post")
            .with_header("content-type", "text/html")
            .with_body(article_page("The desk", ""))
            .expect(1)
            .create_async()
            .await;
        let url = format!("{}/post", server.url());
        let item = world
            .sql(move |c| {
                let mut new = items::NewItem::new(
                    Origin::Instapaper,
                    Residence::Instapaper,
                    jiff::Timestamp::from_second(100).expect("a time"),
                );
                new.url = Some(url);
                new.remote_id = Some(crate::instapaper::types::BookmarkId(55));
                Ok(items::upsert(c, &new)?.0)
            })
            .await;
        assert!(matches!(
            world.core.text(item).await,
            Ok(ArticleText::Ready(_))
        ));
        page.assert_async().await;
        assert_eq!(world.fake.calls_to(Endpoint::ParseBookmark), []);
    }

    #[tokio::test]
    async fn an_article_on_instapaper_with_the_switch_on_is_parsed_by_the_account() {
        let world = World::connected_online().await;
        world.install_heavy();
        let bookmark = world.fake.add_bookmark(
            NewBookmark::url("https://example.org/parsed").content(article_page("Parsed", "")),
        );
        let item = world
            .sql(move |c| {
                let mut new = items::NewItem::new(
                    Origin::Instapaper,
                    Residence::Instapaper,
                    jiff::Timestamp::from_second(100).expect("a time"),
                );
                new.url = Some("https://example.org/parsed".to_owned());
                new.remote_id = Some(bookmark);
                Ok(items::upsert(c, &new)?.0)
            })
            .await;
        let ArticleText::Ready(ready) = world.core.text(item).await.expect("a text") else {
            panic!("a text to read");
        };
        assert_eq!(ready.source, ContentSource::Instapaper);
        assert_eq!(world.fake.calls_to(Endpoint::ParseBookmark).len(), 1);
    }

    #[tokio::test]
    async fn a_private_bookmark_with_no_parse_has_no_source_and_is_unavailable() {
        let world = World::connected_online().await;
        world.switch(false).await;
        world.install_heavy();
        let item = world
            .sql(|c| {
                let mut new = items::NewItem::new(
                    Origin::Instapaper,
                    Residence::Instapaper,
                    jiff::Timestamp::from_second(100).expect("a time"),
                );
                new.remote_id = Some(crate::instapaper::types::BookmarkId(77));
                Ok(items::upsert(c, &new)?.0)
            })
            .await;
        assert_eq!(world.core.text(item).await, Ok(ArticleText::Unavailable));
        assert_eq!(world.fake.calls(), []);
    }

    #[tokio::test]
    async fn a_page_that_fails_says_why_and_the_next_open_tries_again() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let failing = server
            .mock("GET", "/post")
            .with_status(503)
            .expect(1)
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        assert_eq!(
            world.core.text(item).await,
            Err(FacadeError::Content(ContentError::Status(503)))
        );
        failing.assert_async().await;
        assert_eq!(stored_text(&world, item).await, content::Text::NotFetched);
        server.reset();
        let page = server
            .mock("GET", "/post")
            .with_header("content-type", "text/html")
            .with_body(article_page("The desk", ""))
            .expect(1)
            .create_async()
            .await;
        assert!(matches!(
            world.core.text(item).await,
            Ok(ArticleText::Ready(_))
        ));
        page.assert_async().await;
    }

    #[tokio::test]
    async fn an_unavailable_text_is_asked_again_when_the_article_opens_with_the_network() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        world
            .sql(move |c| {
                content::mark_unavailable(
                    c,
                    item,
                    ContentSource::Local,
                    jiff::Timestamp::from_second(START).expect("a time"),
                )
            })
            .await;
        server
            .mock("GET", "/post")
            .with_header("content-type", "text/html")
            .with_body(article_page("The desk", ""))
            .create_async()
            .await;
        assert!(matches!(
            world.core.text(item).await,
            Ok(ArticleText::Ready(_))
        ));
    }

    // --- download_again ----------------------------------------------------------------------

    #[tokio::test]
    async fn a_damaged_text_is_mended_by_downloading_it_again() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let page = server
            .mock("GET", "/post")
            .with_header("content-type", "text/html")
            .with_body(article_page("The desk", ""))
            .expect(1)
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        world
            .sql(move |c| content::store(c, item, &text("old words")))
            .await;
        damage(&world, item).await;
        assert_eq!(world.core.text(item).await, Ok(ArticleText::Damaged));
        let mut events = world.events().await;
        world.core.download_again(item).await.expect("downloaded");
        let ArticleText::Ready(ready) = world.core.text(item).await.expect("a text") else {
            panic!("a text to read");
        };
        assert!(ready.markdown.contains("walnut desk"));
        assert_eq!(downloaded(&mut events, item).await, Some(Came::Text));
        page.assert_async().await;
    }

    #[tokio::test]
    async fn downloading_again_with_no_source_keeps_the_text_that_is_stored() {
        let world = World::connected_online().await;
        world.switch(false).await;
        world.install_heavy();
        let item = world
            .sql(|c| {
                let mut new = items::NewItem::new(
                    Origin::Instapaper,
                    Residence::Instapaper,
                    jiff::Timestamp::from_second(100).expect("a time"),
                );
                new.remote_id = Some(crate::instapaper::types::BookmarkId(77));
                let id = items::upsert(c, &new)?.0;
                content::store(c, id, &text("what the parse gave once"))?;
                Ok(id)
            })
            .await;
        // The text is not even taken away for a moment: a reader that opens
        // the article meanwhile would find none.
        world
            .sql(|c| {
                c.execute_batch(
                    "CREATE TABLE taken_away (item_id INTEGER);
                     CREATE TRIGGER watch AFTER DELETE ON content
                     BEGIN INSERT INTO taken_away VALUES (old.item_id); END;",
                )?;
                Ok(())
            })
            .await;
        let mut events = world.events().await;
        world
            .core
            .download_again(item)
            .await
            .expect("nothing to do");
        let ArticleText::Ready(ready) = world.core.text(item).await.expect("a text") else {
            panic!("the text is kept");
        };
        assert_eq!(ready.markdown, "what the parse gave once");
        assert_eq!(drained(&mut events).await, []);
        assert_eq!(world.fake.calls(), []);
        let taken: i64 = world
            .sql(|c| Ok(c.query_row("SELECT count(*) FROM taken_away", [], |row| row.get(0))?))
            .await;
        assert_eq!(taken, 0, "the text was taken away and put back");
    }

    #[tokio::test]
    async fn downloading_again_offline_says_offline_and_changes_nothing() {
        let world = World::with_network(Network::Offline).await;
        world.install_heavy();
        let item = world.article(Residence::Local, 100).await;
        world
            .sql(move |c| content::store(c, item, &text("kept")))
            .await;
        assert_eq!(
            world.core.download_again(item).await,
            Err(FacadeError::Offline)
        );
        assert!(matches!(
            stored_text(&world, item).await,
            content::Text::Ready(_)
        ));
    }

    #[tokio::test]
    async fn a_download_again_that_fails_keeps_the_old_text() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        server
            .mock("GET", "/post")
            .with_status(500)
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        world
            .sql(move |c| content::store(c, item, &text("the old text")))
            .await;
        assert_eq!(
            world.core.download_again(item).await,
            Err(FacadeError::Content(ContentError::Status(500)))
        );
        let content::Text::Ready(kept) = stored_text(&world, item).await else {
            panic!("the old text is back");
        };
        assert_eq!(kept.markdown, "the old text");
        assert_eq!(
            world.core.download_again(ItemId(404)).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
    }

    /// A server whose page waits to be let go: the first request tells that it
    /// came, and the answer waits for `release`. Blocks the thread of the
    /// server that serves it, which these tests ask nothing else of.
    struct Held {
        reached: std::sync::mpsc::Receiver<()>,
        release: std::sync::mpsc::Sender<()>,
    }

    impl Held {
        async fn reached(&self) {
            let reached = self.reached.try_recv();
            if reached.is_ok() {
                return;
            }
            for _ in 0..1_000 {
                if self.reached.try_recv().is_ok() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the request did not come");
        }

        fn release(&self) {
            self.release.send(()).expect("the page is waiting");
        }
    }

    fn held_page(server: &mut Server, status: usize, body: &str) -> Held {
        held(server, "/post", "text/html", status, body.as_bytes())
    }

    fn held(server: &mut Server, path: &str, kind: &str, status: usize, body: &[u8]) -> Held {
        let (reached_tx, reached) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel::<()>();
        let (reached_tx, release_rx) = (
            std::sync::Mutex::new(reached_tx),
            std::sync::Mutex::new(release_rx),
        );
        let body = body.to_vec();
        server
            .mock("GET", path)
            .with_status(status)
            .with_header("content-type", kind)
            .with_body_from_request(move |_| {
                reached_tx.lock().expect("a lock").send(()).ok();
                release_rx.lock().expect("a lock").recv().ok();
                body.clone()
            })
            .create();
        Held { reached, release }
    }

    #[tokio::test]
    async fn a_download_again_leaves_the_old_text_in_place_until_the_new_one_comes() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let held = held_page(&mut server, 200, &article_page("The desk", ""));
        let item = local_at(&world, &server.url(), "/post", 100).await;
        world
            .sql(move |c| content::store(c, item, &text("the old text")))
            .await;
        // Not a moment without a text: nothing takes it away, not even to put
        // it back.
        world
            .sql(|c| {
                c.execute_batch(
                    "CREATE TABLE taken_away (item_id INTEGER);
                     CREATE TRIGGER watch AFTER DELETE ON content
                     BEGIN INSERT INTO taken_away VALUES (old.item_id); END;",
                )?;
                Ok(())
            })
            .await;
        let again = world.core.download_again(item);
        held.reached().await;
        // The page is awaited, and a reader that opens the article now (or the
        // app that closes now) finds the old text.
        let ArticleText::Ready(meanwhile) = world.core.text(item).await.expect("a text") else {
            panic!("the old text is there");
        };
        assert_eq!(meanwhile.markdown, "the old text");
        let taken: i64 = world
            .sql(|c| Ok(c.query_row("SELECT count(*) FROM taken_away", [], |row| row.get(0))?))
            .await;
        assert_eq!(taken, 0, "the text was taken away");
        held.release();
        again.await.expect("downloaded");
        let ArticleText::Ready(new) = world.core.text(item).await.expect("a text") else {
            panic!("the new text is there");
        };
        assert!(new.markdown.contains("walnut desk"));
    }

    #[tokio::test]
    async fn a_download_again_that_fails_after_the_article_was_deleted_leaves_its_undo_with_the_text(
    ) {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let held = held_page(&mut server, 500, "");
        let item = local_at(&world, &server.url(), "/post", 100).await;
        world
            .sql(move |c| content::store(c, item, &text("the old text")))
            .await;
        let again = world.core.download_again(item);
        held.reached().await;
        let undo = world.core.delete(item).await.expect("deleted");
        held.release();
        assert!(again.await.is_err(), "the page failed");
        world.core.undo(undo).await.expect("undone");
        let content::Text::Ready(back) = stored_text(&world, item).await else {
            panic!("the text came back with the article");
        };
        assert_eq!(back.markdown, "the old text");
    }

    #[tokio::test]
    async fn a_download_again_of_an_article_that_was_deleted_meanwhile_is_not_an_error() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let held = held_page(&mut server, 200, &article_page("The desk", ""));
        let item = local_at(&world, &server.url(), "/post", 100).await;
        world
            .sql(move |c| content::store(c, item, &text("the old text")))
            .await;
        let again = world.core.download_again(item);
        held.reached().await;
        let undo = world.core.delete(item).await.expect("deleted");
        held.release();
        // The page came, and the article is gone: there is nothing to say.
        assert_eq!(again.await, Ok(()));
        world.core.undo(undo).await.expect("undone");
        let content::Text::Ready(back) = stored_text(&world, item).await else {
            panic!("the text came back with the article");
        };
        assert_eq!(back.markdown, "the old text");
    }

    /// The article of Instapaper that `seed` makes, pulled into the library.
    async fn pulled(world: &World, seed: NewBookmark) -> (BookmarkId, ItemId) {
        let bookmark = world.fake.add_bookmark(seed);
        let mut events = world.events().await;
        world.core.sync_now().await.expect("asked");
        loop {
            let event = timeout(Duration::from_secs(10), events.next())
                .await
                .expect("a cycle ends")
                .expect("the core is open");
            if matches!(event, Event::Sync(SyncEvent::Ended(_))) {
                break;
            }
        }
        let item = world
            .sql(move |c| {
                Ok(c.query_row(
                    "SELECT id FROM items WHERE remote_id = ?1",
                    [bookmark],
                    |row| row.get::<_, ItemId>(0),
                )?)
            })
            .await;
        (bookmark, item)
    }

    #[tokio::test]
    async fn a_text_is_fetched_from_the_page_and_not_the_parse_when_the_token_is_refused() {
        let mut server = Server::new_async().await;
        server
            .mock("GET", "/post")
            .with_header("content-type", "text/html")
            .with_body(article_page("The desk", ""))
            .create_async()
            .await;
        let world = World::connected_online().await;
        let seed = NewBookmark::url(format!("{}/post", server.url()));
        let (_, item) = pulled(&world, seed).await;
        world.sql(move |c| content::delete(c, item)).await;
        let generation = locked(&world.core.inner.session)
            .client()
            .expect("a client")
            .generation;
        assert!(locked(&world.core.inner.session).refuse(generation));
        world.fake.revoke_token(&Secret::new(FakeInstapaper::TOKEN));
        world.fake.clear_calls();
        // Reading goes on with the token refused: the page is there, and the
        // account is not asked for what it would only refuse.
        let ArticleText::Ready(ready) = world.core.text(item).await.expect("a text") else {
            panic!("a text to read");
        };
        assert!(ready.markdown.contains("walnut desk"));
        assert_eq!(world.fake.calls_to(Endpoint::ParseBookmark), []);
    }

    #[tokio::test]
    async fn an_article_that_only_the_parse_can_give_is_unavailable_when_the_token_is_refused() {
        let world = World::connected_online().await;
        let seed = NewBookmark::private("a note", "<p>Words of a note.</p>");
        let (_, item) = pulled(&world, seed).await;
        world.sql(move |c| content::delete(c, item)).await;
        let generation = locked(&world.core.inner.session)
            .client()
            .expect("a client")
            .generation;
        assert!(locked(&world.core.inner.session).refuse(generation));
        world.fake.clear_calls();
        assert_eq!(world.core.text(item).await, Ok(ArticleText::Unavailable));
        assert_eq!(world.fake.calls_to(Endpoint::ParseBookmark), []);
    }

    // --- images ------------------------------------------------------------------------------------

    #[tokio::test]
    async fn opening_an_article_brings_its_images_and_tells_once_and_the_second_open_tells_nothing()
    {
        let world = World::online().await;
        let cache = world.install_heavy();
        let mut server = Server::new_async().await;
        let cited = format!("{}/desk.png", server.url());
        let picture = server
            .mock("GET", "/desk.png")
            .with_header("content-type", "image/png")
            .with_body(PNG)
            .expect(1)
            .create_async()
            .await;
        server
            .mock("GET", "/post")
            .with_header("content-type", "text/html")
            .with_body(article_page("The desk", &format!("<img src=\"{cited}\">")))
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        assert_eq!(world.core.image(cited.clone()).await, Ok(None));
        let mut events = world.events().await;
        assert!(matches!(
            world.core.text(item).await,
            Ok(ArticleText::Ready(_))
        ));
        assert_eq!(downloaded(&mut events, item).await, Some(Came::Text));
        assert_eq!(downloaded(&mut events, item).await, Some(Came::Images));
        let found = world.core.image(cited.clone()).await.expect("an answer");
        assert_eq!(found.expect("the image").media_type, "image/png");
        assert!(cache.find(&cited).await.expect("a find").is_some());
        // Opening again: nothing is missing, so no request and no event.
        assert!(matches!(
            world.core.text(item).await,
            Ok(ArticleText::Ready(_))
        ));
        assert_eq!(all_downloaded(&mut events).await, []);
        picture.assert_async().await;
    }

    #[tokio::test]
    async fn the_reader_never_loops_the_text_asks_the_network_at_most_once_for_an_article() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&hits);
        server
            .mock("GET", "/post")
            .with_header("content-type", "text/html")
            .with_body_from_request(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                article_page("The desk", "").into_bytes()
            })
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        let mut events = world.events().await;
        // The reader opens, and opens again at each `Downloaded` it gets for
        // the text, as it is told it must not do for the images.
        for _ in 0..5 {
            world.core.text(item).await.expect("a text");
            let _ = all_downloaded(&mut events).await;
        }
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_query_asked_while_the_core_closes_is_refused() {
        let world = World::online().await;
        let item = world.article(Residence::Local, 100).await;
        world.core.inner.life.begin_closing();
        assert_eq!(world.core.text(item).await, Err(FacadeError::Closed));
        assert_eq!(
            world.core.list(View::Inbox, None, 10).await,
            Err(FacadeError::Closed)
        );
        assert_eq!(
            world.core.download_again(item).await,
            Err(FacadeError::Closed)
        );
        assert_eq!(
            world
                .core
                .search(Scope::Library, "article".to_owned())
                .await,
            Err(FacadeError::Closed)
        );
        assert_eq!(
            world
                .core
                .image("https://example.org/a.png".to_owned())
                .await,
            Err(FacadeError::Closed)
        );
        assert_eq!(world.core.rows(vec![item]).await, Err(FacadeError::Closed));
        assert_eq!(world.core.item(item).await, Err(FacadeError::Closed));
    }

    #[tokio::test]
    async fn offline_the_text_that_is_stored_brings_no_image() {
        let world = World::with_network(Network::Offline).await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let picture = server
            .mock("GET", "/desk.png")
            .with_header("content-type", "image/png")
            .with_body(PNG)
            .expect(0)
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        let cited = format!("{}/desk.png", server.url());
        world
            .sql(move |c| {
                let mut stored = text("A text that cites a picture");
                stored.images = vec![cited];
                content::store(c, item, &stored)
            })
            .await;
        let mut events = world.events().await;
        assert!(matches!(
            world.core.text(item).await,
            Ok(ArticleText::Ready(_))
        ));
        assert_eq!(all_downloaded(&mut events).await, []);
        picture.assert_async().await;
    }

    #[tokio::test]
    async fn an_image_that_does_not_come_is_not_told_and_the_text_is_still_read() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let cited = format!("{}/missing.png", server.url());
        server
            .mock("GET", "/missing.png")
            .with_status(404)
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        world
            .sql(move |c| {
                let mut stored = text("A text that cites a picture");
                stored.images = vec![cited];
                content::store(c, item, &stored)
            })
            .await;
        let mut events = world.events().await;
        assert!(matches!(
            world.core.text(item).await,
            Ok(ArticleText::Ready(_))
        ));
        assert_eq!(all_downloaded(&mut events).await, []);
    }

    #[tokio::test]
    async fn with_no_downloads_set_up_a_text_that_is_not_there_says_why_and_one_that_is_is_read() {
        let world = World::online().await;
        let mut server = Server::new_async().await;
        let page = server
            .mock("GET", "/post")
            .with_header("content-type", "text/html")
            .with_body(article_page("The desk", ""))
            .expect(0)
            .create_async()
            .await;
        let stored = local_at(&world, &server.url(), "/post", 100).await;
        let missing = local_at(&world, &server.url(), "/post", 101).await;
        world
            .sql(move |c| content::store(c, stored, &text("a text that was there")))
            .await;
        // The startup could not build them: the problem is on the status, and
        // the text says it too, at once, without waiting for them.
        *locked(&world.core.inner.heavy) = None;
        assert!(matches!(
            world.core.text(stored).await,
            Ok(ArticleText::Ready(_))
        ));
        let began = std::time::Instant::now();
        assert_eq!(
            world.core.text(missing).await,
            Err(FacadeError::Content(ContentError::Setup))
        );
        assert_eq!(
            world.core.download_again(stored).await,
            Err(FacadeError::Content(ContentError::Setup))
        );
        assert!(began.elapsed() < Duration::from_secs(1));
        // What was there stays.
        assert!(matches!(
            stored_text(&world, stored).await,
            content::Text::Ready(_)
        ));
        page.assert_async().await;
    }

    #[tokio::test]
    async fn a_text_is_not_fetched_while_the_cache_of_images_is_cleaned() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let page = server
            .mock("GET", "/post")
            .with_header("content-type", "text/html")
            .with_body(article_page("The desk", ""))
            .expect(2)
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        let cleaning = world.core.inner.gates.images_write().await;
        let mut asked = Box::pin(world.core.text(item));
        assert!(
            timeout(Duration::from_millis(300), &mut asked)
                .await
                .is_err(),
            "the text was fetched under the cleaning"
        );
        drop(cleaning);
        assert!(matches!(
            timeout(Duration::from_secs(5), asked)
                .await
                .expect("it goes on"),
            Ok(ArticleText::Ready(_))
        ));
        // And so is a text downloaded again.
        let cleaning = world.core.inner.gates.images_write().await;
        let mut again = Box::pin(world.core.download_again(item));
        assert!(
            timeout(Duration::from_millis(300), &mut again)
                .await
                .is_err(),
            "the text was downloaded again under the cleaning"
        );
        drop(cleaning);
        timeout(Duration::from_secs(5), again)
            .await
            .expect("it goes on")
            .expect("downloaded");
        page.assert_async().await;
    }

    #[tokio::test]
    async fn the_images_of_a_text_wait_while_the_cache_is_cleaned() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let picture = server
            .mock("GET", "/desk.png")
            .with_header("content-type", "image/png")
            .with_body(PNG)
            .expect(1)
            .create_async()
            .await;
        let item = local_at(&world, &server.url(), "/post", 100).await;
        let cited = format!("{}/desk.png", server.url());
        world
            .sql(move |c| {
                let mut stored = text("A text that cites a picture");
                stored.images = vec![cited];
                content::store(c, item, &stored)
            })
            .await;
        let mut events = world.events().await;
        let cleaning = world.core.inner.gates.images_write().await;
        assert!(matches!(
            world.core.text(item).await,
            Ok(ArticleText::Ready(_))
        ));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            !picture.matched_async().await,
            "the images came under the cleaning"
        );
        drop(cleaning);
        assert_eq!(downloaded(&mut events, item).await, Some(Came::Images));
        picture.assert_async().await;
    }

    #[tokio::test]
    async fn close_stops_the_download_of_the_images_that_a_text_began() {
        let world = World::online().await;
        world.install_heavy();
        let mut server = Server::new_async().await;
        let held = held(&mut server, "/desk.png", "image/png", 200, PNG);
        let item = local_at(&world, &server.url(), "/post", 100).await;
        let cited = format!("{}/desk.png", server.url());
        world
            .sql(move |c| {
                let mut stored = text("A text that cites a picture");
                stored.images = vec![cited];
                content::store(c, item, &stored)
            })
            .await;
        assert!(matches!(
            world.core.text(item).await,
            Ok(ArticleText::Ready(_))
        ));
        // The images are being fetched, in a task of their own, and the server
        // does not answer.
        held.reached().await;
        // The close does not wait for it: the task is stopped, and lets go of
        // the library, which it would hold for ever.
        timeout(Duration::from_secs(5), world.core.close())
            .await
            .expect("the close does not wait for the images")
            .expect("closed");
        held.release();
    }

    #[tokio::test]
    async fn a_download_again_of_an_article_that_the_parse_has_no_text_of_says_so_and_keeps_the_old_one(
    ) {
        let world = World::connected_online().await;
        let bookmark = world
            .fake
            .add_bookmark(NewBookmark::private("a note", "<p>Words.</p>"));
        world.fake.set_parse_unavailable(bookmark);
        let mut events = world.events().await;
        world.core.sync_now().await.expect("asked");
        loop {
            let event = timeout(Duration::from_secs(10), events.next())
                .await
                .expect("a cycle ends")
                .expect("the core is open");
            if matches!(event, Event::Sync(SyncEvent::Ended(_))) {
                break;
            }
        }
        let item = world
            .sql(move |c| {
                Ok(c.query_row(
                    "SELECT id FROM items WHERE remote_id = ?1",
                    [bookmark],
                    |row| row.get::<_, ItemId>(0),
                )?)
            })
            .await;
        world
            .sql(move |c| content::store(c, item, &text("the old text")))
            .await;
        assert_eq!(
            world.core.download_again(item).await,
            Err(FacadeError::Content(ContentError::Empty))
        );
        let content::Text::Ready(kept) = stored_text(&world, item).await else {
            panic!("the old text stays");
        };
        assert_eq!(kept.markdown, "the old text");
    }

    // --- the cost of a page ------------------------------------------------------------------

    /// With 20,000 articles, each with a text of about 3 KB, a page of the
    /// lists, of `rows` and of a search costs what its own rows cost, and not
    /// the library: the texts are not read. Run it with
    /// `make test TEST_ARGS='-p lectern-core --lib -- --ignored --nocapture twenty_thousand'`
    /// and read the times it prints.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "measures the time of a page with 20,000 articles"]
    async fn twenty_thousand_articles_cost_a_page_only_what_its_rows_cost() {
        const ARTICLES: i64 = 20_000;
        const PAGE: u32 = 50;
        let world = World::online().await;
        let work = world.folder("Work", Residence::Local).await;
        let filled = std::time::Instant::now();
        world
            .sql(move |c| {
                c.execute_batch("BEGIN")?;
                let body = "The oak desk stood by the window and the light fell on it. ".repeat(50);
                let tag = tags::create(c, "desk")?;
                for saved in 1..=ARTICLES {
                    let mut new = items::NewItem::new(
                        Origin::Url,
                        Residence::Local,
                        jiff::Timestamp::from_second(START + saved).expect("a time"),
                    );
                    new.url = Some(format!("https://example.org/{saved}"));
                    new.title = Some(if saved % 4 == 0 {
                        format!("Walnut article {saved}")
                    } else {
                        format!("Article {saved}")
                    });
                    let id = items::upsert(c, &new)?.0;
                    content::store(c, id, &text(&body))?;
                    if saved % 3 == 0 {
                        tags::add_to_item(c, id, tag)?;
                    }
                    if saved % 10 == 0 {
                        items::set_place(
                            c,
                            id,
                            items::Place {
                                archived: false,
                                folder_id: Some(work),
                            },
                        )?;
                    }
                }
                c.execute_batch("COMMIT")?;
                Ok(())
            })
            .await;
        eprintln!("filled in {:?}", filled.elapsed());

        // A page deep in the list: the cursor of the 200th page.
        let mut cursor = None;
        for _ in 0..200 {
            cursor = world
                .core
                .list(View::Inbox, cursor, PAGE)
                .await
                .expect("a page")
                .next;
        }
        let list = measure(|| world.core.list(View::Inbox, cursor, PAGE)).await;
        let ids: Vec<ItemId> = world
            .core
            .list(View::Inbox, cursor, PAGE)
            .await
            .expect("a page")
            .rows
            .iter()
            .map(|row| row.item.id)
            .collect();
        assert_eq!(ids.len(), PAGE as usize);
        let rows = measure(|| world.core.rows(ids.clone())).await;
        let first = std::time::Instant::now();
        let search = world
            .core
            .search(Scope::Library, "walnut".to_owned())
            .await
            .expect("a search")
            .expect("one");
        let searched = first.elapsed();
        assert_eq!(search.count(), 5_000);
        let page = measure(|| world.core.search_page(search.clone(), 2_500, PAGE as usize)).await;
        eprintln!(
            "20,000 articles, a page of {PAGE}: list {list:?}, rows {rows:?}, \
             search_page {page:?}; the search of the whole library took {searched:?}"
        );
        for (what, took) in [("list", list), ("rows", rows), ("search_page", page)] {
            assert!(took < Duration::from_millis(250), "{what} took {took:?}");
        }
    }

    /// The mean time of ten runs of a query.
    async fn measure<T, F, Q>(query: Q) -> Duration
    where
        Q: Fn() -> F,
        F: std::future::Future<Output = Result<T, FacadeError>>,
    {
        let began = std::time::Instant::now();
        for _ in 0..10 {
            query().await.expect("an answer");
        }
        began.elapsed() / 10
    }

    #[tokio::test]
    async fn a_download_again_called_before_close_is_not_refused() {
        let world = World::online().await;
        let item = world.article(Residence::Local, 100).await;
        world
            .sql(move |c| content::store(c, item, &text("kept")))
            .await;
        let answer = world.core.download_again(item);
        let (_, all_ended) = world.core.inner.life.close(Duration::from_secs(30)).await;
        assert!(all_ended);
        assert_ne!(answer.await, Err(FacadeError::Closed));
    }
}
