// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

use std::future::{poll_fn, Future};
use std::pin::pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use super::*;
use crate::instapaper::fake::{
    Call, DateHeader, Endpoint, FakeInstapaper, NewBookmark, Since, Step,
};
use crate::instapaper::types::{
    BookmarkPage, BookmarkTags, Folder, FolderId, FolderPosition, ListRequest, MoveTarget,
    ParseRequest, ParsedArticle, SaveRequest, SyncPage, Tag, TagId, TagRef, TagsRequest,
    UpdateRequest, UploadRequest,
};
use crate::library::settings::{InstapaperLink, INSTAPAPER_LINK, INSTAPAPER_SYNC};
use crate::library::types as local;
use crate::sync::outbox::{self, Destination, Notice, QueuedTag};
use crate::testing::LogCapture;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Pages that a handful of bookmarks fill.
const SMALL: Paging = Paging {
    limit: 4,
    smaller: 2,
    overlap: 1,
    batch: 3,
};

const MINUTE: Duration = Duration::from_mins(1);
const HOUR: Duration = Duration::from_hours(1);

/// How many random walks [`the_library_follows_the_account_through_anything`]
/// takes: a couple of seconds of them.
const WALKS: u64 = 40;

// --- The library and its account ---

/// A library connected to an account of the fake, with the switch on.
struct App {
    library: Library,
    fake: FakeInstapaper,
}

impl App {
    async fn new() -> Result<Self, Box<dyn std::error::Error>> {
        Self::of(&FakeInstapaper::new()).await
    }

    /// A library with nothing yet, just connected to the account.
    async fn of(fake: &FakeInstapaper) -> Result<Self, Box<dyn std::error::Error>> {
        let app = Self {
            library: Library::open_in_memory().await?,
            fake: fake.clone(),
        };
        app.connect().await?;
        Ok(app)
    }

    async fn connect(&self) -> Result<(), LibraryError> {
        let account = self.fake.user().id;
        self.library
            .call(move |connection| {
                INSTAPAPER_LINK.write(connection, &InstapaperLink::Connected)?;
                INSTAPAPER_SYNC.write(connection, &true)?;
                connection.execute(
                    "INSERT INTO sync_state (service, account_id) VALUES ('instapaper', ?1)
                     ON CONFLICT (service) DO UPDATE SET account_id = excluded.account_id",
                    [account],
                )?;
                Ok(())
            })
            .await
    }

    async fn pull(&self) -> Result<Report, SyncError> {
        self.pull_from(&self.fake).await
    }

    async fn pull_from<A>(&self, api: &A) -> Result<Report, SyncError>
    where
        A: BookmarksApi + FoldersApi + TagsApi,
    {
        self.pull_paged(api, SMALL).await
    }

    async fn pull_paged<A>(&self, api: &A, paging: Paging) -> Result<Report, SyncError>
    where
        A: BookmarksApi + FoldersApi + TagsApi,
    {
        self.pull_skewed(api, paging, 0).await
    }

    /// A cycle by a clock that is `skew` seconds off the server's.
    async fn pull_skewed<A>(&self, api: &A, paging: Paging, skew: i64) -> Result<Report, SyncError>
    where
        A: BookmarksApi + FoldersApi + TagsApi,
    {
        let fake = self.fake.clone();
        let account = fake.user().id;
        let now = move || {
            let now = fake.now().as_second().saturating_add(skew);
            Timestamp::from_second(now).unwrap_or(Timestamp::MAX)
        };
        pull_in_pages(&self.library, api, account, now, |_| {}, paging).await
    }

    async fn run(&self, sql: &'static str) -> Result<(), LibraryError> {
        self.library
            .call(move |connection| Ok(connection.execute_batch(sql)?))
            .await
    }

    async fn number(&self, sql: &'static str) -> Result<Option<i64>, LibraryError> {
        self.library
            .call(move |connection| Ok(connection.query_row(sql, [], |row| row.get(0))?))
            .await
    }

    async fn since(&self) -> Result<Option<i64>, LibraryError> {
        self.number("SELECT since FROM sync_state").await
    }

    /// The time of the last sync, as the facade tells it.
    async fn last_sync(&self) -> Result<Option<i64>, LibraryError> {
        let status = self.library.call(|connection| account::status(connection));
        match status.await? {
            account::Status::Connected { last_sync, .. } => Ok(last_sync.map(Timestamp::as_second)),
            _ => Err(LibraryError::InvalidData),
        }
    }

    async fn item(&self, id: BookmarkId) -> Result<Item, Box<dyn std::error::Error>> {
        self.library
            .call(move |connection| items::find_by_remote_id(connection, id))
            .await?
            .ok_or_else(|| "no item of this bookmark".into())
    }

    async fn has(&self, id: BookmarkId) -> Result<bool, LibraryError> {
        self.library
            .call(move |connection| Ok(items::find_by_remote_id(connection, id)?.is_some()))
            .await
    }

    async fn tags(&self, id: BookmarkId) -> Result<Vec<String>, LibraryError> {
        self.library
            .call(move |connection| {
                let item =
                    items::find_by_remote_id(connection, id)?.ok_or(LibraryError::NotFound)?;
                Ok(names(tags::of_item(connection, item.id)?))
            })
            .await
    }

    /// What the library has of the account, without the local ids.
    async fn everything(&self) -> Result<Vec<String>, LibraryError> {
        self.everything_with(true).await
    }

