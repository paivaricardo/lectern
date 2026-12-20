// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tests of the outbox, on the fake Instapaper and a library in memory:
//! here, what they share.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::sync::Mutex;
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction};

use super::*;
use crate::instapaper::fake::{Call, Endpoint, FakeInstapaper, HeldAnswer, NewBookmark};
use crate::instapaper::types::{BookmarkId, SyncRequest, User, UserId};
use crate::instapaper::BookmarksApi;
use crate::library::connection::Library;
use crate::library::types::{Item, Origin};
use crate::secrets::{MemorySecretStore, Secret};
use crate::sync::account::Outcome;

mod actions;
mod answers;
mod corners;
mod failures;
mod histories;
mod losses;
mod pace;
mod stops;
mod traces;
mod undo;
mod week;

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const PAGE: &str = "https://example.org/a-page";

/// Waits until the call that a test holds comes, for as long as the push is on
/// its way. The fake keeps its end of the hold until a call takes it, so a call
/// that never comes (the push ended, or sent another request) would leave the
/// test waiting for ever: it fails with the reason instead.
async fn arrived(held: &mut HeldAnswer) {
    let wait = Duration::from_secs(30);
    let came = tokio::time::timeout(wait, held.arrived()).await.is_ok();
    assert!(
        came,
        "no call came to the endpoint that the test holds in {wait:?}: the push ended, or sent a request other than the one expected"
    );
}

/// A row of the queue, but for what it asks.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    action: String,
    attempts: u32,
    not_before: Option<i64>,
    sent_at: Option<i64>,
}

/// A library with the account of the fake connected, the switch on and one
/// pull done.
struct App {
    library: Library,
    server: FakeInstapaper,
    notices: Mutex<Vec<Notice>>,
}

impl App {
    async fn new() -> TestResult<Self> {
        let app = Self {
            library: Library::open_in_memory().await?,
            server: FakeInstapaper::new(),
            notices: Mutex::default(),
        };
        app.connect().await?;
        app.pull().await?;
        app.advance(60);
        Ok(app)
    }

    /// The same, with a bookmark of this page in To Read.
    async fn with_page() -> TestResult<(Self, ItemId)> {
        let app = Self::new().await?;
        app.server.add_bookmark(NewBookmark::url(PAGE));
        app.pull().await?;
        app.advance(60);
        let item = app.item_of(PAGE).await?;
        Ok((app, item))
    }

    async fn connect(&self) -> TestResult {
        let secrets = MemorySecretStore::default();
        let token = Secret::new(FakeInstapaper::TOKEN);
        account::connect(&self.library, &secrets, &self.server.connector(), token).await?;
        self.server.clear_calls();
        Ok(())
    }

    /// When the library was last known to hold all that the account has.
    async fn known_at(&self) -> TestResult<Option<i64>> {
        Ok(self
            .act(|t, _| Ok(t.query_row("SELECT known_at FROM sync_state", [], |row| row.get(0))?))
            .await?)
    }

    fn advance(&self, seconds: u64) {
        self.server.advance(Duration::from_secs(seconds));
    }

    fn now(&self) -> Timestamp {
        self.server.now()
    }

    /// Does something in the library, in one transaction, as the facade does.
    async fn act<T, F>(&self, change: F) -> Result<T, LibraryError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Transaction<'_>, Timestamp) -> Result<T, LibraryError> + Send + 'static,
    {
        let now = self.now();
        self.library
            .call(move |connection| {
                let mut transaction = connection.transaction()?;
                let done = change(&mut transaction, now)?;
                transaction.commit()?;
                Ok(done)
            })
            .await
    }

    async fn sql(&self, sql: &'static str) -> TestResult {
        self.act(move |t, _| Ok(t.execute_batch(sql)?)).await?;
        Ok(())
    }

    async fn push(&self) -> TestResult<Pushed> {
        let account = self.server.user().id;
        Ok(push(
            &self.library,
            &self.server,
            account,
            || self.now(),
            |notice| self.notices.lock().unwrap().push(notice),
        )
        .await?)
    }

    /// A push that reaches the end of the queue.
    async fn push_all(&self) -> TestResult<u64> {
        let pushed = self.push().await?;
        assert_eq!(pushed.stopped, None);
        Ok(pushed.sent)
    }