    /// As [`Self::everything`]. Without the `details`, the fields that a
    /// bookmark made again does not have: the author, the description, the
    /// image and the date of publication, which stay here when the server
    /// sends none.
    async fn everything_with(&self, details: bool) -> Result<Vec<String>, LibraryError> {
        self.library
            .call(move |connection| {
                let mut lines = Vec::new();
                let folders = folders::list(connection)?;
                // What lives only in Lectern is not of the account; an article
                // that lives on Instapaper and has no bookmark is a save that
                // was lost.
                let ids: Vec<BookmarkId> = connection
                    .prepare(
                        "SELECT remote_id FROM items WHERE remote_id IS NOT NULL
                         ORDER BY remote_id",
                    )?
                    .query_map([], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                let unsaved: Vec<Option<String>> = connection
                    .prepare(
                        "SELECT url FROM items
                         WHERE remote_id IS NULL AND residence = 'instapaper' ORDER BY id",
                    )?
                    .query_map([], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                lines.extend(
                    unsaved
                        .into_iter()
                        .map(|url| format!("no bookmark {url:?}")),
                );
                for id in ids {
                    let item =
                        items::find_by_remote_id(connection, id)?.ok_or(LibraryError::NotFound)?;
                    let folder = folders
                        .iter()
                        .find(|folder| Some(folder.id) == item.folder_id)
                        .map(|folder| folder.title.clone());
                    let tags = names(tags::of_item(connection, item.id)?);
                    let more = details.then_some((
                        item.author,
                        item.description,
                        item.image_url,
                        item.published_at,
                    ));
                    lines.push(format!(
                        "{id:?} {:?} {:?} {:?} {folder:?} {} {} {:?} {} {tags:?}",
                        item.url,
                        item.title,
                        more,
                        item.archived,
                        item.liked,
                        item.progress
                            .map(|progress| (progress.percentage, progress.timestamp)),
                        item.saved_at,
                    ));
                }
                // A folder that lives only in Lectern is not of the account.
                for folder in folders
                    .iter()
                    .filter(|folder| folder.residence != Residence::Local)
                {
                    lines.push(format!("{:?} {}", folder.remote_id, folder.title));
                }
                let mut tags: Vec<_> = tags::list(connection)?
                    .into_iter()
                    .map(|count| (count.tag.remote_id, count.tag.name))
                    .collect();
                tags.sort();
                lines.extend(tags.into_iter().map(|tag| format!("{tag:?}")));
                Ok(lines)
            })
            .await
    }

    /// The lines of [`Self::everything`] for tags that the account does not
    /// have and that no article of the account holds:
    ///
    /// - A tag that left the account while an article that waited for a tag
    ///   action still had it: no id, no article, and no tag of that name on
    ///   Instapaper. The known gap of the tags, written down in the plan.
    /// - A tag that only an article of Lectern holds, one that lives only
    ///   here after an undo: it is not of the account, and no push sends it.
    ///
    /// A tag with no id that an article of the account holds is not hidden: it
    /// is a creation that was lost.
    async fn the_tags_that_are_not_of_the_account(&self) -> Result<Vec<String>, LibraryError> {
        let on_instapaper: Vec<String> = self
            .fake
            .tags()
            .into_iter()
            .map(|tag| tag.name.to_lowercase())
            .collect();
        let alone = self
            .library
            .call(|connection| {
                let mut statement = connection.prepare(
                    "SELECT name FROM tags WHERE remote_id IS NULL
                     AND NOT EXISTS (SELECT 1 FROM item_tags
                                     JOIN items ON items.id = item_tags.item_id
                                     WHERE item_tags.tag_id = tags.id
                                       AND items.remote_id IS NOT NULL)",
                )?;
                let names = statement.query_map([], |row| row.get::<_, String>(0))?;
                Ok(names.collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await?;
        Ok(alone
            .into_iter()
            .filter(|name| !on_instapaper.contains(&name.to_lowercase()))
            .map(|name| format!("{:?}", (None::<remote::TagId>, name)))
            .collect())
    }

    /// The library is the account, whole.
    async fn check(&self) -> TestResult {
        assert_eq!(self.everything().await?, account(&self.fake));
        Ok(())
    }

    /// Puts an action in the outbox.
    async fn queue(
        &self,
        action: Action,
        item: Option<ItemId>,
        bookmark: Option<BookmarkId>,
    ) -> Result<(), LibraryError> {
        self.library
            .call(move |connection| {
                let (action, data) = action.encode()?;
                connection.execute(
                    "INSERT INTO outbox (item_id, remote_id, action, data, created_at)
                     VALUES (?1, ?2, ?3, ?4, 0)",
                    params![item, bookmark, action, data],
                )?;
                Ok(())
            })
            .await
    }
}

impl App {
    /// What the user does in the library, in one transaction, as the facade
    /// does it.
    async fn act<T, F>(&self, change: F) -> Result<T, LibraryError>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction<'_>, Timestamp) -> Result<T, LibraryError> + Send + 'static,
    {
        let now = self.fake.now();
        self.library
            .call(move |connection| {
                let transaction = connection.transaction()?;
                let done = change(&transaction, now)?;
                transaction.commit()?;
                Ok(done)
            })
            .await
    }

    /// Saves a page, which waits in the outbox.
    async fn save(&self, url: &'static str) -> Result<ItemId, LibraryError> {
        self.act(move |transaction, now| {
            let mut item = NewItem::new(Origin::Url, Residence::Local, now);
            item.url = Some(url.to_owned());
            match outbox::save(transaction, &item, false, now, None)? {
                outbox::Saved::New { item, .. } | outbox::Saved::Already { item, .. } => Ok(item),
            }
        })
        .await
    }

    /// Saves a page, which waits in the outbox, with the way to undo it.
    async fn save_to_undo(&self, url: &'static str) -> Result<outbox::Unsave, LibraryError> {
        self.act(move |transaction, now| {
            let mut item = NewItem::new(Origin::Url, Residence::Local, now);
            item.url = Some(url.to_owned());
            match outbox::save(transaction, &item, false, now, None)? {
                outbox::Saved::New { undo, .. } => Ok(undo),
                outbox::Saved::Already { .. } => Err(LibraryError::Duplicate),
            }
        })
        .await
    }

    /// Undoes a save, the push after it included: what the user does and what
    /// reaches Instapaper.
    async fn undo_save(&self, undo: outbox::Unsave) -> Result<outbox::Unsaved, SyncError> {
        let undone = self
            .act(move |transaction, now| outbox::undo_save(transaction, &undo, now))
            .await?;
        self.push().await?;
        Ok(undone)
    }

    /// Sends what waits.
    async fn push(&self) -> Result<outbox::Pushed, SyncError> {
        let (fake, clock) = (&self.fake, self.fake.clone());
        let account = fake.user().id;
        outbox::push(&self.library, fake, account, move || clock.now(), |_| {}).await
    }

    /// The items with this address, oldest first, with their bookmark.
    async fn items_of(
        &self,
        url: &'static str,
    ) -> Result<Vec<(ItemId, Option<BookmarkId>)>, LibraryError> {
        self.library
            .call(move |connection| {
                let mut statement = connection
                    .prepare("SELECT id, remote_id FROM items WHERE url = ?1 ORDER BY id")?;
                let rows = statement.query_map([url], |row| Ok((row.get(0)?, row.get(1)?)))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .await
    }

    async fn rows(&self, action: &'static str) -> Result<Option<i64>, LibraryError> {
        let sql = format!("SELECT count(*) FROM outbox WHERE action = '{action}'");
        self.library
            .call(move |connection| Ok(connection.query_row(&sql, [], |row| row.get(0))?))
            .await
    }
}

fn names(tags: Vec<local::Tag>) -> Vec<String> {
    let mut names: Vec<_> = tags.into_iter().map(|tag| tag.name).collect();
    names.sort();
    names
}

/// What the account has, as [`App::everything`] says it.
fn account(fake: &FakeInstapaper) -> Vec<String> {
    account_with(fake, true)
}

/// As [`account`], and as [`App::everything_with`] says it.
fn account_with(fake: &FakeInstapaper, details: bool) -> Vec<String> {
    let folders = fake.folders();
    let mut bookmarks = fake.bookmarks();
    bookmarks.sort_by_key(|bookmark| bookmark.id);
    let mut lines: Vec<String> = bookmarks
        .into_iter()
        .map(|bookmark| {
            let folder = folders
                .iter()
                .find(|folder| Some(folder.id) == bookmark.folder_id)
                .map(|folder| folder.title.clone());
            let mut tags: Vec<_> = bookmark.tags.into_iter().map(|tag| tag.name).collect();
            tags.sort();
            let progress = Some((bookmark.progress.percentage, bookmark.progress.timestamp))
                .filter(|&(percentage, _)| percentage > 0.0);
            let more = details.then_some((
                bookmark.author,
                bookmark.description,
                bookmark.image,
                bookmark.pubtime,
            ));
            format!(
                "{:?} {:?} {:?} {:?} {folder:?} {} {} {progress:?} {} {tags:?}",
                bookmark.id,
                bookmark.url,
                bookmark.title,
                more,
                bookmark.archived,
                bookmark.liked,
                bookmark.time,
            )
        })
        .collect();
    for folder in folders {
        lines.push(format!("{:?} {}", Some(folder.id), folder.title));
    }
    let mut tags: Vec<_> = fake
        .tags()
        .into_iter()
        .map(|tag| (Some(tag.id), tag.name))
        .collect();
    tags.sort();
    lines.extend(tags.into_iter().map(|tag| format!("{tag:?}")));
    lines
}

/// The bookmarks that [`seed`] puts in the account, oldest first.
type Seeds = [BookmarkId; 9];

/// Nine bookmarks, with one of everything, a minute apart. The clock then
/// goes on for longer than the next `since` steps back.
fn seed(fake: &FakeInstapaper) -> Seeds {
    let read_at = fake.now();
    let article = |number: u8| {
        NewBookmark::url(format!("https://example.com/{number}")).title(format!("Article {number}"))
    };
    let seeds = [
        article(1),
        article(2)
            .author("Ann")
            .description("The second")
            .image("https://example.com/2.png")
            .pubtime(read_at),
        article(3).archived(),
        article(4).in_folder("Work").tagged("rust"),
        article(5).in_folder("Home").tagged("food").tagged("rust"),
        article(6).liked().progress(0.5, read_at),
        NewBookmark::private("A newsletter", "<p>Text</p>").title("Letter"),
        article(8).archived().liked().tagged("food"),
        article(9),
    ];
    let seeds = seeds.map(|seed| {
        fake.advance(MINUTE);
        fake.add_bookmark(seed)
    });
    fake.advance(10 * MINUTE);
    seeds
}

/// What other apps then do to the seeds: one change of each kind.
fn change(fake: &FakeInstapaper, seeds: &Seeds) {
    let app = fake.other_app();
    let folder = |title: &str| {
        let folders = fake.folders();
        folders.into_iter().find(|folder| folder.title == title)
    };
    let tag = |name: &str| fake.tags().into_iter().find(|tag| tag.name == name);
    fake.advance(10 * MINUTE);
    drop(app.delete_bookmark(seeds[0]));
    drop(app.update_bookmark(
        seeds[1],
        &UpdateRequest {
            title: Some("Second".to_owned()),
            progress: Some(remote::Progress {
                percentage: 0.75,
                timestamp: fake.now(),
            }),
            ..UpdateRequest::default()
        },
    ));
    fake.advance(MINUTE);
    drop(app.move_bookmark(seeds[2], MoveTarget::Home));
    drop(app.move_bookmark(seeds[3], MoveTarget::Archive));
    drop(app.unlike_bookmark(seeds[5]));
    drop(app.like_bookmark(seeds[8]));
    fake.advance(MINUTE);
    // Neither of these changes a bookmark.
    if let Some(folder) = folder("Home") {
        drop(app.delete_folder(folder.id));
    }
    if let Some(folder) = folder("Work") {
        drop(fake.rename_folder(folder.id, "Office"));
    }
    if let Some(tag) = tag("food") {
        drop(fake.remove_tag(tag.id));
    }
    if let Some(tag) = tag("rust") {
        drop(app.rename_tag(tag.id, "Rust language"));
    }
    fake.advance(MINUTE);
    fake.add_bookmark(
        NewBookmark::url("https://example.com/10")
            .in_folder("Later")
            .tagged("new"),
    );
    drop(app.tag_bookmark(
        seeds[6],
        &TagsRequest {
            add_tags: vec![TagRef::Name("new".to_owned())],
            ..TagsRequest::default()
        },
    ));
    drop(app.delete_bookmark(seeds[7]));
    fake.advance(10 * MINUTE);
}

// --- A server that the fake is not ---

/// What the user does while a request is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meanwhile {
    TurnOff,
    Disconnect,
    Replace,
    AskForAll,
}

impl Meanwhile {
    async fn act(self, library: &Library) -> Result<(), SyncError> {
        match self {
            Self::TurnOff => account::set_sync(library, false).await,
            Self::Disconnect => account::disconnect(library).await,
            // As `account::replace_account` does, without its keyring.
            Self::Replace => Ok(library
                .call(|connection| {
                    let transaction = connection.transaction()?;
                    items::detach_all(&transaction)?;
                    tags::detach_all(&transaction)?;
                    folders::detach_all(&transaction)?;
                    transaction.execute("UPDATE sync_state SET account_id = 43", [])?;
                    account::request_complete_pull(&transaction)?;
                    Ok(transaction.commit()?)
                })
                .await?),
            Self::AskForAll => Ok(library
                .call(|connection| account::request_complete_pull(connection))
                .await?),
        }
    }
}

type Lists<T> = fn(Vec<T>) -> Result<Vec<T>, ApiError>;
type Pages = fn(&SyncRequest, SyncPage) -> Result<SyncPage, ApiError>;

/// The fake, with answers that it would not give, and with what happens
/// while they come. Every request waits once.
struct Server<'a> {
    app: &'a App,
    folders: Lists<Folder>,
    tags: Lists<Tag>,
    /// The page of a request, from the whole list of the changes.
    pages: Pages,
    /// At which request, counted from 1, and what.
    meanwhile: Option<(usize, Meanwhile)>,
    /// The same, for what is done to an article that waits to be deleted.
    deleting: Option<(usize, Deleting)>,
    /// At which request, counted from 1, another app changes the account, with
    /// the dice and the turn that [`elsewhere`] takes.
    elsewhere: Vec<(usize, Dice, usize)>,
    requests: AtomicUsize,
    /// The limit and the offset of each request for a page, in order.
    asked: std::sync::Mutex<Vec<(u16, u64)>>,
    /// The delete that [`Deleting::DeleteAndUndo`] made, until it is undone.
    kept: std::sync::Mutex<Option<outbox::Deleted>>,
}

/// Something that the user may undo, as the facade keeps it in memory.
enum Undo {
    Delete(outbox::Deleted),
    /// The delete of a folder.
    Folder(outbox::DeletedFolder),
    Save(outbox::Unsave),
}

impl Undo {
    /// Undoes it, whatever comes of that.
    fn apply(&self, transaction: &Transaction<'_>, now: Timestamp) -> Result<(), LibraryError> {
        match self {
            Self::Delete(deleted) => outbox::undo_delete(transaction, deleted, now).map(drop),
            Self::Folder(deleted) => {
                outbox::undo_delete_folder(transaction, deleted, now).map(drop)
            }
            Self::Save(save) => outbox::undo_save(transaction, save, now).map(drop),
        }
    }
}

/// What happens to the delete of an article, while a cycle runs.
enum Deleting {
    /// The user undoes something, and it may not come to anything.
    Undo(Arc<Undo>),
    /// The user undoes it.
    Undone(Box<outbox::Deleted>),
    /// The user undoes the delete of a folder.
    UndoneFolder(Box<outbox::DeletedFolder>),
    /// It is sent, and its row leaves the queue.
    Sent,
    /// The user deletes the article at the request of the pair, and undoes it
    /// at `undo_at`.
    DeleteAndUndo { item: ItemId, undo_at: usize },
}

impl<'a> Server<'a> {
    fn new(app: &'a App) -> Self {
        Self {
            app,
            folders: Ok,
            tags: Ok,
            pages: |request, all| Ok(page(request, all)),
            meanwhile: None,
            deleting: None,
            elsewhere: Vec::new(),
            requests: AtomicUsize::new(0),
            asked: std::sync::Mutex::default(),
            kept: std::sync::Mutex::default(),
        }
    }

    async fn arrive(&self) {
        tokio::task::yield_now().await;
        let request = 1 + self.requests.fetch_add(1, Ordering::Relaxed);
        assert!(request < 5_000, "a cycle that never ends");
        if let Some((at, meanwhile)) = self.meanwhile {
            if at == request {
                let acted = meanwhile.act(&self.app.library).await;
                assert_eq!(acted, Ok(()), "{meanwhile:?}");
            }
        }
        match &self.deleting {
            Some((at, Deleting::Undone(deleted))) if *at == request => {
                let deleted = (**deleted).clone();
                let undone = self
                    .app
                    .act(move |t, now| outbox::undo_delete(t, &deleted, now))
                    .await;
                assert!(matches!(undone, Ok(outbox::Restored::Back { .. })));
            }
            Some((at, Deleting::UndoneFolder(deleted))) if *at == request => {
                let deleted = (**deleted).clone();
                let undone = self
                    .app
                    .act(move |t, now| outbox::undo_delete_folder(t, &deleted, now))
                    .await;
                assert!(matches!(undone, Ok(outbox::RestoredFolder::Back { .. })));
            }
            Some((at, Deleting::Undo(undo))) if *at == request => {
                let undo = Arc::clone(undo);
                let undone = self.app.act(move |t, now| undo.apply(t, now)).await;
                // A name that is taken, or a folder that Lectern keeps to itself.
                let allowed = matches!(
                    undone,
                    Ok(()) | Err(LibraryError::Duplicate | LibraryError::LocalFolder)
                );
                assert!(allowed, "{undone:?}");
            }
            Some((at, Deleting::Sent)) if *at == request => {
                self.app.run("DELETE FROM outbox").await.unwrap();
            }
            Some((at, Deleting::DeleteAndUndo { item, .. })) if *at == request => {
                let item = *item;
                let deleted = self
                    .app
                    .act(move |t, now| outbox::delete(t, item, now, Some(now + MINUTE)))
                    .await
                    .unwrap();
                *self.kept.lock().unwrap() = Some(deleted);
            }
            Some((_, Deleting::DeleteAndUndo { undo_at, .. })) if *undo_at == request => {
                let deleted = self.kept.lock().unwrap().take().unwrap();
                let undone = self
                    .app
                    .act(move |t, now| outbox::undo_delete(t, &deleted, now))
                    .await;
                assert!(matches!(undone, Ok(outbox::Restored::Back { .. })));
            }
            _ => {}
        }
        for (at, dice, turn) in &self.elsewhere {
            if *at == request {
                elsewhere(&self.app.fake, &mut Dice(dice.0), *turn);
            }
        }
    }
}

/// The entries that a request asks for: the bookmarks, then the ids.
fn page(request: &SyncRequest, all: SyncPage) -> SyncPage {
    let from = usize::try_from(request.offset).unwrap_or(usize::MAX);
    let to = from.saturating_add(usize::from(request.limit));
    let bookmarks = all.bookmarks.len();
    let asked = |place: usize| (from..to).contains(&place);
    let mut page = SyncPage {
        bookmarks: Vec::new(),
        deleted_ids: Vec::new(),
        total: all.total,
    };
    for (place, bookmark) in (0..).zip(all.bookmarks) {
        if asked(place) {
            page.bookmarks.push(bookmark);
        }
    }
    for (place, id) in (bookmarks..).zip(all.deleted_ids) {
        if asked(place) {
            page.deleted_ids.push(id);
        }
    }
    page
}

/// The calls that a pull never makes go to the fake as they are.
macro_rules! as_the_fake {
    ($($method:ident($($argument:ident: $type:ty),*) -> $answer:ty;)+) => {$(
        async fn $method(&self, $($argument: $type),*) -> Result<$answer, ApiError> {
            self.app.fake.$method($($argument),*).await
        }
    )+};
}

impl FoldersApi for Server<'_> {
    async fn list_folders(&self) -> Result<Vec<Folder>, ApiError> {
        self.arrive().await;
        (self.folders)(self.app.fake.list_folders().await?)
    }

    /// What the pull asks for: the same request, with the fake's `Date`.
    async fn list_folders_timed(&self) -> Result<(Vec<Folder>, Option<Timestamp>), ApiError> {
        self.arrive().await;
        let (folders, date) = self.app.fake.list_folders_timed().await?;
        Ok(((self.folders)(folders)?, date))
    }

    as_the_fake! {
        create_folder(title: &str) -> Folder;
        delete_folder(id: FolderId) -> ();
        reorder_folders(order: &[FolderPosition]) -> Vec<Folder>;
    }
}

impl TagsApi for Server<'_> {
    async fn list_tags(&self) -> Result<Vec<Tag>, ApiError> {
        self.arrive().await;
        (self.tags)(self.app.fake.list_tags().await?)
    }

    as_the_fake! {
        create_tag(name: &str) -> Tag;
        rename_tag(id: TagId, name: &str) -> Tag;
    }
}

impl BookmarksApi for Server<'_> {
    async fn sync_bookmarks(&self, request: &SyncRequest) -> Result<SyncPage, ApiError> {
        self.asked
            .lock()
            .unwrap()
            .push((request.limit, request.offset));
        self.arrive().await;
        let all = SyncRequest {
            limit: PAGE_LIMIT,
            offset: 0,
            ..request.clone()
        };
        (self.pages)(request, self.app.fake.sync_bookmarks(&all).await?)
    }

    as_the_fake! {
        list_bookmarks(request: &ListRequest) -> BookmarkPage;
        save_bookmark(request: &SaveRequest) -> Bookmark;
        upload_bookmark(request: &UploadRequest) -> Bookmark;
        update_bookmark(id: BookmarkId, request: &UpdateRequest) -> Bookmark;
        delete_bookmark(id: BookmarkId) -> ();
        move_bookmark(id: BookmarkId, to: MoveTarget) -> Bookmark;
        like_bookmark(id: BookmarkId) -> Bookmark;
        unlike_bookmark(id: BookmarkId) -> Bookmark;
        tag_bookmark(id: BookmarkId, request: &TagsRequest) -> BookmarkTags;
        parse_bookmark(id: BookmarkId, request: &ParseRequest) -> ParsedArticle;
    }
}

// --- Whole cycles ---

/// The requests for the pages, as their `since`, their limit and their
/// offset.
fn pages(fake: &FakeInstapaper) -> Vec<(i64, u16, u64)> {
    fake.calls_to(Endpoint::SyncBookmarks)
        .into_iter()
        .filter_map(|call| match call {
            Call::SyncBookmarks(request) => {
                Some((request.since.as_second(), request.limit, request.offset))
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_complete_pull_brings_the_whole_account() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    // Deleted before the library ever saw it.
    drop(app.fake.other_app().delete_bookmark(seeds[8]));
    app.fake.advance(MINUTE);
    let started = app.fake.now();

    let report = app.pull().await?;

    app.check().await?;
    assert_eq!(
        report,
        Report {
            items: Changes {
                added: 8,
                ..Changes::default()
            },
            folders: Changes {
                added: 2,
                ..Changes::default()
            },
            tags: Changes {
                added: 2,
                ..Changes::default()
            },
            read: 9,
            total: 9,
            unconfirmed: 0,
            missing: 0,
            notices: Vec::new(),
            end: Some(End::Whole),
        }
    );
    // Everything, with the deleted ids; and each page begins with the last
    // entry of the one before.
    assert_eq!(pages(&app.fake), [(1, 4, 0), (1, 4, 3), (1, 4, 6)]);
    let first: Vec<Endpoint> = app.fake.calls()[..3].iter().map(Call::endpoint).collect();
    assert_eq!(
        first,
        [
            Endpoint::ListFolders,
            Endpoint::ListTags,
            Endpoint::SyncBookmarks
        ]
    );
    assert_eq!(app.since().await?, Some(started.as_second() - 300));
    let pulled = app.number("SELECT pulled_at FROM sync_state").await?;
    assert_eq!(pulled, Some(app.fake.now().as_second()));
    Ok(())
}

#[tokio::test]
async fn the_next_pulls_bring_only_what_changed() -> TestResult {
    for since in [Since::Exclusive, Since::Inclusive] {
        let app = App::new().await?;
        app.fake.set_since(since);
        let seeds = seed(&app.fake);
        app.fake.advance(MINUTE);
        app.pull().await?;
        let first = app.since().await?;
        change(&app.fake, &seeds);
        app.fake.clear_calls();

        let report = app.pull().await?;

        app.check().await?;
        assert_eq!(report.items.added, 1, "{since:?}");
        assert_eq!(report.items.removed, 2, "{since:?}");
        assert_eq!(report.end, Some(End::Whole));
        assert_eq!(app.fake.unused_steps(), 0);
        // The folder that is new holds a bookmark, and the tag too: the
        // pull is complete, as `Mirrored` asks.
        assert_eq!(pages(&app.fake)[0].0, FIRST, "{since:?}");

        // One that asks for less.
        app.fake.advance(10 * MINUTE);
        drop(app.fake.other_app().like_bookmark(seeds[1]));
        app.fake.clear_calls();
        let before = app.since().await?;
        assert!(before > first);
        let report = app.pull().await?;
        app.check().await?;
        assert_eq!(
            report.items,
            Changes {
                changed: 1,
                ..Changes::default()
            }
        );
        assert_eq!(before, pages(&app.fake).first().map(|page| page.0));
        assert_eq!((report.read, report.total), (1, 1), "{since:?}");
    }
    Ok(())
}

#[tokio::test]
async fn the_same_cycle_twice_writes_nothing() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    // Names that differ only by case, which the library cannot keep both.
    app.fake.add_raw_tag("RUST");
    app.fake.add_raw_folder("work");
    app.pull().await?;
    let writes = "SELECT total_changes()";
    for complete in [false, true] {
        if complete {
            app.run("UPDATE sync_state SET since = NULL").await?;
        }
        let before = app.everything().await?;
        let written = app.number(writes).await?;
        let report = app.pull().await?;
        assert!(!report.changed_the_library(), "{report:?}");
        assert_eq!(app.everything().await?, before);
        // `since` of the complete one, and the end of either.
        let expected = 1 + i64::from(complete);
        let written = app.number(writes).await?.zip(written);
        assert_eq!(written.map(|(now, then)| now - then), Some(expected));
        let read = if complete { 9 } else { 0 };
        assert_eq!(report.read, read);
    }
    Ok(())
}

/// Each field alone changes the library, and the report says so.
#[tokio::test]
async fn the_report_says_what_changed() -> TestResult {
    let changed = Changes {
        changed: 1,
        ..Changes::default()
    };
    let removed = Changes {
        removed: 1,
        ..Changes::default()
    };
    let none = Changes::default();

    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let other = app.fake.other_app();

    // The tags of a bookmark alone.
    app.fake.advance(10 * MINUTE);
    let add_tags = vec![TagRef::Name("rust".to_owned())];
    let request = TagsRequest {
        add_tags,
        ..TagsRequest::default()
    };
    drop(other.tag_bookmark(seeds[0], &request));
    let report = app.pull().await?;
    assert_eq!(
        (report.items, report.folders, report.tags),
        (changed, none, none)
    );

    // A folder with another name.
    let work = app.item(seeds[3]).await?.folder_id;
    let folder = app.fake.folders()[0].id;
    app.fake.rename_folder(folder, "Office")?;
    let report = app.pull().await?;
    assert_eq!(
        (report.items, report.folders, report.tags),
        (none, changed, none)
    );
    assert!(report.changed_the_library());
    assert_eq!(app.item(seeds[3]).await?.folder_id, work);

    // A tag deleted there.
    let rust = app.fake.tags().into_iter().find(|tag| tag.name == "rust");
    app.fake.remove_tag(rust.ok_or("no tag")?.id)?;
    let report = app.pull().await?;
    assert_eq!(
        (report.items, report.folders, report.tags),
        (none, none, removed)
    );
    app.check().await?;

    // A bookmark deleted there, and one that nobody here knew.
    app.fake.advance(10 * MINUTE);
    let unknown = app
        .fake
        .add_bookmark(NewBookmark::url("https://example.com/11"));
    drop(other.delete_bookmark(unknown));
    drop(other.delete_bookmark(seeds[0]));
    let report = app.pull().await?;
    assert_eq!(
        (report.items, report.folders, report.tags),
        (removed, none, none)
    );
    assert!(!Report::default().changed_the_library());
    Ok(())
}

/// What changes during a cycle, on a page already read or not, is in the
/// next one: its `since` is the time this one began, and not its end.
#[tokio::test]
async fn a_change_between_two_pages_comes_in_the_next_cycle() -> TestResult {
    for since in [Since::Exclusive, Since::Inclusive] {
        let app = App::new().await?;
        app.fake.set_since(since);
        let seeds = seed(&app.fake);
        app.fake.advance(MINUTE);
        app.fake.before_next(Endpoint::SyncBookmarks, |_| {});
        app.fake.before_next(Endpoint::SyncBookmarks, move |other| {
            // The newest is on the first page, the oldest on none yet.
            other.advance(MINUTE);
            drop(other.like_bookmark(seeds[6]));
            drop(other.like_bookmark(seeds[0]));
            drop(other.delete_bookmark(seeds[1]));
            other.advance(20 * MINUTE);
        });
        // A bookmark that left the list moved the others up between the two
        // pages, so the count of the first one does not add up: the cycle is
        // cut, and the next one has the account as it is.
        let report = app.pull().await?;
        assert_eq!(report.end, Some(End::Cut), "{since:?}");
        assert!(!app.item(seeds[6]).await?.liked);
        assert_eq!(app.since().await?, Some(FIRST));

        let started = app.fake.now();
        let report = app.pull().await?;
        assert_eq!(report.end, Some(End::Whole), "{since:?}");
        assert_eq!(app.since().await?, Some(started.as_second() - 300));
        app.check().await?;
        assert_eq!(app.fake.unused_steps(), 0);
    }
    Ok(())
}

/// A day, in seconds, for a clock that is wrong by that much.
const DAY: i64 = 86_400;

/// The clock of the computer is `skew` seconds off the server's, and the
/// server tells its own time in the `Date` of its first answer. Every change
/// that another app makes, between two cycles and in the middle of one, comes.
async fn nothing_is_lost_with_a_clock_off_by(skew: i64) -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    let first = app.fake.now().as_second();
    app.pull_skewed(&app.fake, SMALL, skew).await?;

    // The next `since` is the server's time at the start, less five minutes;
    // the time of the pull is the computer's, which is what the outbox reads.
    assert_eq!(app.since().await?, Some(first - 300));
    assert_eq!(
        app.number("SELECT pulled_at FROM sync_state").await?,
        Some(first + skew)
    );
    app.check().await?;

    // A minute after the cycle began, and more changes than a page holds.
    app.fake.advance(MINUTE);
    let other = app.fake.other_app();
    drop(other.unlike_bookmark(seeds[7]));
    // More than a page of changes, none of which asks for a complete pull.
    for seed in &seeds[..4] {
        drop(other.like_bookmark(*seed));
    }
    drop(other.move_bookmark(seeds[5], MoveTarget::Archive));
    app.fake.advance(MINUTE);
    let second = app.fake.now().as_second();
    app.fake.clear_calls();
    // The second page of the cycle: another app likes a bookmark that the
    // first page already passed.
    app.fake.before_next(Endpoint::SyncBookmarks, |_| {});
    app.fake.before_next(Endpoint::SyncBookmarks, move |other| {
        drop(other.like_bookmark(seeds[4]));
    });
    app.pull_skewed(&app.fake, SMALL, skew).await?;
    // The first cycle's `since`, not a complete pull: the clock of the server
    // decided that, and not the computer's.
    assert_eq!(pages(&app.fake)[0].0, first - 300);
    assert_eq!(app.since().await?, Some(second - 300));

    app.fake.advance(10 * MINUTE);
    app.pull_skewed(&app.fake, SMALL, skew).await?;
    assert!(app.item(seeds[4]).await?.liked, "{skew}");
    app.check().await
}

#[tokio::test]
async fn a_clock_a_day_ahead_loses_no_change() -> TestResult {
    nothing_is_lost_with_a_clock_off_by(DAY).await
}

#[tokio::test]
async fn a_clock_a_day_behind_loses_no_change_and_asks_for_no_more_than_it_needs() -> TestResult {
    nothing_is_lost_with_a_clock_off_by(-DAY).await
}

#[tokio::test]
async fn a_clock_just_over_the_margin_loses_no_change() -> TestResult {
    nothing_is_lost_with_a_clock_off_by(10 * 60).await?;
    nothing_is_lost_with_a_clock_off_by(-10 * 60).await
}

/// Without the header, or with one that cannot be read, the computer's time
/// holds, as it did: with it ten minutes ahead, a change in the five minutes
/// after the start is lost, and only a complete pull brings it.
#[tokio::test]
async fn without_a_date_the_clock_of_the_computer_holds() -> TestResult {
    for date in [
        DateHeader::Missing,
        // Before the epoch, or so near that `since` would be under 1.
        DateHeader::Fixed(Timestamp::UNIX_EPOCH),
        DateHeader::Fixed(Timestamp::from_second(200)?),
        DateHeader::Fixed(Timestamp::from_second(300)?),
        DateHeader::Fixed(Timestamp::MIN),
    ] {
        let app = App::new().await?;
        app.fake.set_date(date);
        let seeds = seed(&app.fake);
        let first = app.fake.now().as_second();
        app.pull_skewed(&app.fake, SMALL, 600).await?;
        assert_eq!(app.since().await?, Some(first + 300), "{date:?}");

        app.fake.advance(MINUTE);
        drop(app.fake.other_app().like_bookmark(seeds[0]));
        app.fake.advance(10 * MINUTE);
        app.pull_skewed(&app.fake, SMALL, 600).await?;
        assert!(!app.item(seeds[0]).await?.liked, "lost, as it is known to");

        app.library
            .call(|connection| account::request_complete_pull(connection))
            .await?;
        app.pull_skewed(&app.fake, SMALL, 600).await?;
        assert!(app.item(seeds[0]).await?.liked);
        app.check().await?;
    }
    Ok(())
}

/// The earliest time that is believed is the one whose `since` is the least that
/// the API takes.
#[tokio::test]
async fn a_date_five_minutes_and_a_second_after_the_epoch_is_believed() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    app.fake
        .set_date(DateHeader::Fixed(Timestamp::from_second(301)?));
    app.pull_skewed(&app.fake, SMALL, 600).await?;
    assert_eq!(app.since().await?, Some(1));
    Ok(())
}

/// A list of the folders that cannot be read has no `Date` to take: the cycle
/// goes on by the computer's clock.
#[tokio::test]
async fn a_list_of_folders_that_fails_leaves_the_clock_of_the_computer() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    let first = app.fake.now().as_second();
    app.fake
        .fail_next_on(Endpoint::ListFolders, ApiError::InvalidResponse);
    let report = app.pull_skewed(&app.fake, SMALL, 600).await?;
    assert_eq!(report.end, Some(End::Whole));
    assert_eq!(app.since().await?, Some(first + 300));
    Ok(())
}

/// The time of the cycle is the one of its first answer: the server's clock
/// may go on for hours while the pages come, and a change made meanwhile has a
/// time after `since`.
#[tokio::test]
async fn the_time_of_the_cycle_is_the_one_of_its_first_answer() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    let first = app.fake.now().as_second();
    app.fake.before_next(Endpoint::SyncBookmarks, |other| {
        other.advance(Duration::from_hours(3));
    });
    app.pull().await?;
    assert_eq!(app.since().await?, Some(first - 300));
    drop(app.fake.other_app().like_bookmark(seeds[0]));
    app.fake.advance(MINUTE);
    app.pull().await?;
    assert!(app.item(seeds[0]).await?.liked);
    Ok(())
}

/// A proxy or a cache that sends an old answer: the `Date` is old, and `since`
/// goes back with it, which costs a longer answer. It never goes forward.
#[tokio::test]
async fn an_old_date_moves_since_back_and_never_forward() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    let first = app.fake.now().as_second();
    app.fake
        .set_date(DateHeader::Fixed(Timestamp::from_second(first - 3_600)?));
    app.pull().await?;
    assert_eq!(app.since().await?, Some(first - 3_600 - 300));

    // The same old answer again: `since` is not after it, and it is not a
    // complete pull.
    app.fake.advance(MINUTE);
    drop(app.fake.other_app().like_bookmark(seeds[0]));
    app.fake.clear_calls();
    app.pull().await?;
    assert_eq!(pages(&app.fake)[0].0, first - 3_600 - 300);
    assert!(app.item(seeds[0]).await?.liked);

    // A right answer after a right answer, then an old one: `since` was after
    // that time, which may be of a clock that was wrong: a complete pull.
    app.fake.set_date(DateHeader::Server);
    app.fake.advance(10 * MINUTE);
    app.pull().await?;
    let right = app.since().await?;
    assert_eq!(right, Some(app.fake.now().as_second() - 300));
    app.fake.advance(MINUTE);
    drop(app.fake.other_app().unlike_bookmark(seeds[0]));
    app.fake
        .set_date(DateHeader::Fixed(Timestamp::from_second(first - 7_200)?));
    app.fake.clear_calls();
    app.pull().await?;
    assert_eq!(pages(&app.fake)[0].0, FIRST);
    assert!(!app.item(seeds[0]).await?.liked);
    assert_eq!(app.since().await?, Some(first - 7_200 - 300));
    app.check().await
}

/// A `Date` years off, one way or the other: nothing is lost.
#[tokio::test]
async fn a_date_years_off_loses_nothing() -> TestResult {
    let year = 365 * DAY;
    // Years ahead: the `since` written is after any time to come, and the next
    // cycle, by a right answer, takes it for the work of a wrong clock.
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.fake.set_date(DateHeader::Offset(year));
    app.pull().await?;
    assert!(app.since().await? > Some(app.fake.now().as_second() + year / 2));
    app.fake.set_date(DateHeader::Server);
    app.fake.advance(MINUTE);
    drop(app.fake.other_app().like_bookmark(seeds[0]));
    app.fake.advance(10 * MINUTE);
    app.fake.clear_calls();
    app.pull().await?;
    assert_eq!(pages(&app.fake)[0].0, FIRST);
    assert!(app.item(seeds[0]).await?.liked);
    assert_eq!(app.since().await?, Some(app.fake.now().as_second() - 300));
    // No header for the next one: the computer's time is the right one.
    app.fake.set_date(DateHeader::Missing);
    app.fake.advance(MINUTE);
    drop(app.fake.other_app().unlike_bookmark(seeds[0]));
    app.fake.advance(10 * MINUTE);
    app.pull().await?;
    app.check().await?;

    // Years behind: every cycle reads a lot, and nothing less.
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.fake.set_date(DateHeader::Offset(-year));
    app.pull().await?;
    assert_eq!(
        app.since().await?,
        Some(app.fake.now().as_second() - year - 300)
    );
    app.fake.advance(MINUTE);
    drop(app.fake.other_app().like_bookmark(seeds[0]));
    app.fake.advance(10 * MINUTE);
    let stored = app.since().await?;
    app.fake.clear_calls();
    app.pull().await?;
    assert_eq!(Some(pages(&app.fake)[0].0), stored);
    assert!(app.item(seeds[0]).await?.liked);
    app.check().await
}

/// A `Date` an hour ahead, once, costs a complete pull only when the next cycle
/// comes before the clock of the server reaches the `since` that it wrote. When
/// it comes later, the `since` is in the past again, and the change made in the
/// hour is older than it: lost, until a complete pull. The limit that the plan
/// writes down.
#[tokio::test]
async fn a_date_an_hour_ahead_once_costs_a_complete_pull_only_if_the_next_cycle_is_in_time(
) -> TestResult {
    for (wait, kept) in [(30 * MINUTE, true), (3 * HOUR, false)] {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        app.fake.set_date(DateHeader::Offset(3_600));
        app.pull().await?;
        app.fake.set_date(DateHeader::Server);
        app.fake.advance(MINUTE);
        drop(app.fake.other_app().like_bookmark(seeds[0]));
        app.fake.advance(wait);
        app.pull().await?;
        assert_eq!(app.item(seeds[0]).await?.liked, kept, "after {wait:?}");
    }
    Ok(())
}

/// The clock of the computer is four minutes ahead: a change made on the
/// server after the cycle has a time before the cycle's start.
#[tokio::test]
async fn a_clock_that_is_ahead_loses_nothing() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    let pull = || {
        let fake = app.fake.clone();
        let ahead = move || fake.now() + 4 * MINUTE;
        pull_in_pages(
            &app.library,
            &app.fake,
            app.fake.user().id,
            ahead,
            |_| {},
            SMALL,
        )
    };
    pull().await?;
    app.fake.advance(MINUTE);
    drop(app.fake.other_app().like_bookmark(seeds[0]));
    app.fake.advance(10 * MINUTE);
    pull().await?;
    app.check().await?;
    Ok(())
}

/// The limit of the five minutes, for an answer with no `Date` (see
/// `without_a_date_the_clock_of_the_computer_holds`): the next `since` is the
/// start of the cycle by the clock of the computer, less five minutes, and it is
/// read by the server's. With a clock ten minutes ahead, it is five minutes
/// after the server's start, and a change that the server takes in that time,
/// after the page that would hold it, is older than the next `since`: no
/// incremental cycle brings it. Only a complete pull does.
#[tokio::test]
async fn a_clock_more_than_five_minutes_ahead_can_lose_a_change_if_the_server_says_no_time(
) -> TestResult {
    let app = App::new().await?;
    app.fake.set_date(DateHeader::Missing);
    let seeds = seed(&app.fake);
    let pull = || {
        let fake = app.fake.clone();
        let ahead = move || fake.now() + 10 * MINUTE;
        pull_in_pages(
            &app.library,
            &app.fake,
            app.fake.user().id,
            ahead,
            |_| {},
            SMALL,
        )
    };
    pull().await?;
    app.fake.advance(MINUTE);
    drop(app.fake.other_app().like_bookmark(seeds[0]));
    app.fake.advance(10 * MINUTE);
    pull().await?;
    assert!(!app.item(seeds[0]).await?.liked, "lost, as it is known to");

    app.library
        .call(|connection| account::request_complete_pull(connection))
        .await?;
    pull().await?;
    assert!(app.item(seeds[0]).await?.liked);
    app.check().await
}

/// A `since` later than now was written by a clock that was wrong, and the
/// changes before it would never come.
#[tokio::test]
async fn a_since_in_the_future_asks_for_everything() -> TestResult {
    let app = App::new().await?;
    // Written by the computer's clock, which is a year ahead.
    app.fake.set_date(DateHeader::Missing);
    let seeds = seed(&app.fake);
    let fake = app.fake.clone();
    let year = Duration::from_hours(365 * 24);
    let wrong = move || fake.now() + year;
    pull_in_pages(
        &app.library,
        &app.fake,
        app.fake.user().id,
        wrong,
        |_| {},
        SMALL,
    )
    .await?;
    assert!(app.since().await? > Some(app.fake.now().as_second()));
    app.fake.advance(MINUTE);
    drop(app.fake.other_app().like_bookmark(seeds[0]));

    // The clock is put right, or the server tells its time: the same.
    app.fake.set_date(DateHeader::Server);
    app.fake.clear_calls();
    app.pull().await?;
    assert_eq!(pages(&app.fake)[0].0, FIRST);
    app.check().await?;

    // One of this very second is of a clock that is right.
    let now = app.fake.now().as_second();
    app.library
        .call(move |connection| {
            connection.execute("UPDATE sync_state SET since = ?1", [now])?;
            Ok(())
        })
        .await?;
    app.fake.clear_calls();
    app.pull().await?;
    assert_eq!(pages(&app.fake)[0].0, now);
    Ok(())
}

/// Damage in the column is no reason to stop for ever either.
#[tokio::test]
async fn a_since_that_the_api_refuses_asks_for_everything() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    app.pull().await?;
    for wrong in [0, -5] {
        app.library
            .call(move |connection| {
                connection.execute("UPDATE sync_state SET since = ?1", [wrong])?;
                Ok(())
            })
            .await?;
        app.fake.clear_calls();
        assert_eq!(app.pull().await?.end, Some(End::Whole), "{wrong}");
        assert_eq!(pages(&app.fake)[0].0, FIRST);
    }
    app.check().await
}

// --- The fields ---

#[tokio::test]
async fn the_server_wins_but_what_it_lacks_erases_nothing() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let before = app.item(seeds[1]).await?;
    // The library drifted from the server, with nothing in the outbox.
    app.run(
        "UPDATE items SET title = 'Mine', archived = 1, liked = 1, saved_at = 5,
                          folder_id = (SELECT min(id) FROM folders);
         INSERT INTO item_tags (item_id, tag_id)
         SELECT items.id, tags.id FROM items, tags WHERE true
         ON CONFLICT DO NOTHING;
         UPDATE sync_state SET since = NULL;",
    )
    .await?;
    app.pull().await?;
    app.check().await?;
    assert_eq!(app.item(seeds[1]).await?, before);

    // Then the server sends less, or blanks.
    app.run("UPDATE sync_state SET since = NULL").await?;
    let mut server = Server::new(&app);
    server.pages = |request, mut all| {
        for bookmark in &mut all.bookmarks {
            bookmark.url = Some(" ".to_owned());
            bookmark.title = Some(String::new());
            bookmark.author = None;
            bookmark.description = Some("\n".to_owned());
            bookmark.image = Some(String::new());
            bookmark.pubtime = None;
        }
        Ok(page(request, all))
    };
    let report = app.pull_from(&server).await?;
    assert_eq!(report.read, 9);
    assert!(!report.changed_the_library(), "{report:?}");
    app.check().await
}

#[tokio::test]
async fn the_later_progress_wins() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    app.fake.advance(10 * MINUTE);
    let here = Progress {
        percentage: 0.25,
        timestamp: app.fake.now(),
    };
    let there = |percentage, timestamp| UpdateRequest {
        progress: Some(remote::Progress {
            percentage,
            timestamp,
        }),
        title: Some(format!("Read to {percentage}")),
        ..UpdateRequest::default()
    };
    for id in [seeds[0], seeds[1]] {
        let item = app.item(id).await?.id;
        app.library
            .call(move |connection| items::set_progress(connection, item, here))
            .await?;
    }
    let other = app.fake.other_app();
    let (earlier, later) = (here.timestamp - MINUTE, here.timestamp + MINUTE);
    drop(other.update_bookmark(seeds[0], &there(0.5, earlier)));
    drop(other.update_bookmark(seeds[1], &there(0.75, later)));

    app.pull().await?;
    let first = app.item(seeds[0]).await?;
    assert_eq!(first.title.as_deref(), Some("Read to 0.5"));
    assert_eq!(first.progress, Some(here));
    let second = app.item(seeds[1]).await?.progress;
    assert_eq!(second.map(|progress| progress.percentage), Some(0.75));
    assert_eq!(second.map(|progress| progress.timestamp), Some(later));
    Ok(())
}

#[tokio::test]
async fn a_progress_is_brought_within_what_the_library_takes() -> TestResult {
    let app = App::new().await?;
    let saved = app.fake.now();
    let later = saved + MINUTE;
    let epoch = Timestamp::UNIX_EPOCH;
    // What the server has, and what the library is to have.
    let cases = [
        (1.5, later, Some((1.0, later))),
        (-0.5, later, Some((0.0, later))),
        (0.5, saved, Some((0.5, saved))),
        // Back at the top, after it was opened.
        (0.0, later, Some((0.0, later))),
        (0.0, saved - MINUTE, Some((0.0, saved - MINUTE))),
        // Never opened.
        (0.0, saved, None),
        (0.0, epoch, None),
        (-0.5, epoch, None),
    ];
    let ids: Vec<BookmarkId> = (0..)
        .zip(cases)
        .map(|(number, (percentage, timestamp, _))| {
            app.fake.add_bookmark(
                NewBookmark::url(format!("https://example.com/{number}"))
                    .progress(percentage, timestamp),
            )
        })
        .collect();
    app.pull().await?;
    for (id, (percentage, timestamp, expected)) in ids.into_iter().zip(cases) {
        let stored = app.item(id).await?.progress;
        let stored = stored.map(|progress| (progress.percentage, progress.timestamp));
        assert_eq!(stored, expected, "{percentage} at {timestamp}");
    }

    let mut bookmark = app.fake.bookmarks().remove(0);
    for percentage in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        bookmark.progress.percentage = percentage;
        assert_eq!(progress(&bookmark), None, "{percentage}");
    }
    Ok(())
}

/// An address that changes is another page to fetch the text from.
#[tokio::test]
async fn a_new_address_takes_the_mark_of_no_text_away() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let [moved, other] = [app.item(seeds[0]).await?.id, app.item(seeds[1]).await?.id];
    let at = app.fake.now();
    app.library
        .call(move |connection| {
            for item in [moved, other] {
                content::mark_unavailable(connection, item, local::ContentSource::Local, at)?;
            }
            account::request_complete_pull(connection)
        })
        .await?;
    let mut server = Server::new(&app);
    server.pages = |request, mut all| {
        for bookmark in &mut all.bookmarks {
            match bookmark.url.as_deref() {
                Some("https://example.com/1") => {
                    bookmark.url = Some("https://example.com/one".to_owned());
                }
                // Nor does a blank one count.
                Some("https://example.com/2") => {
                    bookmark.title = Some("Other".to_owned());
                    bookmark.url = None;
                }
                _ => {}
            }
        }
        Ok(page(request, all))
    };
    app.pull_from(&server).await?;
    let texts = app
        .library
        .call(move |connection| {
            Ok([
                content::get(connection, moved)?,
                content::get(connection, other)?,
            ])
        })
        .await?;
    assert_eq!(
        texts,
        [content::Text::NotFetched, content::Text::Unavailable]
    );
    assert_eq!(
        app.item(seeds[0]).await?.url.as_deref(),
        Some("https://example.com/one")
    );
    Ok(())
}

// --- What leaves ---

#[tokio::test]
async fn a_deleted_bookmark_leaves_with_its_text() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    app.run(
        "INSERT INTO content (item_id, state, markdown, plain_text, source, fetched_at)
         SELECT id, 'ready', 'Text', 'Text', 'instapaper', 0 FROM items",
    )
    .await?;
    app.fake.advance(10 * MINUTE);
    drop(app.fake.other_app().delete_bookmark(seeds[4]));
    let report = app.pull().await?;
    assert_eq!(report.items.removed, 1);
    assert!(!app.has(seeds[4]).await?);
    assert_eq!(app.number("SELECT count(*) FROM content").await?, Some(8));
    assert_eq!(app.number("SELECT count(*) FROM item_tags").await?, Some(2));
    Ok(())
}

/// A URL saved again after its deletion may have its old id, and then be
/// in both lists, on the same page or on two.
#[tokio::test]
async fn a_bookmark_that_came_is_not_deleted_by_the_same_cycle() -> TestResult {
    for complete in [true, false] {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        app.pull().await?;
        app.fake.advance(10 * MINUTE);
        let other = app.fake.other_app();
        drop(other.update_bookmark(seeds[0], &titled("Back")));
        if complete {
            app.run("UPDATE sync_state SET since = NULL").await?;
        }
        let mut server = Server::new(&app);
        server.pages = |request, mut all| {
            let back = all.bookmarks.iter();
            let back = back.filter(|bookmark| bookmark.title.as_deref() == Some("Back"));
            all.deleted_ids = back.map(|bookmark| bookmark.id).collect();
            // The id is counted twice, as the reference says.
            all.total += 1;
            Ok(page(request, all))
        };
        // The count says one more than there are different ids: the cycle is
        // cut, as nothing tells it from a lost article, and loses nothing.
        let report = app.pull_from(&server).await?;
        assert_eq!(report.end, Some(End::Cut), "complete: {complete}");
        assert_eq!(report.missing, 1, "complete: {complete}");
        assert_eq!(report.items.removed, 0, "complete: {complete}");
        assert!(app.has(seeds[0]).await?);
        // And the next one, with the same numbers and a few of them, is whole.
        let report = app.pull_from(&server).await?;
        assert_eq!(report.end, Some(End::Whole), "complete: {complete}");
        assert_eq!(report.missing, 1, "complete: {complete}");
        assert_eq!(report.items.removed, 0, "complete: {complete}");
        app.check().await?;
    }
    Ok(())
}

/// In a complete pull, an article that does not come may have been deleted
/// long ago, or the answer may be wrong: it is counted, and it stays.
#[tokio::test]
async fn an_article_never_leaves_for_not_being_in_the_answer() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let whole = app.everything().await?;

    app.run("UPDATE sync_state SET since = NULL").await?;
    let mut server = Server::new(&app);
    server.pages = |request, mut all| {
        let gone = all.bookmarks.remove(0);
        all.bookmarks.remove(0);
        // This one is told, and is not missing.
        all.deleted_ids.push(gone.id);
        all.total -= 1;
        Ok(page(request, all))
    };
    let report = app.pull_from(&server).await?;
    assert_eq!(report.items.removed, 1);
    assert_eq!(report.unconfirmed, 1);
    assert_eq!(report.end, Some(End::Whole));
    assert!(app.has(seeds[7]).await?);

    // Not in an incremental one, where most do not come.
    assert_eq!(app.pull().await?.unconfirmed, 0);

    // An account that is suddenly empty.
    app.run("UPDATE sync_state SET since = NULL").await?;
    let mut server = Server::new(&app);
    server.folders = |_| Ok(Vec::new());
    server.tags = |_| Ok(Vec::new());
    server.pages = |_, _| {
        Ok(SyncPage {
            bookmarks: Vec::new(),
            deleted_ids: Vec::new(),
            total: 0,
        })
    };
    let report = app.pull_from(&server).await?;
    assert_eq!(report.items, Changes::default());
    assert_eq!(report.unconfirmed, 8);
    assert_eq!(app.number("SELECT count(*) FROM items").await?, Some(8));
    // The next good answer brings the folders and the tags back.
    app.pull().await?;
    assert!(whole.iter().filter(|line| line.contains("Work")).count() > 1);
    app.check().await
}

// --- What waits in the outbox ---

/// The fields of an item that an action can hold.
async fn fields(app: &App, id: BookmarkId) -> Result<[String; 4], Box<dyn std::error::Error>> {
    let item = app.item(id).await?;
    Ok([
        format!("{} {}", item.archived, item.folder_id.is_some()),
        item.saved_at.to_string(),
        item.liked.to_string(),
        app.tags(id).await?.join(" "),
    ])
}

#[tokio::test]
async fn what_an_action_changed_stays_while_it_waits() -> TestResult {
    use Field::{Liked, Place, SavedAt, Tags};
    const ORDER: [Field; 4] = [Place, SavedAt, Liked, Tags];
    let item = ItemId(4);
    let tag = QueuedTag {
        id: local::TagId(1),
        name: "food".to_owned(),
        remote_id: None,
    };
    let cases = [
        (
            Action::Save {
                item,
                url: None,
                refused: 0,
            },
            vec![Place, SavedAt, Tags],
        ),
        (
            Action::Upload {
                item,
                file_name: "notes.md".to_owned(),
            },
            vec![Place, SavedAt, Tags],
        ),
        (
            Action::Move {
                item,
                to: Destination::Archive,
            },
            vec![Place],
        ),
        (Action::Like { item, liked: true }, vec![Liked]),
        (
            Action::Progress {
                item,
                progress: remote::Progress {
                    percentage: 0.5,
                    timestamp: Timestamp::UNIX_EPOCH,
                },
            },
            vec![],
        ),
        (
            Action::AddTag {
                item,
                tag: tag.clone(),
            },
            vec![Tags],
        ),
        (Action::RemoveTag { item, tag }, vec![Tags]),
    ];
    for (action, stays) in cases {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        app.pull().await?;
        let there = fields(&app, seeds[3]).await?;
        app.run(
            "UPDATE items SET archived = 1, folder_id = NULL, liked = 1, saved_at = 5;
             DELETE FROM item_tags;
             INSERT INTO item_tags (item_id, tag_id)
             SELECT items.id, tags.id FROM items, tags WHERE tags.name = 'food';",
        )
        .await?;
        let here = fields(&app, seeds[3]).await?;
        let local = app.item(seeds[3]).await?.id;
        app.queue(action.clone(), Some(local), Some(seeds[3]))
            .await?;
        let other = app.fake.other_app();
        drop(other.update_bookmark(seeds[3], &titled("Theirs")));

        app.pull().await?;

        let found = fields(&app, seeds[3]).await?;
        for (place, field) in ORDER.into_iter().enumerate() {
            let expected = if stays.contains(&field) {
                &here
            } else {
                &there
            };
            assert_ne!(here[place], there[place], "{field:?}");
            assert_eq!(found[place], expected[place], "{action:?}: {field:?}");
        }
        // What no action changed is the server's.
        let title = app.item(seeds[3]).await?.title;
        assert_eq!(title.as_deref(), Some("Theirs"), "{action:?}");
    }
    Ok(())
}

#[tokio::test]
async fn a_bookmark_deleted_here_does_not_come_back() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let item = app.item(seeds[3]).await?.id;
    app.queue(Action::Delete { item, url: None }, None, Some(seeds[3]))
        .await?;
    app.library
        .call(move |connection| items::delete(connection, item))
        .await?;
    app.fake.advance(10 * MINUTE);
    drop(app.fake.other_app().like_bookmark(seeds[3]));
    for complete in [false, true] {
        if complete {
            app.run("UPDATE sync_state SET since = NULL").await?;
        }
        let report = app.pull().await?;
        assert!(report.read > 0);
        assert!(!report.changed_the_library(), "{report:?}");
        assert!(!app.has(seeds[3]).await?);
    }
    Ok(())
}

/// A row of another version of Lectern, or a damaged one: nobody knows what
/// it changed, so its bookmark stays as it is.
#[tokio::test]
async fn a_row_that_cannot_be_read_holds_its_bookmark() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    for seed in [seeds[3], seeds[4], seeds[5]] {
        let item = app.item(seed).await?.id;
        app.library
            .call(move |connection| {
                connection.execute(
                    "INSERT INTO outbox (item_id, remote_id, action, created_at)
                     VALUES (?1, ?2, 'launch', 0)",
                    params![item, seed],
                )?;
                Ok(())
            })
            .await?;
    }
    let before = [fields(&app, seeds[3]).await?, fields(&app, seeds[4]).await?];
    let gone = app.item(seeds[5]).await?.id;
    app.library
        .call(move |connection| items::delete(connection, gone))
        .await?;

    let other = app.fake.other_app();
    drop(other.like_bookmark(seeds[3]));
    drop(other.like_bookmark(seeds[5]));
    drop(other.delete_bookmark(seeds[4]));
    let rust = app.fake.tags().into_iter().find(|tag| tag.name == "rust");
    app.fake.remove_tag(rust.ok_or("no tag")?.id)?;
    let report = app.pull().await?;

    assert_eq!(report.end, Some(End::Whole));
    // It may be a delete, and nobody asks for a complete pull for it.
    assert!(app.since().await?.is_some_and(|since| since > FIRST));
    assert_eq!(fields(&app, seeds[3]).await?, before[0]);
    assert_eq!(fields(&app, seeds[4]).await?, before[1]);
    assert!(!app.has(seeds[5]).await?);
    Ok(())
}