    /// A push that is dropped while the answer of the next call to `endpoint`
    /// is on its way, as when the app closes. Says whether it got there.
    async fn cut_push(&self, endpoint: Endpoint) -> TestResult<bool> {
        let mut held = self.server.hold_next(endpoint);
        tokio::select! {
            biased;
            () = held.arrived() => Ok(true),
            pushed = self.push() => {
                pushed?;
                Ok(false)
            }
        }
    }

    /// Connects another account, with the user's OK.
    async fn change_account(&self) -> TestResult<FakeInstapaper> {
        let token = Secret::new("another-token");
        let user = User {
            id: UserId(self.server.user().id.0 + 1),
            username: "another".to_owned(),
            premium: false,
        };
        let other = self.server.add_account(user, token.clone());
        let secrets = MemorySecretStore::default();
        let connector = self.server.connector();
        match account::connect(&self.library, &secrets, &connector, token).await? {
            Outcome::Connected(_) => {}
            Outcome::OtherAccount(question) => {
                account::replace_account(&self.library, &secrets, &connector, &question).await?;
            }
        }
        self.server.clear_calls();
        Ok(other)
    }

    /// The notices since the last time.
    fn notices(&self) -> Vec<Notice> {
        std::mem::take(&mut *self.notices.lock().unwrap())
    }

    /// The calls since the last time.
    fn calls(&self) -> Vec<Call> {
        let calls = self.server.calls();
        self.server.clear_calls();
        calls
    }

    fn endpoints(&self) -> Vec<Endpoint> {
        self.calls().iter().map(Call::endpoint).collect()
    }

    /// Saves a page as the facade does, with an undo of ten seconds or none.
    async fn save(&self, url: &str) -> TestResult<(ItemId, Unsave)> {
        self.save_held(url, None).await
    }

    async fn save_held(&self, url: &str, held: Option<i64>) -> TestResult<(ItemId, Unsave)> {
        let saved = self
            .try_save(url, held.map(|seconds| seconds + self.now().as_second()))
            .await?;
        match saved {
            Saved::New { item, undo } => Ok((item, undo)),
            Saved::Already { .. } => Err("the page was already there".into()),
        }
    }

    async fn try_save(&self, url: &str, not_before: Option<i64>) -> TestResult<Saved> {
        let mut item = NewItem::new(Origin::Url, Residence::Local, self.now());
        item.url = Some(url.to_owned());
        let not_before = not_before.map(Timestamp::from_second).transpose()?;
        Ok(self
            .act(move |t, now| save(t, &item, false, now, not_before))
            .await?)
    }

    /// Sends a file, which takes a Premium account.
    async fn upload(&self) -> TestResult<(ItemId, Unsave)> {
        self.server.set_user(User {
            premium: true,
            ..self.server.user()
        });
        let item = NewItem::new(Origin::Url, Residence::Local, self.now());
        let file = File {
            name: "notes.md",
            bytes: b"# Notes",
        };
        match self
            .act(move |t, now| upload(t, &item, file, now, None))
            .await?
        {
            Saved::New { item, undo } => Ok((item, undo)),
            Saved::Already { .. } => Err("a file is always new".into()),
        }
    }

    async fn item(&self, id: ItemId) -> Result<Item, LibraryError> {
        self.act(move |t, _| items::get(t, id)).await
    }

    async fn item_of(&self, url: &str) -> TestResult<ItemId> {
        let url = url.to_owned();
        let item = self.act(move |t, _| items::find_by_url(t, &url)).await?;
        Ok(item.ok_or("no item has the URL")?.id)
    }

    /// The items in the library, whatever the list.
    async fn ids(&self) -> TestResult<Vec<ItemId>> {
        Ok(self
            .act(|t, _| {
                let mut ids = t.prepare("SELECT id FROM items ORDER BY id")?;
                let ids = ids.query_map([], |row| row.get(0))?;
                Ok(ids.collect::<rusqlite::Result<_>>()?)
            })
            .await?)
    }

    async fn count(&self) -> TestResult<usize> {
        Ok(self.ids().await?.len())
    }

    async fn tags_of(&self, id: ItemId) -> TestResult<Vec<String>> {
        let tags = self.act(move |t, _| tags::of_item(t, id)).await?;
        Ok(tags.into_iter().map(|tag| tag.name).collect())
    }