/// Saved again here, and deleted there: the save wins, or it would have
/// nothing to send.
#[tokio::test]
async fn an_item_with_a_save_that_waits_is_not_deleted() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let item = app.item(seeds[0]).await?.id;
    app.queue(
        Action::Save {
            item,
            url: None,
            refused: 0,
        },
        Some(item),
        Some(seeds[0]),
    )
    .await?;
    let item = app.item(seeds[2]).await?.id;
    let upload = Action::Upload {
        item,
        file_name: "notes.md".to_owned(),
    };
    app.queue(upload, Some(item), Some(seeds[2])).await?;
    // Any other action goes with its bookmark.
    let liked = app.item(seeds[1]).await?.id;
    let like = Action::Like {
        item: liked,
        liked: true,
    };
    app.queue(like, Some(liked), Some(seeds[1])).await?;
    let other = app.fake.other_app();
    for seed in &seeds[..3] {
        drop(other.delete_bookmark(*seed));
    }
    let report = app.pull().await?;
    assert_eq!(report.items.removed, 1);
    assert!(app.has(seeds[0]).await?);
    assert!(!app.has(seeds[1]).await?);
    assert!(app.has(seeds[2]).await?);
    assert_eq!(app.number("SELECT count(*) FROM outbox").await?, Some(3));
    // Nobody wonders where its bookmark is.
    app.run("UPDATE sync_state SET since = NULL").await?;
    assert_eq!(app.pull().await?.unconfirmed, 0);
    Ok(())
}

#[tokio::test]
async fn a_folder_deleted_here_does_not_come_back() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let folder = app.item(seeds[3]).await?.folder_id.ok_or("no folder")?;
    let deleted = app
        .library
        .call(move |connection| folders::delete(connection, folder))
        .await?;
    let remote_id = deleted.remote_id.ok_or("no remote id")?;
    let delete = Action::DeleteFolder {
        folder,
        title: deleted.title,
        remote_id: Some(remote_id),
    };
    app.queue(delete, None, None).await?;
    app.run("UPDATE sync_state SET since = NULL").await?;

    let report = app.pull().await?;
    assert!(!report.changed_the_library(), "{report:?}");
    assert_eq!(app.item(seeds[3]).await?.folder_id, None);
    assert!(app.item(seeds[4]).await?.folder_id.is_some());
    Ok(())
}

#[tokio::test]
async fn an_order_made_here_stays_while_it_waits() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    app.pull().await?;
    let titles = || {
        app.library.call(|connection| {
            let folders = folders::list(connection)?;
            Ok(folders
                .into_iter()
                .map(|folder| folder.title)
                .collect::<Vec<_>>())
        })
    };
    assert_eq!(titles().await?, ["Work", "Home"]);
    app.library
        .call(|connection| {
            let transaction = connection.transaction()?;
            let mut order: Vec<_> = folders::list(&transaction)?
                .iter()
                .map(|folder| folder.id)
                .collect();
            order.reverse();
            folders::reorder(&transaction, &order)?;
            Ok(transaction.commit()?)
        })
        .await?;
    app.queue(Action::ReorderFolders {}, None, None).await?;
    let report = app.pull().await?;
    assert_eq!(titles().await?, ["Home", "Work"]);
    // The server's order comes and goes inside the transaction.
    assert_eq!(report.folders, Changes::default());

    app.run("DELETE FROM outbox").await?;
    app.pull().await?;
    assert_eq!(titles().await?, ["Work", "Home"]);
    Ok(())
}

#[tokio::test]
async fn a_tag_renamed_here_keeps_its_name_while_that_waits() -> TestResult {
    // The local id that the action has may be gone, when two tags became
    // one: Instapaper's then tells which tag it is.
    for gone in [false, true] {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        app.pull().await?;
        let rust = app
            .library
            .call(|connection| {
                let rust = tags::find_by_name(connection, "rust")?.ok_or(LibraryError::NotFound)?;
                tags::rename(connection, rust.id, "Rust language")?;
                Ok(rust)
            })
            .await?;
        let queued = QueuedTag {
            id: if gone { local::TagId(999) } else { rust.id },
            name: "Rust language".to_owned(),
            remote_id: rust.remote_id.filter(|_| gone),
        };
        app.queue(Action::RenameTag { tag: queued }, None, None)
            .await?;
        app.run("UPDATE sync_state SET since = NULL").await?;

        let report = app.pull().await?;
        assert!(!report.changed_the_library(), "{report:?}");
        assert_eq!(app.tags(seeds[3]).await?, ["Rust language"]);
        assert_eq!(app.tags(seeds[4]).await?, ["Rust language", "food"]);

        app.run("DELETE FROM outbox").await?;
        app.pull().await?;
        app.check().await?;
    }
    Ok(())
}

/// A tag deleted there leaves the articles, but for one whose tags changed
/// here and wait: the answer to that action has the whole list.
#[tokio::test]
async fn a_tag_action_that_waits_spares_the_tags_of_its_item() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let item = app.item(seeds[3]).await?.id;
    let tag = QueuedTag {
        id: local::TagId(1),
        name: "food".to_owned(),
        remote_id: None,
    };
    app.queue(Action::AddTag { item, tag }, Some(item), Some(seeds[3]))
        .await?;
    let like = app.item(seeds[4]).await?.id;
    let action = Action::Like {
        item: like,
        liked: true,
    };
    app.queue(action, Some(like), Some(seeds[4])).await?;
    let rust = app.fake.tags().into_iter().find(|tag| tag.name == "rust");
    app.fake.remove_tag(rust.ok_or("no tag")?.id)?;
    app.pull().await?;
    assert_eq!(app.tags(seeds[3]).await?, ["rust"]);
    assert_eq!(app.tags(seeds[4]).await?, ["food"]);
    Ok(())
}

// --- What the outbox does when a pull ends ---

const PAGE: &str = "https://example.org/a-page";

fn lost() -> Step {
    Step::LoseAnswer(ApiError::Network(RequestFailure::Timeout))
}

/// A save with no answer goes again after the next pull, also in an account
/// that is really empty, where no pull brings something and none is a proof
/// for the undo of a save (the plan, item 4): the outbox reads the time of the
/// last pull, and that pull has ended.
#[tokio::test]
async fn with_an_empty_account_a_save_with_no_answer_goes_again_after_the_next_pull() -> TestResult
{
    let app = App::new().await?;
    assert_eq!(app.pull().await?.end, Some(End::Whole));
    let item = app.save(PAGE).await?;
    let timeout = ApiError::Network(RequestFailure::Timeout);
    app.fake
        .script_on(Endpoint::SaveBookmark, [Step::Fail(timeout)]);
    assert_eq!(app.push().await?.sent, 0);
    assert_eq!(app.fake.calls_to(Endpoint::SaveBookmark).len(), 1);

    // Every pull of an empty account is complete and comes to nothing: it is no
    // proof for the undo of a save, and it is a pull all the same.
    app.fake.advance(Duration::from_hours(1));
    assert_eq!(app.pull().await?.end, Some(End::Whole));
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, None);
    assert_eq!(
        app.number("SELECT pulled_at FROM sync_state").await?,
        Some(app.fake.now().as_second())
    );
    assert_eq!(app.since().await?, Some(FIRST));
    assert_eq!(app.push().await?.sent, 1);
    assert_eq!(app.fake.calls_to(Endpoint::SaveBookmark).len(), 2);
    assert_eq!(app.items_of(PAGE).await?.len(), 1);
    assert_eq!(app.items_of(PAGE).await?[0].0, item);
    app.pull().await?;
    app.check().await
}

/// A folder that was deleted here while nobody knew whether its creation had
/// arrived has no id here, and the account has it by then: the pull passes it
/// over by its title, or it would come back, and the delete would find it.
#[tokio::test]
async fn a_folder_deleted_here_whose_creation_had_no_answer_does_not_come_back() -> TestResult {
    let app = App::new().await?;
    app.pull().await?;
    let folder = app
        .act(|transaction, now| outbox::create_folder(transaction, "Work", now))
        .await?
        .id;
    app.fake.script_on(Endpoint::CreateFolder, [lost()]);
    assert_eq!(app.push().await?.sent, 0);
    assert_eq!(app.fake.folders().len(), 1);
    app.act(move |transaction, now| outbox::delete_folder(transaction, folder, now, None))
        .await?;

    for complete in [false, true] {
        if complete {
            app.run("UPDATE sync_state SET since = NULL").await?;
        }
        let report = app.pull().await?;
        assert_eq!(report.end, Some(End::Whole));
        assert_eq!(report.folders, Changes::default(), "{report:?}");
        assert_eq!(app.number("SELECT count(*) FROM folders").await?, Some(0));
    }
    // The delete finds it by its title, and the two agree.
    app.fake.advance(Duration::from_hours(7));
    assert_eq!(app.push().await?.stopped, None);
    assert_eq!(app.fake.folders(), []);
    app.pull().await?;
    app.check().await
}

/// The same, with the id known: what [`Action::deletes_folder`] says is all
/// that the pull leaves out, by the id or by the title and by nothing else.
#[tokio::test]
async fn only_the_folder_that_a_delete_names_is_left_out() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let work = app.item(seeds[3]).await?.folder_id.ok_or("no folder")?;
    let theirs = app.fake.folders();
    let named = |title: &str| theirs.iter().find(|folder| folder.title == title).cloned();
    let (work_there, home) = (
        named("Work").ok_or("no Work")?,
        named("Home").ok_or("no Home")?,
    );
    // By the title alone, with no id, in other letters: Home stays.
    let delete = Action::DeleteFolder {
        folder: work,
        title: " work".to_owned(),
        remote_id: None,
    };
    app.queue(delete, None, None).await?;
    app.run("DELETE FROM folders WHERE title = 'Work'").await?;
    app.run("UPDATE sync_state SET since = NULL").await?;
    app.pull().await?;
    let titles = app
        .library
        .call(|connection| {
            let all = folders::list(connection)?;
            Ok(all
                .into_iter()
                .map(|folder| folder.title)
                .collect::<Vec<_>>())
        })
        .await?;
    assert_eq!(titles, ["Home"]);

    // By the id alone, whatever the title says.
    app.run("DELETE FROM outbox").await?;
    let delete = Action::DeleteFolder {
        folder: work,
        title: "Another".to_owned(),
        remote_id: Some(home.id),
    };
    app.queue(delete, None, None).await?;
    app.run("UPDATE sync_state SET since = NULL").await?;
    app.pull().await?;
    let remote_ids = app
        .library
        .call(|connection| {
            let all = folders::list(connection)?;
            Ok(all
                .into_iter()
                .map(|folder| folder.remote_id)
                .collect::<Vec<_>>())
        })
        .await?;
    assert_eq!(remote_ids, [Some(work_there.id)]);
    Ok(())
}

/// The save that left and was never answered made the bookmark. The pull
/// brings it, and the article keeps its id; the transaction that writes
/// the end of the pull has them joined already.
#[tokio::test]
async fn a_save_with_no_answer_that_the_pull_brought_back_is_joined_in_the_same_transaction(
) -> TestResult {
    let app = App::new().await?;
    app.pull().await?;
    let item = app.save(PAGE).await?;
    app.fake.script_on(Endpoint::SaveBookmark, [lost()]);
    assert_eq!(app.push().await?.sent, 0);
    assert_eq!(app.fake.bookmarks().len(), 1);
    assert_eq!(app.rows("save").await?, Some(1));
    // What the table has when the end of the pull is written.
    app.run(
        "CREATE TABLE seen (saves INTEGER);
         CREATE TRIGGER seen AFTER UPDATE OF pulled_at ON sync_state
         BEGIN INSERT INTO seen SELECT count(*) FROM outbox WHERE action = 'save'; END",
    )
    .await?;
    app.fake.advance(10 * MINUTE);

    let report = app.pull().await?;

    assert_eq!(report.end, Some(End::Whole));
    // The article that the page brought is gone, and the screens are told.
    let [Notice::Merged { kept, .. }] = report.notices[..] else {
        return Err(format!("{:?}", report.notices).into());
    };
    assert_eq!(kept, item);
    let bookmark = app.fake.bookmarks().pop().ok_or("no bookmark")?;
    assert_eq!(app.items_of(PAGE).await?, [(item, Some(bookmark.id))]);
    assert_eq!(app.rows("save").await?, Some(0));
    assert_eq!(app.number("SELECT count(*) FROM seen").await?, Some(1));
    assert_eq!(app.number("SELECT saves FROM seen").await?, Some(0));
    Ok(())
}

/// The first page brings the bookmark of a save with no answer, and the second
/// is on its way: the user sees both articles, likes the one that came and
/// deletes the other. The end of the pull takes neither what they liked nor its
/// bookmark.
#[tokio::test]
async fn the_article_that_a_page_brought_and_the_user_liked_stays_when_the_pull_ends() -> TestResult
{
    let app = App::new().await?;
    for page in 0..20 {
        let url = format!("https://example.org/old/{page}");
        app.fake.add_bookmark(NewBookmark::url(url));
    }
    app.fake.advance(MINUTE);
    let mine = app.save(PAGE).await?;
    app.fake.script_on(Endpoint::SaveBookmark, [lost()]);
    app.push().await?;
    app.fake.advance(10 * MINUTE);

    let mut first = app.fake.hold_next(Endpoint::SyncBookmarks);
    let (report, brought) = tokio::join!(app.pull(), async {
        first.arrived().await;
        let mut second = app.fake.hold_next(Endpoint::SyncBookmarks);
        first.release();
        second.arrived().await;
        let both = app.items_of(PAGE).await?;
        let [_, (brought, Some(_))] = both[..] else {
            return Err(LibraryError::NotFound);
        };
        app.act(move |t, now| {
            outbox::like(t, brought, true, now)?;
            outbox::delete(t, mine, now, None)
        })
        .await?;
        second.release();
        Ok(brought)
    });
    let brought = brought?;
    assert_eq!(report?.end, Some(End::Whole));
    app.push().await?;
    app.fake.advance(10 * MINUTE);
    app.pull().await?;

    let there = app.fake.bookmarks();
    let there = there
        .iter()
        .find(|theirs| theirs.url.as_deref() == Some(PAGE));
    let there = there.ok_or("the bookmark is gone")?;
    assert!(there.liked);
    assert_eq!(app.items_of(PAGE).await?, [(brought, Some(there.id))]);
    app.check().await
}

/// A save that never left is of a page that another app saved: one article,
/// and the notice that tells the screens which of the two is gone.
#[tokio::test]
async fn a_save_that_never_left_meets_the_bookmark_of_another_app() -> TestResult {
    let app = App::new().await?;
    app.pull().await?;
    let item = app.save(PAGE).await?;
    let bookmark = app.fake.add_bookmark(NewBookmark::url(PAGE));
    app.fake.advance(10 * MINUTE);

    let report = app.pull().await?;

    let [Notice::Merged { gone, kept }] = report.notices[..] else {
        return Err(format!("{:?}", report.notices).into());
    };
    assert_eq!(gone, item);
    assert_eq!(app.items_of(PAGE).await?, [(kept, Some(bookmark))]);
    assert_eq!(app.rows("save").await?, Some(0));
    assert_eq!(app.number("SELECT count(*) FROM items").await?, Some(1));
    Ok(())
}

/// A cycle that is cut is not a whole pull: nothing is joined, and the notices
/// come with the next one.
#[tokio::test]
async fn a_pull_that_is_cut_does_not_join_what_waits() -> TestResult {
    let app = App::new().await?;
    app.pull().await?;
    app.save(PAGE).await?;
    let bookmark = app.fake.add_bookmark(NewBookmark::url(PAGE));
    app.fake.advance(10 * MINUTE);

    let server = miscounting(&app);
    let report = app.pull_from(&server).await?;
    assert_eq!(report.end, Some(End::Cut));
    assert_eq!(report.items.added, 1);
    assert_eq!(report.notices, []);
    assert_eq!(app.items_of(PAGE).await?.len(), 2);
    assert_eq!(app.rows("save").await?, Some(1));

    let report = app.pull().await?;
    assert_eq!(report.end, Some(End::Whole));
    assert_eq!(report.notices.len(), 1);
    let found = app.items_of(PAGE).await?;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1, Some(bookmark));
    assert_eq!(app.rows("save").await?, Some(0));
    Ok(())
}

/// A pull that stops because the account changed, or the switch went off,
/// joins nothing either.
#[tokio::test]
async fn a_pull_that_is_stopped_does_not_join_what_waits() -> TestResult {
    for meanwhile in [
        Meanwhile::TurnOff,
        Meanwhile::Disconnect,
        Meanwhile::Replace,
    ] {
        let app = App::new().await?;
        app.pull().await?;
        app.save(PAGE).await?;
        app.fake.add_bookmark(NewBookmark::url(PAGE));
        app.fake.advance(10 * MINUTE);
        let mut server = Server::new(&app);
        server.meanwhile = Some((3, meanwhile));
        let report = app.pull_from(&server).await?;
        assert_eq!(report.end, Some(End::Stopped), "{meanwhile:?}");
        assert_eq!(report.notices, [], "{meanwhile:?}");
        assert_eq!(app.rows("save").await?, Some(1), "{meanwhile:?}");
    }
    Ok(())
}

/// A failure of the library inside the join takes the end of the pull with it:
/// nothing of `sync_state` moves, and the next cycle reads the same again.
#[tokio::test]
async fn a_failure_inside_the_join_leaves_sync_state_as_it_was() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    app.pull().await?;
    app.save(PAGE).await?;
    app.fake.add_bookmark(NewBookmark::url(PAGE));
    app.fake.advance(10 * MINUTE);
    let state = "SELECT since * 1000000 + pulled_at FROM sync_state";
    let before = app.number(state).await?;
    let missing = app.number("SELECT missing FROM sync_state").await?;
    // The queue cannot be read, as by a damaged file.
    app.run("ALTER TABLE outbox RENAME COLUMN sent_at TO sent_at_gone")
        .await?;

    let failed = app.pull().await;

    assert!(matches!(failed, Err(SyncError::Library(_))), "{failed:?}");
    assert_eq!(app.number(state).await?, before);
    assert_eq!(app.number("SELECT missing FROM sync_state").await?, missing);
    // The pages were stored, each in its transaction, and they stay.
    assert_eq!(app.items_of(PAGE).await?.len(), 2);

    app.run("ALTER TABLE outbox RENAME COLUMN sent_at_gone TO sent_at")
        .await?;
    let report = app.pull().await?;
    assert_eq!(report.end, Some(End::Whole));
    assert_eq!(report.notices.len(), 1);
    assert_eq!(app.items_of(PAGE).await?.len(), 1);
    assert_ne!(app.number(state).await?, before);
    Ok(())
}

/// What the rows on hold say is read from their fields alone: a save with the
/// address of its article and a count of refusals, and a delete with an
/// address, hold what any other one does.
#[tokio::test]
async fn the_rows_that_hold_a_bookmark_hold_it_with_every_field_they_have() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let url = Some("https://example.com/1".to_owned());

    // A save that waits keeps its article, deleted there.
    let item = app.item(seeds[0]).await?.id;
    let save = Action::Save {
        item,
        url: url.clone(),
        refused: 2,
    };
    app.queue(save, Some(item), Some(seeds[0])).await?;
    // A delete that waits keeps its bookmark from coming back.
    let item = app.item(seeds[1]).await?.id;
    let delete = Action::Delete {
        item,
        url: Some("https://example.com/2".to_owned()),
    };
    app.queue(delete, None, Some(seeds[1])).await?;
    app.library
        .call(move |connection| items::delete(connection, item))
        .await?;
    let other = app.fake.other_app();
    drop(other.delete_bookmark(seeds[0]));
    drop(other.like_bookmark(seeds[1]));
    app.fake.advance(10 * MINUTE);

    for complete in [false, true] {
        if complete {
            app.run("UPDATE sync_state SET since = NULL").await?;
        }
        let report = app.pull().await?;
        assert_eq!(report.end, Some(End::Whole));
        assert!(app.has(seeds[0]).await?, "the save holds it");
        assert!(!app.has(seeds[1]).await?, "the delete holds it");
    }
    Ok(())
}

// --- A delete that waits, and goes while a cycle runs ---

/// The cycle passes over a bookmark that has a delete in the queue. If the user
/// undoes the delete before the cycle ends, what the page said of the bookmark
/// was not stored, and it does not come again with a later `since`: the next
/// pull is a complete one. A delete that was sent leaves nothing to read.
#[tokio::test]
async fn a_delete_that_is_undone_during_a_cycle_makes_the_next_pull_complete() -> TestResult {
    // Newest first, in pages of four: the first has the seeds 5 to 8.
    for (undone, request) in [(true, 4), (true, 3), (false, 4)] {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        app.pull().await?;
        app.fake.advance(10 * MINUTE);
        let item = app.item(seeds[7]).await?.id;
        let deleted = app
            .act(move |t, now| outbox::delete(t, item, now, Some(now + MINUTE)))
            .await?;
        drop(app.fake.other_app().unlike_bookmark(seeds[7]));
        // Everything changed, for the nine entries to come in three pages;
        // and not complete, as the undo of a delete asks for that itself when
        // `since` moved.
        for seed in seeds {
            drop(app.fake.other_app().update_bookmark(seed, &titled("Again")));
        }
        let mut server = Server::new(&app);
        server.deleting = Some((
            request,
            if undone {
                Deleting::Undone(Box::new(deleted))
            } else {
                Deleting::Sent
            },
        ));

        let report = app.pull_from(&server).await?;

        assert_eq!(report.end, Some(End::Whole));
        let case = format!("undone {undone}, at {request}");
        // Undone after the page that passed over it: the like is not here.
        // Undone before that page, the page is stored; but the lists were
        // stored without the article, so the next pull is complete anyway
        // (see `a_tag_that_left_the_account_and_comes_back_with_an_undo_goes_in_the_next_pull`).
        assert_eq!(app.since().await?.is_none(), undone, "{case}");
        assert_eq!(app.has(seeds[7]).await?, undone, "{case}");
        if undone {
            assert_eq!(app.item(seeds[7]).await?.liked, request == 4, "{case}");
        }
        app.pull().await?;
        if undone {
            assert!(!app.item(seeds[7]).await?.liked, "{case}");
        }
    }
    Ok(())
}

/// The deleted ids before the bookmarks, as a server may give them: a page
/// that says what was deleted, and that the user then undoes.
#[allow(clippy::unnecessary_wraps)]
fn ids_first(request: &SyncRequest, all: SyncPage) -> Result<SyncPage, ApiError> {
    let from = usize::try_from(request.offset).unwrap_or(usize::MAX);
    let to = from.saturating_add(usize::from(request.limit));
    let ids = all.deleted_ids.len();
    let asked = |place: usize| (from..to).contains(&place);
    let mut page = SyncPage {
        bookmarks: Vec::new(),
        deleted_ids: Vec::new(),
        total: all.total,
    };
    for (place, id) in (0..).zip(all.deleted_ids) {
        if asked(place) {
            page.deleted_ids.push(id);
        }
    }
    for (place, bookmark) in (ids..).zip(all.bookmarks) {
        if asked(place) {
            page.bookmarks.push(bookmark);
        }
    }
    Ok(page)
}

/// Every seed but `but` changes, so that the entries come in more than one
/// page, and ten minutes go by: what the other app did is older than the
/// five that the next `since` steps back.
fn everything_else_changed(app: &App, seeds: &Seeds, but: BookmarkId) {
    for seed in seeds.iter().filter(|seed| **seed != but) {
        drop(
            app.fake
                .other_app()
                .update_bookmark(*seed, &titled("Again")),
        );
    }
    app.fake.advance(10 * MINUTE);
}

/// The request of the first page is the third: after the two lists.
const FIRST_PAGE: usize = 3;

/// An article deleted here and there: the page says that it is gone, and
/// there is no article to take it, as its delete waits. If the user undoes the
/// delete after the page went by, the article is back, nothing says again that
/// it is gone, and the next pull is complete. One undone before the page is
/// deleted by it, as the server says.
#[tokio::test]
async fn an_article_deleted_here_and_there_and_undone_during_a_cycle_goes_in_the_next_pull(
) -> TestResult {
    // The ids first, in pages of four: the first page has the deleted one.
    for undo in [Some(FIRST_PAGE + 1), Some(FIRST_PAGE), None] {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        app.pull().await?;
        app.fake.advance(10 * MINUTE);
        let gone = seeds[7];
        let item = app.item(gone).await?.id;
        let deleted = app
            .act(move |t, now| outbox::delete(t, item, now, Some(now + MINUTE)))
            .await?;
        drop(app.fake.other_app().delete_bookmark(gone));
        everything_else_changed(&app, &seeds, gone);
        let mut server = Server::new(&app);
        server.pages = ids_first;
        server.deleting = undo.map(|at| (at, Deleting::Undone(Box::new(deleted))));

        let report = app.pull_from(&server).await?;

        let case = format!("undone at {undo:?}");
        assert_eq!(report.end, Some(End::Whole), "{case}");
        // Back, after the page that said it was gone.
        let back = undo == Some(FIRST_PAGE + 1);
        assert_eq!(app.has(gone).await?, back, "{case}");
        assert_eq!(app.since().await?.is_none(), back, "{case}");
        app.pull().await?;
        assert!(!app.has(gone).await?, "{case}");
        if undo.is_some() {
            app.check().await?;
        }
    }
    Ok(())
}

/// The user deletes an article after the lists, when `begin` has seen no
/// delete, and undoes it after the page that passed over the bookmark: what the
/// page said of it, that it changed or that it is gone, was not stored, and no
/// later `since` says it again. The pass over the bookmark is what asks for a
/// complete pull.
#[tokio::test]
async fn a_delete_made_after_the_lists_and_undone_after_the_page_makes_the_next_pull_complete(
) -> TestResult {
    for gone in [false, true] {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        app.pull().await?;
        app.fake.advance(10 * MINUTE);
        let changed = seeds[7];
        let item = app.item(changed).await?.id;
        let other = app.fake.other_app();
        if gone {
            drop(other.delete_bookmark(changed));
        }
        // Everything changed, for the nine entries to come in three pages, the
        // first with the seeds 5 to 8; the ids of what is gone come first.
        for seed in seeds.iter().filter(|seed| **seed != changed || !gone) {
            drop(other.update_bookmark(*seed, &titled("Again")));
        }
        app.fake.advance(10 * MINUTE);
        let mut server = Server::new(&app);
        server.pages = ids_first;
        server.deleting = Some((
            FIRST_PAGE,
            Deleting::DeleteAndUndo {
                item,
                undo_at: FIRST_PAGE + 1,
            },
        ));

        let report = app.pull_from(&server).await?;

        let case = format!("gone {gone}");
        assert_eq!(report.end, Some(End::Whole), "{case}");
        assert!(app.has(changed).await?, "back: {case}");
        assert!(app.since().await?.is_none(), "{case}");
        app.pull().await?;
        assert_eq!(app.has(changed).await?, !gone, "{case}");
        app.check().await?;
    }
    Ok(())
}

/// A folder deleted here, that another app puts an article in: the article
/// goes to To Read, as the folder is not in the library. If the user undoes the
/// delete of the folder, the folder is back, with the articles that it had, and
/// not this one: the next pull is complete.
#[tokio::test]
async fn a_folder_deleted_here_and_undone_during_a_cycle_gets_its_new_articles_in_the_next_pull(
) -> TestResult {
    for undo in [Some(FIRST_PAGE + 1), Some(FIRST_PAGE), None] {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        app.pull().await?;
        app.fake.advance(10 * MINUTE);
        let home = app
            .library
            .call(|connection| folders::list(connection))
            .await?
            .into_iter()
            .find(|folder| folder.title == "Home")
            .ok_or("no folder")?;
        let deleted = app
            .act(move |t, now| outbox::delete_folder(t, home.id, now, Some(now + MINUTE)))
            .await?;
        let theirs = home.remote_id.ok_or("a folder with no remote id")?;
        // The newest article, in the first page.
        let moved = seeds[8];
        drop(
            app.fake
                .other_app()
                .move_bookmark(moved, MoveTarget::Folder(theirs)),
        );
        everything_else_changed(&app, &seeds, moved);
        let mut server = Server::new(&app);
        server.deleting = undo.map(|at| (at, Deleting::UndoneFolder(Box::new(deleted))));

        let report = app.pull_from(&server).await?;

        let case = format!("undone at {undo:?}");
        assert_eq!(report.end, Some(End::Whole), "{case}");
        // Back after the page, which put the article in To Read.
        let back = undo == Some(FIRST_PAGE + 1);
        assert_eq!(app.since().await?.is_none(), back, "{case}");
        let after_it = app.item(moved).await?.folder_id;
        assert_eq!(after_it.is_some(), undo == Some(FIRST_PAGE), "{case}");
        app.pull().await?;
        let there = app.item(moved).await?.folder_id.is_some();
        assert_eq!(there, undo.is_some(), "{case}");
        if undo.is_some() {
            app.check().await?;
        }
    }
    Ok(())
}

/// A list that lacks a folder takes it away from the library, and the complete
/// pull that follows puts its articles in no folder. If the user makes a folder
/// with its title before the next pull, the push links it to the folder of the
/// account and asks for a complete pull, which puts the articles back in it.
#[tokio::test]
async fn a_folder_that_a_wrong_list_took_away_and_the_user_made_again_gets_its_articles_back(
) -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    app.fake.advance(10 * MINUTE);
    let mut server = Server::new(&app);
    server.folders = |list| Ok(list.into_iter().filter(|f| f.title != "Work").collect());
    app.pull_from(&server).await?;
    assert_eq!(app.item(seeds[3]).await?.folder_id, None);

    app.act(|t, now| outbox::create_folder(t, "Work", now))
        .await?;
    app.fake.advance(10 * MINUTE);
    app.push().await?;
    app.fake.advance(10 * MINUTE);
    app.pull().await?;

    assert!(app.item(seeds[3]).await?.folder_id.is_some());
    Ok(())
}

/// A tag that left the account and was only in an article deleted here goes
/// with it. If the user undoes the delete after the lists, the article is back
/// with the tag, made again here, and no bookmark changed: the next pull is
/// complete.
#[tokio::test]
async fn a_tag_that_left_the_account_and_comes_back_with_an_undo_goes_in_the_next_pull(
) -> TestResult {
    for undo in [Some(FIRST_PAGE), None] {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        let lonely = seeds[8];
        let other = app.fake.other_app();
        let request = TagsRequest {
            add_tags: vec![TagRef::Name("lonely".to_owned())],
            ..TagsRequest::default()
        };
        drop(other.tag_bookmark(lonely, &request));
        app.fake.advance(10 * MINUTE);
        app.pull().await?;
        assert_eq!(app.tags(lonely).await?, ["lonely"]);
        app.fake.advance(10 * MINUTE);
        let item = app.item(lonely).await?.id;
        // With a like that waits, which the undo puts back in the queue.
        let deleted = app
            .act(move |t, now| {
                outbox::like(t, item, true, now)?;
                outbox::delete(t, item, now, Some(now + MINUTE))
            })
            .await?;
        let tag = app
            .fake
            .tags()
            .into_iter()
            .find(|tag| tag.name == "lonely")
            .ok_or("no tag")?;
        // No bookmark changes with it.
        drop(app.fake.remove_tag(tag.id));
        app.fake.advance(10 * MINUTE);
        let mut server = Server::new(&app);
        server.deleting = undo.map(|at| (at, Deleting::Undone(Box::new(deleted))));

        let report = app.pull_from(&server).await?;

        let case = format!("undone at {undo:?}");
        assert_eq!(report.end, Some(End::Whole), "{case}");
        assert_eq!(app.has(lonely).await?, undo.is_some(), "{case}");
        assert_eq!(app.since().await?.is_none(), undo.is_some(), "{case}");
        if undo.is_some() {
            // The lists asked for a complete pull at once (the account lost a
            // tag while a delete waited), so this cycle reads the bookmark too,
            // and it takes the tag that the undo made again, in Lectern alone,
            // away. The end asks for another all the same: nothing says that
            // the undo did not come after the page.
            assert_eq!(app.tags(lonely).await?, Vec::<String>::new(), "{case}");
            app.pull().await?;
            assert_eq!(app.tags(lonely).await?, Vec::<String>::new(), "{case}");
        }
    }
    Ok(())
}

/// The lists take a tag away with an article that waits for its delete, and the
/// cycle does not end whole: an error, the future dropped, the switch off, a
/// disconnect and a new connection. The undo then comes after, and the next pull
/// brings nothing that tells the tag: it has to be complete, from the lists on.
#[tokio::test]
async fn a_tag_taken_by_the_lists_with_a_delete_that_waits_is_made_good_by_the_next_pull(
) -> TestResult {
    let stops = [
        Stop::Error,
        Stop::Dropped,
        Stop::User(Meanwhile::TurnOff),
        Stop::User(Meanwhile::Disconnect),
    ];
    for stop in stops {
        let mut step = 2;
        loop {
            let app = App::new().await?;
            let seeds = seed(&app.fake);
            let lonely = seeds[8];
            let request = TagsRequest {
                add_tags: vec![TagRef::Name("lonely".to_owned())],
                ..TagsRequest::default()
            };
            drop(app.fake.other_app().tag_bookmark(lonely, &request));
            app.fake.advance(10 * MINUTE);
            app.pull().await?;
            app.fake.advance(10 * MINUTE);
            let item = app.item(lonely).await?.id;
            let deleted = app
                .act(move |t, now| outbox::delete(t, item, now, Some(now + MINUTE)))
                .await?;
            // No bookmark changes with it.
            let tag = app.fake.tags().into_iter().find(|tag| tag.name == "lonely");
            drop(app.fake.remove_tag(tag.ok_or("no tag")?.id));
            app.fake.advance(10 * MINUTE);
            let before = app.since().await?;
            assert!(before.is_some_and(|since| since > FIRST));

            if !stop.at(step, &app).await? {
                break;
            }
            let at = format!("{stop:?} at {step}");
            let taken = app
                .library
                .call(|connection| {
                    let lists = tags::list(connection)?;
                    Ok(!lists.iter().any(|count| count.tag.name == "lonely"))
                })
                .await?;
            // The lists were stored: the tag went with the article, and the next
            // cycle is complete. A cycle stopped before them changed nothing.
            if taken && stop != Stop::Dropped {
                assert_eq!(app.since().await?, Some(FIRST), "{at}");
            } else if taken {
                // A future dropped after the end of the cycle: it is whole.
                assert_ne!(app.since().await?, before, "{at}");
            } else {
                assert_eq!(app.since().await?, before, "{at}");
            }

            app.fake.advance(MINUTE);
            app.connect().await?;
            app.act(move |t, now| outbox::undo_delete(t, &deleted, now))
                .await?;
            let report = app.pull().await?;
            assert_eq!(report.end, Some(End::Whole), "{at}");
            assert_eq!(app.tags(lonely).await?, Vec::<String>::new(), "{at}");
            // But for the tag that nothing of the account holds (a known gap).
            let gap = app.the_tags_that_are_not_of_the_account().await?;
            let mut here = app.everything().await?;
            here.retain(|line| !gap.contains(line));
            assert_eq!(here, account(&app.fake), "{at}");
            step += 1;
        }
        // The two lists, the page, and the end.
        assert!(step >= 4, "{stop:?}: {step} steps");
    }
    Ok(())
}

/// The lists ask for the complete pull when they take a tag away and a delete
/// waits, whichever article it is: nothing tells whose tag it was. A tag that
/// goes with nothing waiting, and a tag that is only renamed, ask for nothing.
#[tokio::test]
async fn a_tag_that_goes_or_is_renamed_asks_for_a_complete_pull_only_if_a_delete_waits(
) -> TestResult {
    for (waits, renamed) in [(false, false), (true, false), (true, true), (false, true)] {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        let tag = app.fake.add_tag("extra");
        app.pull().await?;
        assert!(app.tags(seeds[0]).await?.is_empty());
        app.fake.advance(10 * MINUTE);
        if waits {
            let item = app.item(seeds[0]).await?.id;
            app.act(move |t, now| outbox::delete(t, item, now, Some(now + MINUTE)))
                .await?;
        }
        if renamed {
            drop(app.fake.other_app().rename_tag(tag, "renamed"));
        } else {
            drop(app.fake.remove_tag(tag));
        }
        app.fake.clear_calls();
        let report = app.pull().await?;
        let case = format!("a delete waits {waits}, renamed {renamed}");
        let changes = if renamed {
            report.tags.changed
        } else {
            report.tags.removed
        };
        assert_eq!(changes, 1, "{case}");
        let complete = pages(&app.fake)[0].0 == FIRST;
        assert_eq!(complete, waits && !renamed, "{case}");
    }
    Ok(())
}

// --- The pull as it is made, with its own numbers ---

/// What `pull` asks for with the numbers of production, in an account of more
/// than one page: five hundred entries, twenty of them again in the next page,
/// and fifty in a transaction.
#[tokio::test]
async fn the_pull_has_pages_of_five_hundred_and_transactions_of_fifty() -> TestResult {
    let app = App::new().await?;
    crowded(&app, 1_300);
    let fake = app.fake.clone();
    let steps = AtomicUsize::new(0);
    let account = fake.user().id;
    let report = pull(
        &app.library,
        &app.fake,
        account,
        move || fake.now(),
        |_| {
            steps.fetch_add(1, Ordering::Relaxed);
        },
    )
    .await?;

    assert_eq!(report.end, Some(End::Whole));
    assert_eq!((report.read, report.total), (1_300, 1_300));
    assert_eq!(report.items.added, 1_300);
    let limit = PAGE_LIMIT;
    assert_eq!(limit, 500);
    assert_eq!(
        pages(&app.fake),
        [(1, limit, 0), (1, limit, 480), (1, limit, 960)]
    );
    // The lists; and the pages, which read twenty entries twice, in fifties.
    assert_eq!(steps.load(Ordering::Relaxed), 1 + 10 + 10 + 7);
    app.check().await
}

/// A page that cannot be read is asked for again with a hundred entries, which
/// then stay the limit: the pages of those, with their overlap.
#[tokio::test]
async fn a_page_that_cannot_be_read_comes_in_a_hundred_with_the_real_numbers() -> TestResult {
    let app = App::new().await?;
    // The server of the tests slices the first five hundred entries.
    crowded(&app, 450);
    let mut server = Server::new(&app);
    server.pages = |request, all| {
        if request.limit > 100 {
            return Err(ApiError::InvalidResponse);
        }
        Ok(page(request, all))
    };
    let fake = app.fake.clone();
    let account = fake.user().id;
    let report = pull(&app.library, &server, account, move || fake.now(), |_| {}).await?;

    assert_eq!(report.end, Some(End::Whole));
    app.check().await?;
    let mut expected = vec![(PAGE_LIMIT, 0)];
    expected.extend((0..=400).step_by(80).map(|offset| (100, offset)));
    assert_eq!(*server.asked.lock().unwrap(), expected);
    Ok(())
}

/// The next `since` is the start of the cycle, less the skew; the time of the
/// last pull is its end. A clock that moves while the cycle runs tells them
/// apart.
#[tokio::test]
async fn the_cycle_begins_and_ends_by_the_clock_of_each() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    let base = app.fake.now().as_second();
    let calls = AtomicUsize::new(0);
    let clock = || {
        let call = i64::try_from(calls.fetch_add(1, Ordering::Relaxed)).unwrap_or(i64::MAX);
        Timestamp::from_second(base + 100 * call).unwrap_or(Timestamp::MAX)
    };
    let account = app.fake.user().id;
    let report = pull(&app.library, &app.fake, account, clock, |_| {}).await?;

    assert_eq!(report.end, Some(End::Whole));
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(app.since().await?, Some(base - 300));
    assert_eq!(
        app.number("SELECT pulled_at FROM sync_state").await?,
        Some(base + 100)
    );
    Ok(())
}

// --- A count that does not add up ---

/// Pages as the real ones: a hundred entries, twenty of them from the page
/// before.
const HUNDRED: Paging = Paging {
    limit: 100,
    smaller: 50,
    overlap: 20,
    batch: 50,
};

/// An account of `count` articles saved a second apart, the newest first.
fn crowded(app: &App, count: usize) {
    for number in 0..count {
        app.fake.advance(Duration::from_secs(1));
        let url = format!("https://example.com/{number}");
        app.fake.add_bookmark(NewBookmark::url(url));
    }
    app.fake.advance(10 * MINUTE);
}

/// Each deletion on a page already read moves the entries of the next one up
/// by one place. With more of them than the overlap, an article falls between
/// the two pages, and the cycle that goes on to its end has not read it: it is
/// cut, with its `since` as it was, and the next one brings everything.
#[tokio::test]
async fn more_deletions_than_the_overlap_between_two_pages_hide_nothing() -> TestResult {
    for deleted in [20, 21, 30] {
        let app = App::new().await?;
        crowded(&app, 300);
        let mut newest = app.fake.bookmarks();
        newest.sort_by_key(|bookmark| std::cmp::Reverse(bookmark.time));
        let ids: Vec<_> = newest.iter().take(deleted).map(|one| one.id).collect();
        app.fake.before_next(Endpoint::SyncBookmarks, |_| {});
        app.fake.before_next(Endpoint::SyncBookmarks, move |other| {
            for id in ids {
                drop(other.delete_bookmark(id));
            }
        });

        // The bookmarks, then the deleted ids, as the reference has them.
        let server = Server::new(&app);
        let report = app.pull_paged(&server, HUNDRED).await?;

        let lost = deleted > 20;
        let end = if lost { End::Cut } else { End::Whole };
        assert_eq!(report.end, Some(end), "{deleted} deleted: {report:?}");
        assert_eq!(report.missing > 0, lost, "{deleted} deleted");
        if lost {
            assert_eq!(app.since().await?, Some(FIRST), "{deleted} deleted");
        }
        let report = app.pull_paged(&server, HUNDRED).await?;
        assert_eq!(report.end, Some(End::Whole), "{deleted} deleted");
        assert_eq!(report.missing, 0);
        app.check().await?;
    }
    Ok(())
}

/// The first `N` entries of the answer and no more, as a server that gives
/// less than it counts.
#[allow(clippy::unnecessary_wraps)]
fn keep<const N: usize>(request: &SyncRequest, mut all: SyncPage) -> Result<SyncPage, ApiError> {
    all.bookmarks.truncate(N);
    Ok(page(request, all))
}

/// A cut that repeats with the same numbers is a wrong count, but only when a
/// few are missing, or after a day: with 300 articles, a server that gives 100
/// never has the other 200 taken as lost.
#[tokio::test]
async fn a_cut_that_repeats_is_whole_only_for_a_few_missing_or_after_a_day() -> TestResult {
    // At most one in a hundred, and one at least.
    let few: [(Pages, u64); 3] = [(keep::<297>, 3), (keep::<298>, 2), (keep::<299>, 1)];
    for (pages, missing) in few {
        let app = App::new().await?;
        crowded(&app, 300);
        let mut server = Server::new(&app);
        server.pages = pages;
        let report = app.pull_paged(&server, HUNDRED).await?;
        assert_eq!((report.end, report.missing), (Some(End::Cut), missing));
        assert_eq!(app.since().await?, Some(FIRST));
        let report = app.pull_paged(&server, HUNDRED).await?;
        assert_eq!((report.end, report.missing), (Some(End::Whole), missing));
        assert!(app.since().await?.is_some_and(|since| since > FIRST));
        assert_eq!(app.number("SELECT missing FROM sync_state").await?, None);
        assert_eq!(app.number("SELECT missing_at FROM sync_state").await?, None);
    }

    // One more than that is not a few: the same cut twice stays a cut.
    let app = App::new().await?;
    crowded(&app, 300);
    let mut server = Server::new(&app);
    server.pages = keep::<296>;
    for _ in 0..2 {
        let report = app.pull_paged(&server, HUNDRED).await?;
        assert_eq!((report.end, report.missing), (Some(End::Cut), 4));
    }

    // More than that is cut for ever, until the first cut is a day old.
    let app = App::new().await?;
    crowded(&app, 300);
    let mut server = Server::new(&app);
    server.pages = keep::<100>;
    let first = app.fake.now();
    for wait in [0, 60, 12 * 3600, 12 * 3600 - 61] {
        app.fake.advance(Duration::from_secs(wait));
        let report = app.pull_paged(&server, HUNDRED).await?;
        assert_eq!(
            (report.end, report.missing),
            (Some(End::Cut), 200),
            "{wait}"
        );
        assert_eq!(app.since().await?, Some(FIRST));
        let at = app.number("SELECT missing_at FROM sync_state").await?;
        assert_eq!(at, Some(first.as_second()), "the first of them");
    }
    // The first cut is 24 hours old, to the second.
    app.fake.advance(Duration::from_secs(1));
    let report = app.pull_paged(&server, HUNDRED).await?;
    assert_eq!((report.end, report.missing), (Some(End::Whole), 200));
    assert!(app.since().await?.is_some_and(|since| since > FIRST));
    Ok(())
}