    /// The names of the actions in the queue, in order.
    async fn queue(&self) -> TestResult<Vec<String>> {
        Ok(self
            .act(|t, _| {
                let mut rows = t.prepare("SELECT action FROM outbox ORDER BY id")?;
                let rows = rows.query_map([], |row| row.get(0))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .await?)
    }

    /// What the queue says of each row: its action, its attempts, when it may
    /// go and when it was sent without an answer.
    async fn rows(&self) -> TestResult<Vec<Row>> {
        Ok(self
            .act(|t, _| {
                let mut rows = t.prepare(
                    "SELECT action, attempts, not_before, sent_at FROM outbox ORDER BY id",
                )?;
                let rows = rows.query_map([], |row| {
                    Ok(Row {
                        action: row.get(0)?,
                        attempts: row.get(1)?,
                        not_before: row.get(2)?,
                        sent_at: row.get(3)?,
                    })
                })?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .await?)
    }

    async fn actions(&self) -> TestResult<Vec<Action>> {
        Ok(self
            .act(|t, _| {
                let mut rows = t.prepare("SELECT action, data FROM outbox ORDER BY id")?;
                let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                rows.map(|row| {
                    let (action, data): (String, String) = row?;
                    Action::decode(&action, &data)
                })
                .collect()
            })
            .await?)
    }

    /// The one bookmark of this page on Instapaper.
    fn bookmark(&self, url: &str) -> Option<remote::Bookmark> {
        let mut bookmarks = self.server.bookmarks();
        bookmarks.retain(|bookmark| bookmark.url.as_deref() == Some(url));
        assert!(bookmarks.len() < 2, "{url} is there twice");
        bookmarks.pop()
    }

    /// Whether the next pull is a complete one.
    async fn pulls_all(&self) -> TestResult<bool> {
        let since: Option<i64> = self
            .act(|t, _| Ok(t.query_row("SELECT since FROM sync_state", [], |row| row.get(0))?))
            .await?;
        Ok(since.is_none())
    }

    // --- The pull ------------------------------------------------------------

    /// A pull by the rules of the docs: what a row in the queue changes stays
    /// as it is here, and a bookmark with a delete in the queue is passed over.
    async fn pull(&self) -> TestResult<Vec<Notice>> {
        self.pull_with(true).await
    }

    /// A pull that does not meet the saves: the rule of the pull that is not a
    /// whole one, whose transaction does not call [`after_pull`].
    async fn pull_without_meeting(&self) -> TestResult<Vec<Notice>> {
        self.pull_with(false).await
    }

    async fn pull_with(&self, meets: bool) -> TestResult<Vec<Notice>> {
        let started = self.now().as_second() - 300;
        let folders = self.server.folders();
        let tags = self.server.tags();
        let since = self
            .act(move |t, _| mirror_lists(t, &folders, &tags))
            .await?;
        let request = SyncRequest {
            since: Timestamp::from_second(since.unwrap_or(1).max(1))?,
            limit: 500,
            offset: 0,
        };
        let page = self.server.other_app().sync_bookmarks(&request).await?;
        assert!(page.total < 500, "the pull of the tests reads one page");
        let notices = self
            .act(move |t, now| {
                for bookmark in &page.bookmarks {
                    take_bookmark(t, bookmark)?;
                }
                for id in page.deleted_ids {
                    if let Some(item) = items::find_by_remote_id(t, id)? {
                        items::delete(t, item.id)?;
                    }
                }
                t.execute(
                    "UPDATE sync_state SET since = ?1, pulled_at = ?2, known_at = ?2",
                    [started, now.as_second()],
                )?;
                if meets {
                    after_pull(t)
                } else {
                    Ok(Vec::new())
                }
            })
            .await?;
        Ok(notices)
    }

    /// Pushes and pulls until nothing is left to do, then checks that the
    /// library and Instapaper say the same.
    async fn sync(&self) -> TestResult {
        for _ in 0..40 {
            self.advance(7 * 3600);
            self.push().await?;
            self.advance(5);
            self.pull().await?;
            if self.queue().await?.is_empty() && !self.pulls_all().await? {
                return self.assert_same().await;
            }
        }
        Err(format!("still in the queue: {:?}", self.actions().await?).into())
    }

    /// The library, but for what is only in it, is what Instapaper has.
    async fn assert_same(&self) -> TestResult {
        let here = self
            .act(|t, _| {
                let ids: Vec<ItemId> = t
                    .prepare("SELECT id FROM items WHERE residence = 'instapaper'")?
                    .query_map([], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                let mut here = BTreeMap::new();
                for id in ids {
                    let item = items::get(t, id)?;
                    let folder = item
                        .folder_id
                        .map(|folder| folders::get(t, folder))
                        .transpose()?
                        .map(|folder| folder.title);
                    let names: BTreeSet<String> = tags::of_item(t, id)?
                        .into_iter()
                        .map(|tag| tag.name)
                        .collect();
                    let progress = item.progress.map_or(0.0, |progress| progress.percentage);
                    let state = format!(
                        "archived {} folder {folder:?} liked {} progress {progress} tags {names:?}",
                        item.archived, item.liked,
                    );
                    here.insert(item.remote_id, state);
                }
                Ok(here)
            })
            .await?;
        let folders = self.server.folders();
        let there: BTreeMap<Option<BookmarkId>, String> = self
            .server
            .bookmarks()
            .into_iter()
            .map(|bookmark| {
                let title = |id| {
                    let folder = folders.iter().find(|folder| folder.id == id);
                    folder.map(|folder| folder.title.clone())
                };
                let folder = bookmark.folder_id.and_then(title);
                let names: BTreeSet<String> =
                    bookmark.tags.into_iter().map(|tag| tag.name).collect();
                let state = format!(
                    "archived {} folder {folder:?} liked {} progress {} tags {names:?}",
                    bookmark.archived, bookmark.liked, bookmark.progress.percentage,
                );
                (Some(bookmark.id), state)
            })
            .collect();
        assert_eq!(here, there, "the articles here, and on Instapaper");

        let mine = self
            .act(|t, _| {
                let mut folders = folders::list(t)?;
                folders.retain(|folder| folder.residence == Residence::Instapaper);
                Ok(folders
                    .into_iter()
                    .map(|folder| folder.title)
                    .collect::<Vec<_>>())
            })
            .await?;
        let theirs: Vec<String> = folders.into_iter().map(|folder| folder.title).collect();
        assert_eq!(mine, theirs, "the folders here, and on Instapaper");
        Ok(())
    }
}

/// Everything that a push writes.
fn library_dump(t: &Connection) -> Result<Vec<String>, LibraryError> {
    let mut dump = Vec::new();
    for table in [
        "items",
        "folders",
        "tags",
        "item_tags",
        "outbox",
        "sync_state",
    ] {
        let mut rows = t.prepare(&format!("SELECT * FROM {table}"))?;
        let columns = rows.column_count();
        let rows = rows.query_map([], |row| {
            let values = (0..columns).map(|column| row.get::<_, rusqlite::types::Value>(column));
            Ok(format!(
                "{table} {:?}",
                values.collect::<rusqlite::Result<Vec<_>>>()?
            ))
        })?;
        dump.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    Ok(dump)
}

/// The folders and the tags of the account, but for what waits in the queue.
/// Answers `since`.
fn mirror_lists(
    t: &Transaction<'_>,
    folders: &[remote::Folder],
    tags: &[remote::Tag],
) -> Result<Option<i64>, LibraryError> {
    let mut deleted = Vec::new();
    let mut renamed = BTreeMap::new();
    let mut reordered = false;
    let mut tagged = BTreeSet::new();
    for row in waiting(t)? {
        match row {
            (_, action @ Action::DeleteFolder { .. }) => deleted.push(action),
            (_, Action::ReorderFolders {}) => reordered = true,
            (_, Action::RenameTag { tag }) => {
                if let Ok(known) = tags::get(t, tag.id) {
                    renamed.insert(known.remote_id, known.name);
                }
            }
            (_, Action::AddTag { item, .. } | Action::RemoveTag { item, .. }) => {
                tagged.insert(item);
            }
            _ => {}
        }
    }
    let order: Vec<FolderId> = folders::list(t)?.iter().map(|folder| folder.id).collect();
    let listed: Vec<remote::Folder> = folders
        .iter()
        .filter(|folder| !deleted.iter().any(|action| action.deletes_folder(folder)))
        .cloned()
        .collect();
    let mut all = folders::mirror(t, &listed)?.needs_complete_pull();
    if reordered {
        folders::reorder(t, &order)?;
    }
    let mut listed = tags.to_vec();
    for tag in &mut listed {
        if let Some(name) = renamed.get(&Some(tag.id)) {
            tag.name.clone_from(name);
        }
    }
    let mirrored = tags::mirror_account(t, &listed)?;
    all |= mirrored.needs_complete_pull();
    for stale in &mirrored.stale {
        if !tagged.contains(&stale.item) {
            tags::remove_from_item(t, stale.item, stale.tag)?;
        }
    }
    mirrored.delete_unused(t)?;
    if all {
        account::request_complete_pull(t)?;
    }
    Ok(
        t.query_row("SELECT since FROM sync_state", [], |row| row.get(0))
            .optional()?
            .flatten(),
    )
}

fn waiting(t: &Connection) -> Result<Vec<(Option<BookmarkId>, Action)>, LibraryError> {
    let mut rows = t.prepare("SELECT remote_id, action, data FROM outbox ORDER BY id")?;
    let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    rows.map(|row| {
        let (bookmark, action, data): (_, String, String) = row?;
        Ok((bookmark, Action::decode(&action, &data)?))
    })
    .collect()
}

fn take_bookmark(t: &Transaction<'_>, bookmark: &remote::Bookmark) -> Result<(), LibraryError> {
    let mut fields = BTreeSet::new();
    for (id, action) in waiting(t)? {
        if id == Some(bookmark.id) {
            if matches!(action, Action::Delete { .. }) {
                return Ok(());
            }
            fields.extend(action.fields().iter().map(|field| format!("{field:?}")));
        }
    }
    let here = items::find_by_remote_id(t, bookmark.id)?;
    let keeps = |field: &str| here.clone().filter(|_| fields.contains(field));
    let mut item = NewItem::new(Origin::Instapaper, Residence::Instapaper, bookmark.time);
    item.remote_id = Some(bookmark.id);
    item.url.clone_from(&bookmark.url);
    item.title.clone_from(&bookmark.title);
    item.folder_id = match bookmark.folder_id {
        Some(id) => folders::by_remote_id(t, id)?.map(|folder| folder.id),
        None => None,
    };
    item.archived = bookmark.archived;
    item.liked = bookmark.liked;
    if bookmark.progress.percentage > 0.0 {
        item.progress = Some(Progress {
            percentage: bookmark.progress.percentage,
            timestamp: bookmark.progress.timestamp,
        });
    }
    if let Some(here) = keeps("Place") {
        (item.archived, item.folder_id) = (here.archived, here.folder_id);
    }
    if let Some(here) = keeps("Liked") {
        item.liked = here.liked;
    }
    let (id, _) = items::upsert(t, &item)?;
    if keeps("Tags").is_none() {
        let tags = tags::mirror_bookmark(t, &bookmark.tags)?;
        tags::set_for_item(t, id, &tags)?;
    }
    Ok(())
}

// --- One of each action ----------------------------------------------------

/// One of each action, on an account with a page, two folders and a tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Save,
    Upload,
    Move,
    Like,
    Progress,
    AddTag,
    RemoveTag,
    Delete,
    CreateTag,
    RenameTag,
    CreateFolder,
    DeleteFolder,
    ReorderFolders,
}

const KINDS: [Kind; 13] = [
    Kind::Save,
    Kind::Upload,
    Kind::Move,
    Kind::Like,
    Kind::Progress,
    Kind::AddTag,
    Kind::RemoveTag,
    Kind::Delete,
    Kind::CreateTag,
    Kind::RenameTag,
    Kind::CreateFolder,
    Kind::DeleteFolder,
    Kind::ReorderFolders,
];

const NEW: &str = "https://example.org/new";

impl Kind {
    /// The name of the row that it queues.
    fn row(self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::Upload => "upload",
            Self::Move => "move",
            Self::Like => "like",
            Self::Progress => "progress",
            Self::AddTag => "add_tag",
            Self::RemoveTag => "remove_tag",
            Self::Delete => "delete",
            Self::CreateTag => "create_tag",
            Self::RenameTag => "rename_tag",
            Self::CreateFolder => "create_folder",
            Self::DeleteFolder => "delete_folder",
            Self::ReorderFolders => "reorder_folders",
        }
    }

    /// Whether the push marks its request before it leaves.
    fn is_marked(self) -> bool {
        matches!(
            self,
            Self::Save
                | Self::Upload
                | Self::Delete
                | Self::CreateTag
                | Self::CreateFolder
                | Self::DeleteFolder
                | Self::Move
                | Self::Like
                | Self::AddTag
                | Self::RemoveTag
        )
    }

    fn endpoint(self) -> Endpoint {
        match self {
            Self::Save => Endpoint::SaveBookmark,
            Self::Upload => Endpoint::UploadBookmark,
            Self::Move => Endpoint::MoveBookmark,
            Self::Like => Endpoint::LikeBookmark,
            Self::Progress => Endpoint::UpdateBookmark,
            Self::AddTag | Self::RemoveTag => Endpoint::TagBookmark,
            Self::Delete => Endpoint::DeleteBookmark,
            Self::CreateTag => Endpoint::CreateTag,
            Self::RenameTag => Endpoint::RenameTag,
            Self::CreateFolder => Endpoint::CreateFolder,
            Self::DeleteFolder => Endpoint::DeleteFolder,
            Self::ReorderFolders => Endpoint::ReorderFolders,
        }
    }

    async fn act(self, app: &App, item: ItemId) -> TestResult {
        match self {
            Self::Save => {
                app.save(NEW).await?;
            }
            Self::Upload => {
                app.upload().await?;
            }
            _ => app.act(move |t, now| self.act_in(t, item, now)).await?,
        }
        Ok(())
    }

    fn act_in(self, t: &Transaction<'_>, item: ItemId, now: Timestamp) -> Result<(), LibraryError> {
        let old = || tags::find_by_name(t, "Old")?.ok_or(LibraryError::NotFound);
        let folders = folders::list(t)?;
        match self {
            Self::Save | Self::Upload => {}
            Self::Move => {
                move_item(t, item, Destination::Folder(folders[0].id), now)?;
            }
            Self::Like => like(t, item, true, now)?,
            Self::Progress => {
                let percentage = 0.5;
                let timestamp = now;
                record_progress(
                    t,
                    item,
                    Progress {
                        percentage,
                        timestamp,
                    },
                    now,
                )?;
            }
            Self::AddTag => {
                let tag = tags::create(t, "New")?;
                add_tag(t, item, tag, now)?;
            }
            Self::RemoveTag => remove_tag(t, item, old()?.id, now)?,
            Self::Delete => {
                delete(t, item, now, None)?;
            }
            Self::CreateTag => {
                create_tag(t, "Created", now)?;
            }
            Self::RenameTag => {
                rename_tag(t, old()?.id, "Renamed", now)?;
            }
            Self::CreateFolder => {
                create_folder(t, "Created", now)?;
            }
            Self::DeleteFolder => {
                delete_folder(t, folders[1].id, now, None)?;
            }
            Self::ReorderFolders => {
                let order: Vec<FolderId> = folders.iter().rev().map(|folder| folder.id).collect();
                reorder_folders(t, &order, now)?;
            }
        }
        Ok(())
    }
}

async fn account() -> TestResult<(App, ItemId)> {
    let app = App::new().await?;
    app.server.add_folder("One");
    app.server.add_folder("Two");
    app.server
        .add_bookmark(NewBookmark::url(PAGE).tagged("Old"));
    app.pull().await?;
    app.advance(60);
    let item = app.item_of(PAGE).await?;
    Ok((app, item))
}

/// What Instapaper has, but for the times and the ids.
fn there(app: &App) -> String {
    let names = |tags: &[remote::Tag]| tags.iter().map(|tag| tag.name.clone()).collect::<Vec<_>>();
    let folders = app.server.folders();
    let bookmarks: BTreeSet<String> = app
        .server
        .bookmarks()
        .iter()
        .map(|bookmark| {
            let folder = folders
                .iter()
                .find(|folder| Some(folder.id) == bookmark.folder_id);
            format!(
                "{:?} {:?} {} {} {} {:?}",
                bookmark.url,
                folder.map(|folder| &folder.title),
                bookmark.archived,
                bookmark.liked,
                bookmark.progress.percentage,
                names(&bookmark.tags)
            )
        })
        .collect();
    let folders: Vec<_> = folders.iter().map(|folder| &folder.title).collect();
    format!("{bookmarks:#?} {folders:?} {:?}", names(&app.server.tags()))
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}