/// What the first page counts is what the cycle reads towards: a later page
/// counts the list as it is then, which has moved.
#[tokio::test]
async fn the_count_of_the_first_page_is_the_one_that_matters() -> TestResult {
    let app = App::new().await?;
    crowded(&app, 300);
    let mut server = Server::new(&app);
    server.pages = |request, mut all| {
        all.bookmarks.truncate(299);
        if request.offset > 0 {
            all.total -= 1;
        }
        Ok(page(request, all))
    };
    let report = app.pull_paged(&server, HUNDRED).await?;
    assert_eq!((report.end, report.missing), (Some(End::Cut), 1));
    assert_eq!(app.since().await?, Some(FIRST));
    Ok(())
}

/// Other numbers start only the count of two in a row: the day is of the first
/// cut since the last whole pull, whatever each one missed.
#[tokio::test]
async fn a_cut_with_other_numbers_starts_only_the_count_of_two_in_a_row() -> TestResult {
    let app = App::new().await?;
    crowded(&app, 300);
    let (mut few, mut more) = (Server::new(&app), Server::new(&app));
    few.pages = keep::<100>;
    more.pages = keep::<101>;
    let first = app.fake.now();
    assert_eq!(app.pull_paged(&few, HUNDRED).await?.end, Some(End::Cut));
    app.fake.advance(Duration::from_hours(20));
    // One more came: the same cut is not a repeat, but the day goes on.
    let report = app.pull_paged(&more, HUNDRED).await?;
    assert_eq!((report.end, report.missing), (Some(End::Cut), 199));
    let at = app.number("SELECT missing_at FROM sync_state").await?;
    assert_eq!(at, Some(first.as_second()));
    assert_eq!(
        app.number("SELECT missing FROM sync_state").await?,
        Some(199)
    );
    // The first cut is more than a day old now, and the numbers do not matter.
    app.fake.advance(Duration::from_hours(5));
    assert_eq!(app.pull_paged(&more, HUNDRED).await?.end, Some(End::Whole));

    // A few, as the second in a row: only with the same number.
    let app = App::new().await?;
    crowded(&app, 300);
    let [mut three, mut two] = [Server::new(&app), Server::new(&app)];
    three.pages = keep::<297>;
    two.pages = keep::<298>;
    for (server, end) in [
        (&three, End::Cut),
        (&two, End::Cut),
        (&three, End::Cut),
        (&three, End::Whole),
    ] {
        assert_eq!(app.pull_paged(server, HUNDRED).await?.end, Some(end));
    }
    Ok(())
}

/// A count that is wrong by another number at every cycle is not a few twice in
/// a row, and never would be whole: the day counts from the first cut since the
/// last whole pull, whatever each one missed.
#[tokio::test]
async fn a_count_that_is_wrong_by_another_number_every_time_is_whole_after_a_day() -> TestResult {
    let app = App::new().await?;
    crowded(&app, 300);
    let answers: [Pages; 4] = [keep::<100>, keep::<101>, keep::<102>, keep::<103>];
    let servers: Vec<_> = answers
        .into_iter()
        .map(|pages| Server {
            pages,
            ..Server::new(&app)
        })
        .collect();
    let first = app.fake.now();
    // Every two hours for a day: never the same twice in a row.
    for (cycle, server) in servers.iter().cycle().take(12).enumerate() {
        let report = app.pull_paged(server, HUNDRED).await?;
        assert_eq!(report.end, Some(End::Cut), "cycle {cycle}");
        let at = app.number("SELECT missing_at FROM sync_state").await?;
        assert_eq!(at, Some(first.as_second()), "cycle {cycle}");
        app.fake.advance(Duration::from_hours(2));
    }
    let report = app.pull_paged(&servers[0], HUNDRED).await?;
    assert_eq!((report.end, report.missing), (Some(End::Whole), 200));
    assert_eq!(app.number("SELECT missing_at FROM sync_state").await?, None);
    Ok(())
}

/// Whether the account has a bookmark of this address.
fn on_the_account(fake: &FakeInstapaper, url: &str) -> bool {
    fake.bookmarks()
        .iter()
        .any(|bookmark| bookmark.url.as_deref() == Some(url))
}

/// The answer was cut, and the day made it whole, but the bookmarks that it
/// hid are not in the library: the proof of a whole pull is not given. The user
/// saves the address of one of them, Instapaper answers with the old bookmark,
/// and the undo of that save would delete it from the account for good.
#[tokio::test]
async fn a_cut_taken_for_whole_by_the_day_is_no_proof_for_the_undo_of_a_save() -> TestResult {
    const HIDDEN: &str = "https://example.com/0";
    // Two hundred of 300 missing: more than a few. The oldest are the hidden.
    let app = App::new().await?;
    crowded(&app, 300);
    let mut server = Server::new(&app);
    server.pages = keep::<100>;
    assert_eq!(app.pull_paged(&server, HUNDRED).await?.end, Some(End::Cut));
    app.fake.advance(Duration::from_hours(25));
    let report = app.pull_paged(&server, HUNDRED).await?;
    assert_eq!((report.end, report.missing), (Some(End::Whole), 200));
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, None);

    let undo = app.save_to_undo(HIDDEN).await?;
    app.push().await?;
    assert_eq!(app.undo_save(undo).await?, outbox::Unsaved::Kept);
    assert!(
        on_the_account(&app.fake, HIDDEN),
        "deleted from the account"
    );

    // The next pulls, which are whole and miss nothing, do not bring it back:
    // what the cut hid is behind their `since`. They are no proof either.
    app.fake.advance(Duration::from_hours(1));
    let good = Server::new(&app);
    assert_eq!(app.pull_from(&good).await?.end, Some(End::Whole));
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, None);
    assert!(!app.has(BookmarkId(2)).await?);

    // A complete pull that is read to its end gives it back.
    app.library
        .call(|connection| account::request_complete_pull(connection))
        .await?;
    assert_eq!(app.pull_paged(&good, HUNDRED).await?.end, Some(End::Whole));
    assert!(app
        .number("SELECT known_at FROM sync_state")
        .await?
        .is_some());
    app.check().await?;
    let new = "https://example.com/new";
    let undo = app.save_to_undo(new).await?;
    app.push().await?;
    assert!(on_the_account(&app.fake, new));
    assert_eq!(app.undo_save(undo).await?, outbox::Unsaved::Gone);
    assert!(!on_the_account(&app.fake, new));
    Ok(())
}

/// The same, with a whole pull before the cut: its `known_at` is cleared, and
/// the pulls that come after, from a `since` that is past what the cut hid, do
/// not write it again.
#[tokio::test]
async fn a_whole_pull_before_the_cut_is_no_proof_after_it() -> TestResult {
    const HIDDEN: &str = "https://example.com/900";
    let app = App::new().await?;
    seed(&app.fake);
    let good = Server::new(&app);
    assert_eq!(app.pull_from(&good).await?.end, Some(End::Whole));
    assert!(app
        .number("SELECT known_at FROM sync_state")
        .await?
        .is_some());

    // Four new bookmarks that another app made, and an answer without them.
    for number in 900..904 {
        app.fake.advance(MINUTE);
        let url = format!("https://example.com/{number}");
        app.fake.other_app().add_bookmark(NewBookmark::url(url));
    }
    app.fake.advance(10 * MINUTE);
    let mut server = Server::new(&app);
    server.pages = |request, mut all| {
        all.bookmarks.clear();
        Ok(page(request, all))
    };
    assert_eq!(app.pull_from(&server).await?.end, Some(End::Cut));
    app.fake.advance(Duration::from_hours(25));
    let report = app.pull_from(&server).await?;
    assert_eq!((report.end, report.missing), (Some(End::Whole), 4));
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, None);

    app.fake.advance(Duration::from_hours(1));
    assert_eq!(app.pull_from(&good).await?.end, Some(End::Whole));
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, None);

    let undo = app.save_to_undo(HIDDEN).await?;
    app.push().await?;
    assert_eq!(app.undo_save(undo).await?, outbox::Unsaved::Kept);
    assert!(
        on_the_account(&app.fake, HIDDEN),
        "deleted from the account"
    );
    Ok(())
}

/// A pull that goes on from a `since` moves the time of the last pull, and the
/// time of the proof only when there is one: it is the proof that the library is
/// the account as of then.
#[tokio::test]
async fn an_incremental_pull_moves_the_time_of_the_proof_only_if_there_is_one() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    app.pull().await?;
    let first = Some(app.fake.now().as_second());
    assert_eq!(app.number("SELECT pulled_at FROM sync_state").await?, first);
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, first);
    app.fake.advance(Duration::from_hours(1));
    app.pull().await?;
    assert_ne!(pages(&app.fake).last().map(|page| page.0), Some(FIRST));
    let second = Some(app.fake.now().as_second());
    assert_eq!(
        app.number("SELECT pulled_at FROM sync_state").await?,
        second
    );
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, second);

    // With no proof, the pulls go on and the proof stays away.
    app.run("UPDATE sync_state SET known_at = NULL").await?;
    app.fake.advance(Duration::from_hours(1));
    app.pull().await?;
    let third = Some(app.fake.now().as_second());
    assert_eq!(app.number("SELECT pulled_at FROM sync_state").await?, third);
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, None);
    Ok(())
}

/// What the user sees as the time of the last sync is of every whole pull, also
/// of the one that the rule of the day took for whole and that is no proof, and
/// of the one that came to nothing.
#[tokio::test]
async fn the_last_sync_shows_after_the_rule_of_the_day() -> TestResult {
    let app = App::new().await?;
    crowded(&app, 300);
    let mut server = Server::new(&app);
    server.pages = keep::<100>;
    assert_eq!(app.pull_paged(&server, HUNDRED).await?.end, Some(End::Cut));
    assert_eq!(app.last_sync().await?, None);
    app.fake.advance(Duration::from_hours(25));
    let report = app.pull_paged(&server, HUNDRED).await?;
    assert_eq!((report.end, report.missing), (Some(End::Whole), 200));
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, None);
    assert_eq!(app.last_sync().await?, Some(app.fake.now().as_second()));
    app.fake.advance(Duration::from_hours(1));
    assert_eq!(
        app.pull_from(&Server::new(&app)).await?.end,
        Some(End::Whole)
    );
    assert_eq!(app.last_sync().await?, Some(app.fake.now().as_second()));

    // An account with nothing in it: no proof, and the sync shows all the same.
    let app = App::new().await?;
    assert_eq!(app.pull().await?.end, Some(End::Whole));
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, None);
    assert_eq!(app.last_sync().await?, Some(app.fake.now().as_second()));
    Ok(())
}

/// A few missing, twice in a row, is the count that is wrong by a number: the
/// pull is whole and is the proof, as before.
#[tokio::test]
async fn a_few_missing_are_still_a_proof() -> TestResult {
    let app = App::new().await?;
    crowded(&app, 300);
    let mut server = Server::new(&app);
    server.pages = keep::<297>;
    assert_eq!(app.pull_paged(&server, HUNDRED).await?.end, Some(End::Cut));
    assert_eq!(app.number("SELECT pulled_at FROM sync_state").await?, None);
    let report = app.pull_paged(&server, HUNDRED).await?;
    assert_eq!((report.end, report.missing), (Some(End::Whole), 3));
    assert!(app
        .number("SELECT known_at FROM sync_state")
        .await?
        .is_some());
    Ok(())
}

/// A whole pull begins the count again, and the disconnect leaves it.
#[tokio::test]
async fn a_whole_pull_forgets_the_cut_and_a_disconnect_keeps_it() -> TestResult {
    let app = App::new().await?;
    crowded(&app, 300);
    let mut server = Server::new(&app);
    server.pages = keep::<100>;
    app.pull_paged(&server, HUNDRED).await?;
    let state = "SELECT missing * 1000000000000 + missing_at FROM sync_state";
    let cut = app.number(state).await?;
    assert!(cut.is_some());
    account::disconnect(&app.library).await?;
    app.connect().await?;
    assert_eq!(app.number(state).await?, cut);
    app.library
        .call(|connection| account::request_complete_pull(connection))
        .await?;
    assert_eq!(app.number(state).await?, None);
    Ok(())
}

/// The first cut written by a clock a year ahead, and then put right: a time
/// that is still to come does not count, and is written again, or the day
/// would take a year.
#[tokio::test]
async fn a_cut_written_by_a_clock_that_was_ahead_does_not_last_a_year() -> TestResult {
    let app = App::new().await?;
    crowded(&app, 300);
    let mut server = Server::new(&app);
    server.pages = keep::<100>;
    let real = app.fake.now();
    app.fake.set_now(real + Duration::from_hours(24 * 365));
    let report = app.pull_paged(&server, HUNDRED).await?;
    assert_eq!(report.end, Some(End::Cut));
    let ahead = app.number("SELECT missing_at FROM sync_state").await?;
    assert_eq!(ahead, Some(real.as_second() + 24 * 365 * 3600));

    // The clock is put right: the cut of the future is not the first.
    app.fake.set_now(real);
    let report = app.pull_paged(&server, HUNDRED).await?;
    assert_eq!((report.end, report.missing), (Some(End::Cut), 200));
    let at = app.number("SELECT missing_at FROM sync_state").await?;
    assert_eq!(at, Some(real.as_second()));

    // A day from then it is whole, as for any other.
    app.fake.advance(Duration::from_hours(24));
    let report = app.pull_paged(&server, HUNDRED).await?;
    assert_eq!(report.end, Some(End::Whole));
    Ok(())
}

/// A complete pull answered with nothing, and a count of nothing, is a wrong
/// answer more than an empty account: `since` stays where it was, so that the
/// next cycle is a complete one too, and its deletions come.
#[tokio::test]
async fn a_complete_pull_answered_with_nothing_is_not_taken_as_read() -> TestResult {
    let nothing: Pages = |_, _| {
        Ok(SyncPage {
            bookmarks: Vec::new(),
            deleted_ids: Vec::new(),
            total: 0,
        })
    };
    for first in [true, false] {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        if !first {
            app.pull().await?;
            app.fake.advance(10 * MINUTE);
            let other = app.fake.other_app();
            drop(other.delete_bookmark(seeds[0]));
            drop(other.delete_bookmark(seeds[1]));
            app.run("UPDATE sync_state SET since = NULL").await?;
        }
        let mut server = Server::new(&app);
        server.pages = nothing;
        let report = app.pull_from(&server).await?;
        assert_eq!(report.end, Some(End::Whole), "first: {first}");
        assert_eq!(app.since().await?, Some(FIRST), "first: {first}");

        let report = app.pull().await?;
        assert_eq!(report.end, Some(End::Whole));
        assert_eq!(report.items.removed, if first { 0 } else { 2 });
        assert!(app.since().await?.is_some_and(|since| since > FIRST));
        app.check().await?;
    }
    // An incremental pull with nothing to bring goes forward, as ever.
    let app = App::new().await?;
    seed(&app.fake);
    app.pull().await?;
    app.fake.advance(10 * MINUTE);
    let before = app.since().await?;
    app.pull().await?;
    assert!(app.since().await? > before);
    Ok(())
}

/// An answer of nothing is no proof of a whole pull: the page is in the account
/// and the first pull came empty, the user saves it again, and the undo of that
/// save would take it for a bookmark that the save made, and delete the old one.
/// While no pull has brought something, the undo leaves the article.
#[tokio::test]
async fn a_complete_pull_answered_with_nothing_is_no_proof_for_the_undo_of_a_save() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    let mut server = Server::new(&app);
    server.pages = |_, _| {
        Ok(SyncPage {
            bookmarks: Vec::new(),
            deleted_ids: Vec::new(),
            total: 0,
        })
    };
    let report = app.pull_from(&server).await?;
    assert_eq!(report.end, Some(End::Whole));
    assert_eq!(app.number("SELECT known_at FROM sync_state").await?, None);

    let saved = app
        .act(|t, now| {
            let mut item = NewItem::new(Origin::Url, Residence::Local, now);
            item.url = Some("https://example.com/1".to_owned());
            outbox::save(t, &item, false, now, None)
        })
        .await?;
    let outbox::Saved::New { undo, .. } = saved else {
        return Err("the article was there".into());
    };
    app.push().await?;
    let undone = app
        .act(move |t, now| outbox::undo_save(t, &undo, now))
        .await?;
    assert_eq!(undone, outbox::Unsaved::Kept);
    app.push().await?;
    assert!(app.fake.bookmark(seeds[0]).is_some());

    // A pull that brought something is one.
    app.fake.advance(10 * MINUTE);
    app.pull().await?;
    assert!(app
        .number("SELECT known_at FROM sync_state")
        .await?
        .is_some());
    Ok(())
}

// --- Lists that come wrong ---

/// One wrong list takes the folders or the tags off every article, and no
/// bookmark changed: only a complete pull puts them back, also when a cycle
/// was cut in between.
#[tokio::test]
async fn a_wrong_empty_list_is_made_good_by_the_next_one() -> TestResult {
    let outage = || ApiError::Server {
        status: 503,
        retry_after: None,
    };
    for case in 0..8 {
        let [folders, cut_the_wrong, cut_the_good] = [1, 2, 4].map(|bit| case & bit != 0);
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        app.pull().await?;

        let mut server = Server::new(&app);
        if folders {
            server.folders = |_| Ok(Vec::new());
        } else {
            server.tags = |_| Ok(Vec::new());
        }
        if cut_the_wrong {
            app.fake.fail_next_on(Endpoint::SyncBookmarks, outage());
        }
        let wrong = app.pull_from(&server).await;
        assert_eq!(wrong.is_err(), cut_the_wrong);
        assert_eq!(app.item(seeds[3]).await?.folder_id.is_none(), folders);
        // The bookmarks bring their tags back in the same cycle.
        let tags = app.tags(seeds[3]).await?;
        assert_eq!(tags.is_empty(), !folders && cut_the_wrong);
        assert_eq!(app.number("SELECT count(*) FROM items").await?, Some(9));

        if cut_the_good {
            app.fake.fail_next_on(Endpoint::SyncBookmarks, outage());
            assert!(app.pull().await.is_err());
        }
        app.pull().await?;
        app.check().await?;
    }
    Ok(())
}

/// A list that cannot be read is not an empty one: the folders and the tags
/// stay, and the articles come all the same.
#[tokio::test]
async fn an_unreadable_list_changes_no_folder_and_no_tag() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let later = app.fake.add_bookmark(
        NewBookmark::url("https://example.com/11")
            .in_folder("Later")
            .tagged("new"),
    );
    let work = app.fake.folders()[0].id;
    app.fake.rename_folder(work, "Office")?;
    for endpoint in [Endpoint::ListFolders, Endpoint::ListTags] {
        app.fake.fail_next_on(endpoint, ApiError::InvalidResponse);
    }
    let report = app.pull().await?;
    assert_eq!(report.end, Some(End::Whole));
    assert_eq!(report.folders, Changes::default());
    assert_eq!(report.tags, Changes::default());
    assert_eq!(app.item(later).await?.folder_id, None);
    assert_eq!(app.tags(later).await?, ["new"]);
    assert!(app.item(seeds[3]).await?.folder_id.is_some());

    // The folder of the new article is known then.
    app.pull().await?;
    app.check().await
}

// --- Pages that come wrong ---

#[tokio::test]
async fn a_page_that_cannot_be_read_is_asked_for_in_smaller_ones() -> TestResult {
    for error in [
        ApiError::InvalidResponse,
        ApiError::Network(RequestFailure::Timeout),
    ] {
        let app = App::new().await?;
        seed(&app.fake);
        app.fake.script_on(
            Endpoint::SyncBookmarks,
            [Step::Answer, Step::Fail(error.clone())],
        );
        let report = app.pull().await?;
        assert_eq!(report.end, Some(End::Whole));
        app.check().await?;
        // The same `since` and offset, and the last page by its own limit.
        let expected = [
            (1, 4, 0),
            (1, 4, 3),
            (1, 2, 3),
            (1, 2, 4),
            (1, 2, 5),
            (1, 2, 6),
            (1, 2, 7),
            (1, 2, 8),
        ];
        assert_eq!(pages(&app.fake), expected, "{error:?}");

        // Nor the small one: the cycle ends, and `since` stays.
        app.run("UPDATE sync_state SET since = NULL").await?;
        app.fake.clear_calls();
        app.fake.script_on(
            Endpoint::SyncBookmarks,
            [Step::Fail(error.clone()), Step::Fail(error.clone())],
        );
        assert_eq!(app.pull().await, Err(SyncError::Api(error)));
        assert_eq!(pages(&app.fake), [(1, 4, 0), (1, 2, 0)]);
        assert_eq!(app.since().await?, Some(FIRST));
    }
    Ok(())
}

#[tokio::test]
async fn any_other_error_ends_the_cycle_at_once() -> TestResult {
    let errors = [
        ApiError::Unauthorized,
        ApiError::Network(RequestFailure::Dns),
        ApiError::RateLimited { retry_after: None },
    ];
    let app = App::new().await?;
    seed(&app.fake);
    for error in errors {
        for endpoint in [
            Endpoint::ListFolders,
            Endpoint::ListTags,
            Endpoint::SyncBookmarks,
        ] {
            app.fake.clear_calls();
            app.fake.fail_next_on(endpoint, error.clone());
            assert_eq!(app.pull().await, Err(SyncError::Api(error.clone())));
            let last = app.fake.calls().last().map(Call::endpoint);
            assert_eq!(last, Some(endpoint));
        }
    }
    let pulled = app.number("SELECT pulled_at FROM sync_state").await?;
    assert_eq!(pulled, None);
    app.pull().await?;
    app.check().await
}

/// Pages shorter than asked for, while the server's own count says that
/// there is more: even as short as what a page repeats.
#[tokio::test]
async fn a_short_page_is_the_last_only_if_the_count_agrees() -> TestResult {
    fn at_most(limit: u16, request: &SyncRequest, all: SyncPage) -> SyncPage {
        let request = SyncRequest {
            limit,
            ..request.clone()
        };
        page(&request, all)
    }
    let short: [Pages; 2] = [
        |request, all| Ok(at_most(3, request, all)),
        |request, all| Ok(at_most(1, request, all)),
    ];
    for pages in short {
        let app = App::new().await?;
        seed(&app.fake);
        let mut server = Server::new(&app);
        server.pages = pages;
        let report = app.pull_from(&server).await?;
        assert_eq!(report.end, Some(End::Whole));
        assert_eq!((report.read, report.total), (9, 9));
        app.check().await?;
    }
    Ok(())
}

/// The count can only ask for more pages, never take one away.
#[tokio::test]
async fn a_count_that_is_too_small_hides_nothing() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    let mut server = Server::new(&app);
    server.pages = |request, all| {
        let mut page = page(request, all);
        page.total = 1;
        Ok(page)
    };
    let report = app.pull_from(&server).await?;
    assert_eq!(report.end, Some(End::Whole));
    assert_eq!((report.read, report.total), (9, 9));
    app.check().await
}

#[tokio::test]
async fn a_cut_answer_is_read_again_by_the_next_cycle() -> TestResult {
    let cut: [Pages; 3] = [
        // Nothing after the first five.
        |request, mut all| {
            all.bookmarks.truncate(5);
            Ok(page(request, all))
        },
        // The same page for ever.
        |request, all| {
            let first = SyncRequest {
                offset: 0,
                ..request.clone()
            };
            Ok(page(&first, all))
        },
        // Nothing at all.
        |request, mut all| {
            all.bookmarks.clear();
            Ok(page(request, all))
        },
    ];
    for (pages, came) in cut.into_iter().zip([5, 4, 0]) {
        let app = App::new().await?;
        seed(&app.fake);
        let mut server = Server::new(&app);
        server.pages = pages;
        let report = app.pull_from(&server).await?;
        assert_eq!(report.end, Some(End::Cut));
        assert_eq!(report.items.added, came);
        assert_eq!(report.total, 9);
        assert_eq!(report.unconfirmed, 0);
        assert_eq!(app.since().await?, Some(FIRST));
        let pulled = app.number("SELECT pulled_at FROM sync_state").await?;
        assert_eq!(pulled, None);

        assert_eq!(app.pull().await?.end, Some(End::Whole));
        app.check().await?;
    }
    Ok(())
}

/// A server that always counts one entry that it does not have.
fn miscounting(app: &App) -> Server<'_> {
    let mut server = Server::new(app);
    server.pages = |request, all| {
        let mut page = page(request, all);
        page.total += 1;
        Ok(page)
    };
    server
}

/// A complete pull at every cycle, for ever, would be the price of a count
/// that is never right.
#[tokio::test]
async fn as_much_missing_twice_is_a_wrong_count() -> TestResult {
    let log = LogCapture::start();
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    let server = miscounting(&app);
    let missing = "SELECT missing FROM sync_state";
    let pulled = "SELECT pulled_at FROM sync_state";

    let report = app.pull_from(&server).await?;
    assert_eq!(report.end, Some(End::Cut));
    assert_eq!((report.read, report.total), (9, 10));
    assert_eq!(app.since().await?, Some(FIRST));
    assert_eq!(app.number(missing).await?, Some(1));
    assert_eq!(report.missing, 1);
    assert_eq!(app.number(pulled).await?, None);
    // It may take days: the library goes on changing.
    drop(app.fake.other_app().delete_bookmark(seeds[0]));
    app.fake
        .add_bookmark(NewBookmark::url("https://example.com/10"));
    let started = app.fake.now();
    let report = app.pull_from(&server).await?;
    assert_eq!(report.end, Some(End::Whole));
    assert_eq!((report.read, report.total), (10, 11));
    assert_eq!(report.missing, 1);
    assert_eq!(app.since().await?, Some(started.as_second() - 300));
    assert_eq!(app.number(missing).await?, None);
    assert_eq!(app.number(pulled).await?, Some(started.as_second()));
    app.check().await?;
    // The log has what happened, in numbers alone.
    for line in [
        "message=Instapaper sent less than it has read=9 total=10\n",
        "message=Instapaper counts more than it has read=10 total=11\n",
    ] {
        assert_eq!(log.text().matches(line).count(), 1, "{}", log.text());
    }

    // The changes since then, the same.
    app.fake.advance(10 * MINUTE);
    assert_eq!(app.pull_from(&server).await?.end, Some(End::Cut));
    assert_eq!(app.since().await?, Some(started.as_second() - 300));
    assert_eq!(app.pull_from(&server).await?.end, Some(End::Whole));
    Ok(())
}

/// Another number, or another `since`: the answer was cut again.
#[tokio::test]
async fn what_was_missing_before_counts_only_for_the_same_pull() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    let mut cut = Server::new(&app);
    cut.pages = |request, mut all| {
        all.bookmarks.truncate(5);
        Ok(page(request, all))
    };
    // Four less, and then two.
    assert_eq!(app.pull_from(&cut).await?.end, Some(End::Cut));
    let server = miscounting(&app);
    assert_eq!(app.pull_from(&server).await?.end, Some(End::Cut));

    // A complete pull asked for, between two cycles or during one.
    app.library
        .call(|connection| account::request_complete_pull(connection))
        .await?;
    let mut asked = miscounting(&app);
    asked.meanwhile = Some((3, Meanwhile::AskForAll));
    assert_eq!(app.pull_from(&asked).await?.end, Some(End::Cut));
    assert_eq!(app.since().await?, None);
    // Nothing is kept for a pull that was never made.
    assert_eq!(app.number("SELECT missing FROM sync_state").await?, None);
    assert_eq!(app.pull_from(&server).await?.end, Some(End::Cut));

    // A whole one.
    app.pull().await?;
    assert_eq!(app.pull_from(&server).await?.end, Some(End::Cut));

    // The time of the cut goes with what was missing, also when the cycle
    // fails before it can say anything.
    app.run("UPDATE sync_state SET since = 3000000000, missing = 2, missing_at = 5")
        .await?;
    app.fake.fail_next_on(
        Endpoint::SyncBookmarks,
        ApiError::Server {
            status: 503,
            retry_after: None,
        },
    );
    assert!(app.pull_from(&server).await.is_err());
    assert_eq!(app.number("SELECT missing FROM sync_state").await?, None);
    assert_eq!(app.number("SELECT missing_at FROM sync_state").await?, None);

    // And the clock put right, which makes the next pull a complete one.
    app.run("UPDATE sync_state SET since = 4000000000").await?;
    assert_eq!(app.pull_from(&server).await?.end, Some(End::Cut));
    assert_eq!(app.since().await?, Some(FIRST));
    assert_eq!(app.pull_from(&server).await?.end, Some(End::Whole));
    app.check().await
}

/// A URL, a title or a name in a line of the log would leave the machine in a
/// report of a bug.
#[tokio::test]
async fn the_log_has_numbers_alone() -> TestResult {
    let log = LogCapture::start();
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    // A save that waits and meets the bookmark of another app: the notice of
    // the end has the ids of two articles.
    app.save(PAGE).await?;
    app.fake.add_bookmark(NewBookmark::url(PAGE));
    change(&app.fake, &seeds);
    for endpoint in [Endpoint::ListFolders, Endpoint::ListTags] {
        app.fake.fail_next_on(endpoint, ApiError::InvalidResponse);
    }
    let report = app.pull().await?;
    assert_eq!(report.notices.len(), 1);
    app.pull_from(&miscounting(&app)).await?;
    app.fake
        .fail_next_on(Endpoint::SyncBookmarks, ApiError::Unauthorized);
    assert!(app.pull().await.is_err());
    account::disconnect(&app.library).await?;
    assert!(app.pull().await.is_err());

    let text = log.text();
    assert!(text.lines().count() >= 5, "{text}");
    for private in [
        "http", "example", "Article", "Second", "Office", "Work", "rust", "Rust", "Ann", "Id(",
        "Merged",
    ] {
        assert!(!text.contains(private), "{private}: {text}");
    }
    Ok(())
}

/// Nothing new came, but nothing is missing either.
#[tokio::test]
async fn a_server_that_only_repeats_its_one_page_is_read_whole() -> TestResult {
    let app = App::new().await?;
    for number in 0..4 {
        let url = format!("https://example.com/{number}");
        app.fake.add_bookmark(NewBookmark::url(url));
    }
    let mut server = Server::new(&app);
    server.pages = |request, all| {
        let first = SyncRequest {
            offset: 0,
            ..request.clone()
        };
        Ok(page(&first, all))
    };
    let report = app.pull_from(&server).await?;
    assert_eq!(report.end, Some(End::Whole));
    assert_eq!((report.read, report.total), (4, 4));
    app.check().await
}

/// The bookmarks by the time they were saved, and the deleted ids after
/// them: an article deleted between two pages makes room in the first, and
/// the others move up.
#[tokio::test]
async fn a_list_that_shortens_between_two_pages_hides_nothing() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    let mut server = Server::new(&app);
    server.pages = |request, mut all| {
        all.bookmarks
            .sort_by_key(|bookmark| std::cmp::Reverse(bookmark.time));
        Ok(page(request, all))
    };
    app.fake.before_next(Endpoint::SyncBookmarks, |_| {});
    app.fake.before_next(Endpoint::SyncBookmarks, move |other| {
        drop(other.delete_bookmark(seeds[8]));
    });
    app.pull_from(&server).await?;
    app.pull_from(&server).await?;
    assert_eq!(app.fake.unused_steps(), 0);
    app.check().await
}

// --- A cycle that stops ---

/// What stops a cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// A request fails.
    Error,
    /// The future is dropped where it waits, as when the app closes.
    Dropped,
    User(Meanwhile),
}

/// Runs `work` until it has waited more than `waits` times, and drops it
/// there; its answer, if it ends before.
async fn cut_after<T>(waits: usize, work: impl Future<Output = T>) -> Option<T> {
    let mut work = pin!(work);
    let mut waited = 0;
    poll_fn(|context| match work.as_mut().poll(context) {
        Poll::Ready(answer) => Poll::Ready(Some(answer)),
        Poll::Pending if waited == waits => Poll::Ready(None),
        Poll::Pending => {
            waited += 1;
            Poll::Pending
        }
    })
    .await
}

impl Stop {
    /// Pulls, stops the cycle at this step, counted from 0, and says
    /// whether there was one.
    async fn at(self, step: usize, app: &App) -> Result<bool, Box<dyn std::error::Error>> {
        let mut server = Server::new(app);
        match self {
            Self::Error => {
                let error = ApiError::Server {
                    status: 503,
                    retry_after: None,
                };
                let steps = vec![Step::Answer; step];
                app.fake.script(steps);
                app.fake.fail_next(error.clone());
                let pulled = app.pull_from(&server).await;
                app.fake.clear_failures();
                if let Err(failed) = &pulled {
                    assert_eq!(*failed, SyncError::Api(error));
                }
                Ok(pulled.is_err())
            }
            Self::Dropped => {
                let pulled = cut_after(step, app.pull_from(&server)).await;
                // A call to the library already on its way still runs.
                app.number("SELECT 1").await?;
                Ok(pulled.is_none())
            }
            Self::User(meanwhile) => {
                server.meanwhile = Some((step + 1, meanwhile));
                let report = app.pull_from(&server).await?;
                let acted = server.requests.into_inner() > step;
                let end = if acted { End::Stopped } else { End::Whole };
                assert_eq!(report.end, Some(end), "{self:?} at {step}");
                Ok(acted)
            }
        }
    }
}

/// What the cycle that stops has to bring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    /// The whole account, for the first time.
    All,
    /// The changes of the articles, the folders and the tags, which ask for
    /// a complete pull.
    Changes,
    /// Only the changes since the last time.
    Titles,
}

impl News {
    /// Makes them, for two libraries of the same account.
    async fn happen(self, libraries: [&App; 2]) -> TestResult {
        let fake = &libraries[0].fake;
        let seeds = seed(fake);
        if self == Self::All {
            return Ok(());
        }
        for app in libraries {
            app.pull().await?;
        }
        if self == Self::Changes {
            change(fake, &seeds);
            return Ok(());
        }
        let other = fake.other_app();
        for id in seeds {
            let title = format!("Title {id:?}");
            drop(other.update_bookmark(id, &titled(&title)));
        }
        drop(other.delete_bookmark(seeds[2]));
        fake.advance(10 * MINUTE);
        Ok(())
    }
}

fn titled(title: &str) -> UpdateRequest {
    UpdateRequest {
        title: Some(title.to_owned()),
        ..UpdateRequest::default()
    }
}

/// The next cycle ends as one that never stopped, wherever this one did.
#[tokio::test]
async fn a_cycle_that_stops_anywhere_is_made_good_by_the_next() -> TestResult {
    let stops = [
        Stop::Error,
        Stop::Dropped,
        Stop::User(Meanwhile::TurnOff),
        Stop::User(Meanwhile::Disconnect),
    ];
    for stop in stops {
        for news in [News::All, News::Changes, News::Titles] {
            let mut step = 0;
            loop {
                let app = App::new().await?;
                let whole = App::of(&app.fake).await?;
                news.happen([&app, &whole]).await?;
                app.fake.clear_calls();
                if !stop.at(step, &app).await? {
                    let complete = pages(&app.fake)[0].0 == FIRST;
                    assert_eq!(complete, news != News::Titles);
                    break;
                }
                let at = format!("{news:?}, {stop:?} at {step}");
                app.fake.advance(MINUTE);
                // Back on, or connected again.
                app.connect().await?;
                let report = app.pull().await?;
                whole.pull().await?;

                assert_eq!(report.end, Some(End::Whole), "{at}");
                assert_eq!(app.everything().await?, account(&app.fake), "{at}");
                whole.check().await?;
                assert_eq!(app.since().await?, whole.since().await?, "{at}");
                assert!(!app.pull().await?.changed_the_library(), "{at}");
                step += 1;
            }
            // The two lists, and three pages or more.
            assert!(step >= 5, "{news:?}, {stop:?}: {step} steps");
        }
    }
    Ok(())
}

/// The articles of the old account never reach the library of the new one,
/// nor does its `since`.
#[tokio::test]
async fn another_account_gets_nothing_of_the_one_before() -> TestResult {
    let mut step = 0;
    loop {
        let app = App::new().await?;
        let seeds = seed(&app.fake);
        app.pull().await?;
        change(&app.fake, &seeds);
        app.run("UPDATE sync_state SET since = NULL").await?;
        if !Stop::User(Meanwhile::Replace).at(step, &app).await? {
            break;
        }
        assert_eq!(app.everything().await?, Vec::<String>::new(), "{step}");
        assert_eq!(app.since().await?, None, "{step}");
        step += 1;
    }
    assert!(step >= 5);
    Ok(())
}

/// Asked for during a cycle, which may have read the page already: the next
/// one is complete, whether this one was or not.
#[tokio::test]
async fn a_complete_pull_asked_for_during_a_cycle_is_the_next() -> TestResult {
    for complete in [true, false] {
        for request in 1..=3 {
            let app = App::new().await?;
            seed(&app.fake);
            if !complete {
                app.pull().await?;
            }
            let mut server = Server::new(&app);
            server.meanwhile = Some((request, Meanwhile::AskForAll));
            let report = app.pull_from(&server).await?;
            assert_eq!(report.end, Some(End::Whole));
            // Before the lists are stored, this very cycle answers it.
            let next = request == 3;
            assert_eq!(app.since().await?.is_none(), next, "{request} {complete}");
            app.fake.clear_calls();
            app.pull().await?;
            assert_eq!(pages(&app.fake)[0].0 == FIRST, next);
        }
    }
    Ok(())
}

#[tokio::test]
async fn without_an_account_or_with_the_switch_off_nothing_is_asked() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    account::set_sync(&app.library, false).await?;
    let stopped = Report {
        end: Some(End::Stopped),
        ..Report::default()
    };
    assert_eq!(app.pull().await?, stopped);

    account::set_sync(&app.library, true).await?;
    let other = UserId(43);
    let fake = app.fake.clone();
    let now = move || fake.now();
    let report = pull_in_pages(&app.library, &app.fake, other, now, |_| {}, SMALL).await?;
    assert_eq!(report, stopped);

    account::disconnect(&app.library).await?;
    assert_eq!(app.pull().await, Err(SyncError::NotConnected));
    assert_eq!(app.fake.calls(), []);
    assert_eq!(app.everything().await?, Vec::<String>::new());
    Ok(())
}

/// What a transaction could not store is not there by half, and the next
/// cycle brings it.
#[tokio::test]
async fn a_library_that_fails_keeps_whole_transactions() -> TestResult {
    let app = App::new().await?;
    seed(&app.fake);
    app.run(
        "CREATE TRIGGER full BEFORE INSERT ON items WHEN NEW.title = 'Article 4'
         BEGIN SELECT RAISE(FAIL, 'full'); END",
    )
    .await?;
    let failed = app.pull().await;
    assert!(matches!(failed, Err(SyncError::Library(_))), "{failed:?}");
    // Nine, eight and seven; then six, on the same page; and five, seen
    // again, with four and three after it.
    assert_eq!(app.number("SELECT count(*) FROM items").await?, Some(4));
    app.run("DROP TRIGGER full").await?;
    app.pull().await?;
    app.check().await
}

/// Each call tells what the library already has, and the last one what the
/// report of the end says.
#[tokio::test]
async fn the_progress_follows_each_transaction() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    let told = || async {
        let mut told = Vec::new();
        let fake = app.fake.clone();
        let account = fake.user().id;
        let progress = |report: &Report| told.push(report.clone());
        let now = move || fake.now();
        let report = pull_in_pages(&app.library, &app.fake, account, now, progress, SMALL).await?;
        let last = told.last().ok_or("nothing told")?;
        assert_eq!((last.items, last.total), (report.items, report.total));
        assert!(told.iter().all(|report| report.end.is_none()));
        Ok::<_, Box<dyn std::error::Error>>(told)
    };

    let so_far = told().await?;
    assert_eq!(so_far[0].folders.added, 2);
    let so_far: Vec<_> = so_far
        .iter()
        .map(|report| (report.items.added, report.read))
        .collect();
    assert_eq!(so_far, [(0, 0), (3, 4), (4, 4), (6, 7), (7, 7), (9, 9)]);

    for seed in &seeds[..4] {
        drop(app.fake.other_app().delete_bookmark(*seed));
    }
    let so_far: Vec<_> = told()
        .await?
        .iter()
        .map(|report| (report.items.removed, report.read))
        .collect();
    assert_eq!(so_far, [(0, 0), (3, 4), (4, 4), (4, 4)]);
    Ok(())
}

#[test]
fn the_future_can_go_to_another_thread() {
    fn sends(_: impl Send) {}
    async fn cycle(library: Library, fake: FakeInstapaper) -> Result<Report, SyncError> {
        let clock = fake.clone();
        pull(&library, &fake, UserId(42), move || clock.now(), |_| {}).await
    }
    fn check(library: Library, fake: FakeInstapaper) {
        sends(cycle(library, fake));
    }
    let _ = check;
}

// --- Many cycles, with changes on both sides ---

/// Numbers that look random, the same ones for the same start.
#[derive(Debug, Clone)]
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        // The high bits are the better ones.
        usize::try_from(self.0 >> 33).unwrap_or_default() % sides
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> Option<T> {
        (!from.is_empty()).then(|| from[self.roll(from.len())])
    }
}

/// Another app changes something of the account, and time goes by.
fn elsewhere(fake: &FakeInstapaper, dice: &mut Dice, turn: usize) {
    const NAMES: [&str; 4] = ["Work", "work", "Home", "Later"];
    let app = fake.other_app();
    let bookmarks: Vec<_> = fake.bookmarks().iter().map(|one| one.id).collect();
    let folders: Vec<_> = fake.folders().iter().map(|one| one.id).collect();
    let tags: Vec<_> = fake.tags().iter().map(|one| one.id).collect();
    let name = NAMES[dice.roll(NAMES.len())];
    let what = dice.roll(14);
    match (
        what,
        dice.pick(&bookmarks),
        dice.pick(&folders),
        dice.pick(&tags),
    ) {
        (2, Some(id), ..) => drop(app.delete_bookmark(id)),
        (3, Some(id), ..) => drop(app.move_bookmark(id, MoveTarget::Archive)),
        (4, Some(id), ..) => drop(app.move_bookmark(id, MoveTarget::Home)),
        (5, Some(id), Some(folder), _) => {
            drop(app.move_bookmark(id, MoveTarget::Folder(folder)));
        }
        (6, Some(id), ..) => drop(app.like_bookmark(id)),
        (7, Some(id), ..) => drop(app.unlike_bookmark(id)),
        (8, Some(id), ..) => {
            let add_tags = vec![TagRef::Name(name.to_owned())];
            let request = TagsRequest {
                add_tags,
                ..TagsRequest::default()
            };
            drop(app.tag_bookmark(id, &request));
        }
        (9, _, _, Some(tag)) => drop(fake.remove_tag(tag)),
        (10, _, _, Some(tag)) => drop(app.rename_tag(tag, name)),
        (11, _, Some(folder), _) => drop(app.delete_folder(folder)),
        (12, _, Some(folder), _) => drop(fake.rename_folder(folder, name)),
        (13, Some(id), ..) => drop(app.update_bookmark(id, &titled(&format!("{turn}")))),
        _ => {
            let seed = NewBookmark::url(format!("https://example.com/{turn}"));
            fake.add_bookmark(match dice.roll(3) {
                0 => seed.in_folder(name),
                1 => seed.tagged(name),
                _ => seed,
            });
        }
    }
    fake.advance(MINUTE * u32::try_from(dice.roll(4)).unwrap_or_default());
}

/// The user changes something here, and it waits in the outbox, as TAR-058
/// will have it: the last action on a field is the one that stays.
async fn here(app: &App, dice: &mut Dice) -> TestResult {
    let (what, which) = (dice.roll(4), dice.roll(1000));
    app.library
        .call(move |connection| {
            let transaction = connection.transaction()?;
            let items: Vec<(ItemId, BookmarkId)> = transaction
                .prepare("SELECT id, remote_id FROM items ORDER BY remote_id")?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let Some(&(item, bookmark)) = items.get(which % items.len().max(1)) else {
                return Ok(());
            };
            let before = items::get(&transaction, item)?;
            let action = match what {
                0 | 1 => {
                    let liked = !before.liked;
                    items::set_liked(&transaction, item, liked)?;
                    Action::Like { item, liked }
                }
                2 => {
                    let archived = !before.archived;
                    items::set_archived(&transaction, item, archived)?;
                    let to = if archived {
                        Destination::Archive
                    } else {
                        Destination::Inbox
                    };
                    Action::Move { item, to }
                }
                _ => {
                    items::delete(&transaction, item)?;
                    Action::Delete { item, url: None }
                }
            };
            let (name, data) = action.encode()?;
            transaction.execute(
                "DELETE FROM outbox WHERE remote_id = ?1 AND (action = ?2 OR ?2 = 'delete')",
                params![bookmark, name],
            )?;
            transaction.execute(
                "INSERT INTO outbox (item_id, remote_id, action, data, created_at)
                 VALUES ((SELECT id FROM items WHERE id = ?1), ?2, ?3, ?4, 0)",
                params![item, bookmark, name, data],
            )?;
            Ok(transaction.commit()?)
        })
        .await?;
    Ok(())
}

/// What waits, oldest first: the bookmark and the action.
async fn queued(app: &App) -> Result<Vec<(BookmarkId, Action)>, LibraryError> {
    app.library
        .call(|connection| {
            let rows: Vec<(BookmarkId, String, String)> = connection
                .prepare("SELECT remote_id, action, data FROM outbox ORDER BY id")?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            rows.into_iter()
                .map(|(id, action, data)| Ok((id, Action::decode(&action, &data)?)))
                .collect()
        })
        .await
}

/// Sends what waits. An action that Instapaper refuses, as the bookmark is
/// gone, leaves with a complete pull.
async fn send(app: &App) -> TestResult {
    let other = app.fake.other_app();
    for (id, action) in queued(app).await? {
        let sent = match action {
            Action::Like { liked: true, .. } => other.like_bookmark(id).await.err(),
            Action::Like { .. } => other.unlike_bookmark(id).await.err(),
            Action::Move { to, .. } => {
                let to = match to {
                    Destination::Archive => MoveTarget::Archive,
                    _ => MoveTarget::Home,
                };
                other.move_bookmark(id, to).await.err()
            }
            _ => other.delete_bookmark(id).await.err(),
        };
        if sent.is_some() {
            app.run("UPDATE sync_state SET since = NULL").await?;
        }
    }
    app.run("DELETE FROM outbox").await?;
    Ok(())
}

/// Changes there and here, cycles that stop anywhere and cycles that do
/// not: what waits is never undone, and in the end the library is the
/// account.
#[tokio::test]
async fn the_library_follows_the_account_through_anything() -> TestResult {
    for start in 0..WALKS {
        let mut dice = Dice(start);
        let app = App::new().await?;
        if dice.roll(2) == 0 {
            app.fake.set_since(Since::Inclusive);
        }
        seed(&app.fake);
        for turn in 0..20 {
            let at = format!("walk {start}, turn {turn}");
            for _ in 0..dice.roll(4) {
                elsewhere(&app.fake, &mut dice, 100 + turn);
            }
            if dice.roll(2) == 0 {
                here(&app, &mut dice).await?;
            }
            if dice.roll(3) == 0 {
                send(&app).await?;
            }
            let stop = match dice.roll(6) {
                0 => Some(Stop::Error),
                1 => Some(Stop::Dropped),
                2 => Some(Stop::User(Meanwhile::Disconnect)),
                _ => None,
            };
            if let Some(stop) = stop {
                stop.at(dice.roll(12), &app).await?;
                app.connect().await?;
            } else {
                let report = app.pull().await?;
                assert_eq!(report.end, Some(End::Whole), "{at}");
            }
            for (id, action) in queued(&app).await? {
                match action {
                    Action::Like { liked, .. } if app.has(id).await? => {
                        assert_eq!(app.item(id).await?.liked, liked, "{at}");
                    }
                    Action::Move { to, .. } if app.has(id).await? => {
                        let archived = to == Destination::Archive;
                        assert_eq!(app.item(id).await?.archived, archived, "{at}");
                    }
                    Action::Delete { .. } => assert!(!app.has(id).await?, "{at}"),
                    _ => {}
                }
            }
        }
        send(&app).await?;
        app.pull().await?;
        assert_eq!(app.everything().await?, account(&app.fake), "walk {start}");
    }
    Ok(())
}

// --- The push and the pull, together ---

/// How many histories [`the_push_and_the_pull_end_with_the_library_as_the_account`]
/// takes in the suite.
const HISTORIES: u64 = 30;

/// The next requests fail, or their answers are lost.
fn trouble(app: &App, dice: &mut Dice) {
    let mut steps = Vec::new();
    for _ in 0..=dice.roll(4) {
        let error = match dice.roll(5) {
            0 => ApiError::RateLimited { retry_after: None },
            1 => ApiError::Network(RequestFailure::Dns),
            2 => ApiError::Network(RequestFailure::Timeout),
            3 => ApiError::InvalidResponse,
            _ => ApiError::Server {
                status: 503,
                retry_after: None,
            },
        };
        let arrives = !matches!(
            error,
            ApiError::RateLimited { .. } | ApiError::Network(RequestFailure::Dns)
        );
        steps.push(match dice.roll(3) {
            0 => Step::Answer,
            1 if arrives => Step::LoseAnswer(error),
            // Only a 2xx can be unreadable.
            _ if error == ApiError::InvalidResponse => Step::LoseAnswer(error),
            _ => Step::Fail(error),
        });
    }
    app.fake.script(steps);
}

/// What the user has chosen to do, with what the dice picked for it.
struct Wish {
    what: usize,
    number: usize,
    item: Option<ItemId>,
    folder: Option<local::FolderId>,
    name: &'static str,
    title: &'static str,
    url: String,
}

impl Wish {
    /// Does it with the actions of the outbox. What can be undone is returned.
    fn come_true(self, t: &Transaction<'_>, now: Timestamp) -> Result<Option<Undo>, LibraryError> {
        let Self {
            what,
            number,
            item,
            folder,
            name,
            title,
            url,
        } = self;
        let mut undo = None;
        match (what, item) {
            (0 | 1, _) => {
                let mut new = NewItem::new(Origin::Url, Residence::Local, now);
                new.url = Some(url);
                if let outbox::Saved::New { undo: save, .. } =
                    outbox::save(t, &new, false, now, None)?
                {
                    undo = Some(Undo::Save(save));
                }
            }
            (2, Some(item)) => {
                let liked = !items::get(t, item)?.liked;
                outbox::like(t, item, liked, now)?;
            }
            (3, Some(item)) => {
                let to = match (number % 3, folder) {
                    (0, _) => Destination::Inbox,
                    (1, Some(folder)) => Destination::Folder(folder),
                    _ => Destination::Archive,
                };
                outbox::move_item(t, item, to, now)?;
            }
            (4, Some(item)) => {
                let percentage = f64::from(u8::try_from(1 + number).unwrap_or(1)) / 10.0;
                let progress = Progress {
                    percentage,
                    timestamp: now,
                };
                outbox::record_progress(t, item, progress, now)?;
            }
            (5, Some(item)) => {
                let tag = match tags::find_by_name(t, name)? {
                    Some(tag) => tag.id,
                    None => outbox::create_tag(t, name, now)?,
                };
                outbox::add_tag(t, item, tag, now)?;
            }
            (6, Some(item)) => {
                if let Some(tag) = tags::of_item(t, item)?.first() {
                    outbox::remove_tag(t, item, tag.id, now)?;
                }
            }
            (7, Some(item)) => {
                undo = Some(Undo::Delete(outbox::delete(t, item, now, None)?));
            }
            (8, _) => {
                outbox::create_folder(t, title, now)?;
            }
            (9, _) => {
                if let Some(folder) = folder {
                    let deleted = outbox::delete_folder(t, folder, now, None)?;
                    undo = Some(Undo::Folder(deleted));
                }
            }
            (10, _) => {
                let mut order: Vec<_> = folders::list(t)?.iter().map(|one| one.id).collect();
                order.reverse();
                outbox::reorder_folders(t, &order, now)?;
            }
            (11, _) => {
                if let Some(tag) = tags::find_by_name(t, name)? {
                    outbox::rename_tag(t, tag.id, title, now)?;
                }
            }
            _ => {}
        }
        Ok(undo)
    }
}

/// The user does one thing, with the actions of the outbox. What can be undone
/// is kept in `undos`.
async fn user(
    app: &App,
    dice: &mut Dice,
    log: &mut Vec<String>,
    undos: &mut Vec<Undo>,
) -> TestResult {
    const TAGS: [&str; 3] = ["rust", "Rust", "gtk"];
    const FOLDERS: [&str; 3] = ["Work", "Home", "Later"];
    let (items, folders) = app
        .library
        .call(|connection| {
            let ids: Vec<ItemId> = connection
                .prepare("SELECT id FROM items ORDER BY id")?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let folders = folders::list(connection)?;
            Ok((
                ids,
                folders
                    .into_iter()
                    .map(|folder| folder.id)
                    .collect::<Vec<_>>(),
            ))
        })
        .await?;
    let item = dice.pick(&items);
    let folder = dice.pick(&folders);
    let name = TAGS[dice.roll(TAGS.len())];
    let title = FOLDERS[dice.roll(FOLDERS.len())];
    let url = format!("https://example.com/{}", 100 + dice.roll(20));
    let (what, number) = (dice.roll(14), dice.roll(9));
    log.push(format!(
        "user {what} {item:?} {folder:?} {name} {title} {url}"
    ));
    let undo = (what == 12 && !undos.is_empty()).then(|| undos.remove(dice.roll(undos.len())));
    let wish = Wish {
        what,
        number,
        item,
        folder,
        name,
        title,
        url,
    };
    let done = app
        .act(move |t, now| {
            if let Some(undo) = undo {
                undo.apply(t, now)?;
                return Ok(None);
            }
            wish.come_true(t, now)
        })
        .await;
    match done {
        Ok(undo) => undos.extend(undo),
        // A name that is taken, or a folder that Lectern keeps to itself.
        Err(LibraryError::Duplicate | LibraryError::LocalFolder) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// One history of the user, other apps, failures and cycles, with the real
/// push and the real pull. In the end nothing waits, and the library is what
/// Instapaper has.
async fn history(start: u64, turns: u32) -> Result<(), String> {
    let mut log = Vec::new();
    let mut dice = Dice(start.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let result = live(&mut dice, turns, &mut log).await;
    result.map_err(|error| format!("history {start}: {error}\n{}", log.join("\n")))
}

/// A list that comes wrong, as a server that has a bad moment gives it.
#[allow(clippy::unnecessary_wraps)]
fn empty_list<T>(_: Vec<T>) -> Result<Vec<T>, ApiError> {
    Ok(Vec::new())
}

/// A list that comes with its last entry less.
#[allow(clippy::unnecessary_wraps)]
fn list_without_the_last<T>(mut list: Vec<T>) -> Result<Vec<T>, ApiError> {
    list.pop();
    Ok(list)
}

/// One cycle of a history, with what can go wrong around it: a list that comes
/// wrong once, other apps that change the account and the user who undoes
/// something between two requests, a clock that jumps for the cycle, and the
/// future that is dropped. `None` when it was dropped.
async fn cycle_of(
    app: &App,
    dice: &mut Dice,
    undos: &mut Vec<Undo>,
    turn: usize,
    log: &mut Vec<String>,
) -> Option<Result<Report, SyncError>> {
    let mut server = Server::new(app);
    let mut told = vec!["pull".to_owned()];
    let wrong = dice.roll(12);
    match wrong {
        0 => server.folders = empty_list,
        1 => server.folders = list_without_the_last,
        2 => server.tags = empty_list,
        3 => server.tags = list_without_the_last,
        _ => {}
    }
    if wrong < 4 {
        let lists = ["no folders", "a folder less", "no tags", "a tag less"];
        told.push(lists[wrong].to_owned());
    }
    if dice.roll(3) == 0 {
        for _ in 0..=dice.roll(2) {
            let at = 1 + dice.roll(8);
            let seed = dice.roll(1_000_000_007);
            let seed = Dice(u64::try_from(seed).unwrap_or_default());
            told.push(format!("elsewhere at {at}"));
            server.elsewhere.push((at, seed, 100 + turn));
        }
    }
    if dice.roll(3) == 0 && !undos.is_empty() {
        let undo = undos.remove(dice.roll(undos.len()));
        let at = 1 + dice.roll(8);
        told.push(format!("undo at {at}"));
        server.deleting = Some((at, Deleting::Undo(Arc::new(undo))));
    }
    // The clock of the computer is off from the server's by as much as it
    // likes when the server tells its time, which is what the cycle goes by. When
    // it does not, only a clock that is ahead by a few minutes or by far more than
    // the history lasts, and for one cycle: the design loses the changes made
    // meanwhile if it is ahead by more than the skew and the next cycle reads
    // from what it wrote.
    let mut skew: i64 = match dice.roll(10) {
        0 => -60 * i64::try_from(1 + dice.roll(30)).unwrap_or(1),
        1 => -3 * 86_400,
        2 => 60 * i64::try_from(1 + dice.roll(4)).unwrap_or(1),
        3 => 365 * 86_400,
        _ => 0,
    };
    // The server's own clock, which is not the computer's whatever the skew: a
    // `Date` that is right, left out, a proxy's that is a little late or a little
    // early, a cache's that is hours old, or one that is a year ahead, which the
    // next cycle takes for the work of a clock that was wrong and reads
    // everything again. Not one that is hours ahead: no cycle can tell it. It
    // rolls its own dice, so that the histories that the others make stay as
    // they were.
    let mut clocks = Dice(dice.0.rotate_left(17) ^ 0x2545_F491_4F6C_DD1D);
    let now = app.fake.now().as_second();
    let date = match clocks.roll(10) {
        0 => DateHeader::Missing,
        1 => DateHeader::Offset(-60 * i64::try_from(1 + clocks.roll(30)).unwrap_or(1)),
        2 => DateHeader::Offset(60 * i64::try_from(1 + clocks.roll(4)).unwrap_or(1)),
        3 => DateHeader::Offset(365 * 86_400),
        4 => {
            let old = now - 3_600 * i64::try_from(1 + clocks.roll(3)).unwrap_or(1);
            DateHeader::Fixed(Timestamp::from_second(old).unwrap_or(Timestamp::UNIX_EPOCH))
        }
        _ => DateHeader::Server,
    };
    // With a `Date`, the computer's clock may be off by anything, in either
    // direction: minutes, hours, days.
    if date != DateHeader::Missing && clocks.roll(3) == 0 {
        let off = 60 * i64::try_from(10 + clocks.roll(2_870)).unwrap_or(10);
        skew = if clocks.roll(2) == 0 { off } else { -off };
    }
    app.fake.set_date(date);
    if date != DateHeader::Server {
        told.push(format!("date {date:?}"));
    }
    if skew != 0 {
        told.push(format!("clock {skew}"));
    }
    let drop_at = (dice.roll(6) == 0).then(|| dice.roll(14));
    if let Some(waits) = drop_at {
        told.push(format!("dropped after {waits}"));
    }
    log.push(told.join(", "));
    let work = app.pull_skewed(&server, SMALL, skew);
    match drop_at {
        Some(waits) => {
            let pulled = cut_after(waits, work).await;
            // A call to the library already on its way still runs.
            app.number("SELECT 1").await.ok()?;
            pulled
        }
        None => Some(work.await),
    }
}

async fn live(dice: &mut Dice, turns: u32, log: &mut Vec<String>) -> TestResult {
    let app = App::new().await?;
    if dice.roll(2) == 0 {
        app.fake.set_since(Since::Inclusive);
    }
    seed(&app.fake);
    app.pull().await?;
    let mut undos = Vec::new();
    for turn in 0..turns {
        match dice.roll(12) {
            0..=4 => user(&app, dice, log, &mut undos).await?,
            5 => {
                log.push("elsewhere".to_owned());
                elsewhere(&app.fake, dice, 100 + usize::try_from(turn)?);
            }
            6 => {
                log.push("trouble".to_owned());
                trouble(&app, dice);
            }
            7 | 8 => {
                let pushed = app.push().await?;
                log.push(format!("{pushed:?}"));
            }
            9..=11 => {
                let turn = usize::try_from(turn)?;
                let report = cycle_of(&app, dice, &mut undos, turn, log).await;
                log.push(format!(
                    "{:?}",
                    report.as_ref().map(|report| report.as_ref().map(|r| r.end))
                ));
                // The failures that the history scripts are of Instapaper.
                if let Some(Err(error @ (SyncError::Library(_) | SyncError::NotConnected))) = report
                {
                    return Err(error.into());
                }
            }
            _ => {}
        }
        app.fake
            .advance(Duration::from_secs([1, 1, 20, 300, 30_000][dice.roll(5)]));
    }
    app.fake.clear_failures();
    app.fake.set_date(DateHeader::Server);
    log.push("the end".to_owned());
    for _ in 0..40 {
        app.fake.advance(Duration::from_hours(7));
        app.push().await?;
        app.fake.advance(Duration::from_secs(5));
        app.pull().await?;
        if app.number("SELECT count(*) FROM outbox").await? == Some(0)
            && app.since().await?.is_some()
        {
            app.fake.advance(Duration::from_hours(1));
            app.pull().await?;
            // What is left out is what is not of the account, and no pull or
            // push brings or takes away: a tag with no id that no article of
            // the account holds. A tag that Lectern made and the account never
            // got has an article of the account.
            let gap = app.the_tags_that_are_not_of_the_account().await?;
            let mut here = app.everything_with(false).await?;
            here.retain(|line| !gap.contains(line));
            let there = account_with(&app.fake, false);
            if here != there {
                let only = |lines: &[String], others: &[String]| -> Vec<String> {
                    lines
                        .iter()
                        .filter(|line| !others.contains(line))
                        .cloned()
                        .collect()
                };
                return Err(format!(
                    "only in the library\n{:#?}\nonly in the account\n{:#?}",
                    only(&here, &there),
                    only(&there, &here)
                )
                .into());
            }
            return Ok(());
        }
    }
    Err("something is still in the queue".into())
}

async fn histories(starts: std::ops::Range<u64>, turns: u32) -> TestResult {
    let mut failed = Vec::new();
    for start in starts {
        // An assertion of the history is a failure of it too.
        let local = tokio::task::LocalSet::new();
        let one = local.spawn_local(history(start, turns));
        match local.run_until(one).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => failed.push((start, error)),
            Err(error) => failed.push((start, format!("history {start}: {error}"))),
        }
    }
    let shortest = failed.iter().min_by_key(|(_, error)| error.len());
    if let Some((_, error)) = shortest {
        let starts: Vec<u64> = failed.iter().map(|(start, _)| *start).collect();
        // Not as an error, whose text comes out in one line.
        panic!(
            "{} failed, {starts:?}; the shortest:\n{error}",
            failed.len()
        );
    }
    Ok(())
}

/// The histories leave out of the comparison a tag with no id that nothing of
/// the account holds, and only that: one that an article of the account holds
/// is a creation that was lost, and stays in the comparison.
#[tokio::test]
async fn the_histories_hide_only_the_tags_that_are_not_of_the_account() -> TestResult {
    let app = App::new().await?;
    let seeds = seed(&app.fake);
    app.pull().await?;
    let account = app.item(seeds[0]).await?.id;
    let here = app.save("https://example.com/only-here").await?;
    app.run("INSERT INTO tags (name) VALUES ('lost'), ('loose'), ('mine')")
        .await?;
    app.library
        .call(move |connection| {
            for (item, name) in [(account, "lost"), (here, "mine")] {
                connection.execute(
                    "INSERT INTO item_tags SELECT ?1, id FROM tags WHERE name = ?2",
                    params![item, name],
                )?;
            }
            Ok(())
        })
        .await?;

    let hidden = app.the_tags_that_are_not_of_the_account().await?;

    let tag = |name: &str| format!("{:?}", (None::<remote::TagId>, name));
    assert_eq!(hidden, [tag("loose"), tag("mine")]);
    Ok(())
}

/// The user, other apps and the failures of the requests, through the push of
/// the outbox and the pull of this module.
#[tokio::test]
async fn the_push_and_the_pull_end_with_the_library_as_the_account() -> TestResult {
    histories(0..HISTORIES, 40).await
}

/// `make test TEST_ARGS='-p lectern-core --lib sync::pull::tests::many_histories -- --ignored'`
#[tokio::test]
#[ignore = "takes minutes"]
async fn many_histories() -> TestResult {
    histories(1_000..3_000, 60).await
}
