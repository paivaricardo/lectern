// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A fake Instapaper for the tests: implements every API trait on an account
//! held in memory, follows the reference's rules, fails on command and
//! records each call; and its [`ApiConnector`](super::ApiConnector), whose
//! clients share that account and record the token each one got, so a test
//! of the facade can connect, disconnect and reconnect. Its clients
//! implement all five traits, so they meet the facade's
//! `C::Api: InstapaperApi` bound. Compiled for the tests, and with the
//! `testing` feature of the core, for the tests of an interface. Written by
//! TAR-044.
//!
//! # Driving it
//!
//! [`FakeInstapaper::new`] makes a server with one free account
//! ([`FakeInstapaper::user`]) that accepts [`FakeInstapaper::TOKEN`]. The
//! value it returns is also a client that sends that token, so a test hands
//! it (or a clone: clones share everything) to the code under test; a test
//! of the account or the facade hands it [`FakeInstapaper::connector`]
//! instead.
//!
//! - **Seeding**, not recorded: [`add_bookmark`](FakeInstapaper::add_bookmark)
//!   with a [`NewBookmark`], [`add_folder`](FakeInstapaper::add_folder),
//!   [`add_tag`](FakeInstapaper::add_tag),
//!   [`add_highlight`](FakeInstapaper::add_highlight) and
//!   [`set_parse`](FakeInstapaper::set_parse); tags and folders whose names
//!   differ only by case, with [`add_raw_tag`](FakeInstapaper::add_raw_tag)
//!   and [`add_raw_folder`](FakeInstapaper::add_raw_folder); Premium and the
//!   user's profile, with [`set_user`](FakeInstapaper::set_user); the tokens
//!   the account accepts.
//! - **Other apps**: [`other_app`](FakeInstapaper::other_app) is a client
//!   whose calls leave no trace in the record or the scripts, for the changes
//!   the code under test did not make;
//!   [`remove_tag`](FakeInstapaper::remove_tag) and
//!   [`rename_folder`](FakeInstapaper::rename_folder) are the two the API has
//!   no call for.
//! - **Between two calls** of a cycle:
//!   [`before_next`](FakeInstapaper::before_next) lets another app change the
//!   account, or moves the clock, just before a call is answered, and
//!   [`hold_next`](FakeInstapaper::hold_next) keeps an answer on its way
//!   until the test releases it.
//! - **Another account**: [`add_account`](FakeInstapaper::add_account) adds
//!   one with its own token, and returns a client that seeds and inspects
//!   it. A client sees only the account its token opens; the accounts share
//!   the clock, the ids, the scripts and the record.
//! - **The clock** stands still until the test moves it
//!   ([`set_now`](FakeInstapaper::set_now),
//!   [`advance`](FakeInstapaper::advance)), in whole seconds: every save,
//!   change and deletion is stamped with it. A sync engine that takes its
//!   next `since` from a clock reads this one in the tests. A sync leaves
//!   out the second of `since` unless [`set_since`](FakeInstapaper::set_since)
//!   lets it in, so a test advances the clock after it takes a `since`, and a
//!   test of the pull runs under both readings.
//! - **Failures on command**: [`fail_next`](FakeInstapaper::fail_next) and
//!   [`script`](FakeInstapaper::script) for the next calls to any endpoint,
//!   [`fail_next_on`](FakeInstapaper::fail_next_on) and
//!   [`script_on`](FakeInstapaper::script_on) for the next calls to one
//!   [`Endpoint`], and [`fail_all`](FakeInstapaper::fail_all) until
//!   [`end_outage`](FakeInstapaper::end_outage), while the scripts wait. Each
//!   [`Step`] of a script answers, fails without changing anything, or
//!   applies the call and loses the answer;
//!   [`unused_steps`](FakeInstapaper::unused_steps) says whether any is left,
//!   or a change of another app was refused.
//! - **The record**: [`calls`](FakeInstapaper::calls) lists every call to a
//!   trait method, in order, with what it was sent, whatever its outcome,
//!   even an upload that the client refuses and never sends;
//!   [`connections`](FakeInstapaper::connections) lists the tokens the
//!   connector built clients for.
//! - **Inspection**, not recorded: [`bookmark`](FakeInstapaper::bookmark),
//!   [`bookmarks`](FakeInstapaper::bookmarks),
//!   [`deleted_ids`](FakeInstapaper::deleted_ids),
//!   [`folders`](FakeInstapaper::folders), [`tags`](FakeInstapaper::tags)
//!   and [`highlights`](FakeInstapaper::highlights).
//!
//! A call takes effect when its method is called, and its future, ready at
//! once unless the answer is held, only delivers the answer: a future dropped
//! before it is awaited has still been sent, as a request whose answer never
//! came back.
//!
//! The order differs from the real client's in one thing. Here a failure on
//! command, or a token that is refused, comes before the account's rules, and
//! so before the refusal of a `limit`, a `since`, a progress or private
//! content with a `url` that the real client never sends: the real one
//! refuses first, and the failure would wait for the next request. Only an
//! upload's name and size are checked first here too.
//!
//! # The rules
//!
//! The reference's, at <https://www.instapaper.com/developers/v2/reference>
//! and in its `openapi.json`, read on 2026-12-11:
//!
//! - A sync page (`since`) holds the bookmarks changed in every section and
//!   the ids deleted, together: `offset` counts both, `total` counts both in
//!   all pages, and a page with fewer than `limit` entries is the last.
//! - Saving a URL the account has returns that bookmark, updated with what
//!   the save sent and moved back to the top of the list.
//! - A progress older than the stored one is ignored.
//! - `liked` and `archived` are independent.
//! - A deleted folder sends its bookmarks back to the home list.
//! - A tag named on a bookmark that does not exist yet is created.
//! - A folder title or a tag name the account already has is a 400.
//! - Without Premium, an upload is a 403, and so is the sixth highlight of a
//!   calendar month.
//! - A bookmark, folder, tag or highlight the account does not have is a
//!   400. On the parse, an unknown bookmark and an article Instapaper cannot
//!   read are both a 400, which the client takes for
//!   [`ApiError::ContentUnavailable`].
//!
//! # The choices
//!
//! What the reference leaves open, and nobody has proved on the real server.
//! The fake takes the reading that exposes a bug in the code under test, not
//! the lenient one:
//!
//! - **`since`** leaves out the changes of its own second, as the contract's
//!   "after this instant" does; [`Since`] switches to the other reading.
//! - **The order of a sync**: bookmarks and deleted ids mixed, the newest
//!   change first, then the larger id. A bookmark that changes between two
//!   pages goes to the top, so the pull misses it and reads another twice.
//! - **What counts as a change**, for the next sync: a save always does, even
//!   one that repeats what the bookmark has; a like, a move, a title or tags
//!   that leave the bookmark as it was do not, nor does an ignored progress.
//!   Renaming a tag or a folder, or removing one, changes no bookmark, not
//!   even those a removed folder sent home: only the lists of tags and
//!   folders tell.
//! - **A URL saved again** goes to the home list, even out of the archive or
//!   a folder, unless the save names a folder or sends `archived` (false by
//!   default in the schema, and the v1 reference says "the Unread list (or
//!   specified folder)"). It adds the tags it names to those the bookmark
//!   has, and keeps the like, the progress and whatever else it does not
//!   name.
//! - **One place per bookmark**: the home list, the archive or a folder. A
//!   save that names both a folder and the archive goes to the folder, as the
//!   reference says of an upload.
//! - **The same URL** is the same string, once
//!   [`redirect`](FakeInstapaper::redirect) has said where it leads.
//! - **Private content** sent with a `url` too is a 400 (the reference says
//!   to leave it out), and each save of it makes a bookmark.
//! - **The same file**, uploaded again, has the same name and bytes; it goes
//!   to the place the upload names, or to the home list when it names none.
//!   The name is the last part of the one the caller gives, as the client
//!   sends it.
//! - **A progress with the same time** as the stored one replaces it, and one
//!   outside 0 to 1 is a 400.
//! - **Names** compare without ASCII case, as the library's `COLLATE NOCASE`
//!   does.
//! - **A save without a title** keeps none: the fake fetches nothing.
//! - **Highlights** go with their bookmark when it is deleted. Their month is
//!   UTC's, and deleting one does not give back its place among the five.

mod account;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::oneshot;

pub use self::account::FREE_HIGHLIGHTS_PER_MONTH;
use self::account::{upload_category, Account, Shared};
use super::types::{
    Bookmark, BookmarkId, BookmarkPage, BookmarkTags, Category, Folder, FolderId, FolderPosition,
    Highlight, HighlightId, HighlightRequest, ListRequest, MoveTarget, ParseRequest, ParsedArticle,
    Progress, SaveRequest, SyncPage, SyncRequest, Tag, TagId, TagsRequest, UpdateRequest,
    UploadRequest, User, UserId,
};
use super::{AccountApi, ApiConnector, ApiError, BookmarksApi, FoldersApi, HighlightsApi, TagsApi};
use crate::secrets::Secret;

// --- The record ---------------------------------------------------------------

/// One call to the API, with what it was sent: an entry of the record.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Me,
    ListBookmarks(ListRequest),
    SyncBookmarks(SyncRequest),
    SaveBookmark(SaveRequest),
    UploadBookmark(UploadRequest),
    UpdateBookmark(BookmarkId, UpdateRequest),
    DeleteBookmark(BookmarkId),
    MoveBookmark(BookmarkId, MoveTarget),
    LikeBookmark(BookmarkId),
    UnlikeBookmark(BookmarkId),
    TagBookmark(BookmarkId, TagsRequest),
    ParseBookmark(BookmarkId, ParseRequest),
    ListFolders,
    CreateFolder(String),
    DeleteFolder(FolderId),
    ReorderFolders(Vec<FolderPosition>),
    ListTags,
    CreateTag(String),
    RenameTag(TagId, String),
    ListHighlights(BookmarkId),
    CreateHighlight(BookmarkId, HighlightRequest),
    DeleteHighlight(HighlightId),
}

/// An endpoint of the API: one per trait method, named as the method is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Endpoint {
    Me,
    ListBookmarks,
    SyncBookmarks,
    SaveBookmark,
    UploadBookmark,
    UpdateBookmark,
    DeleteBookmark,
    MoveBookmark,
    LikeBookmark,
    UnlikeBookmark,
    TagBookmark,
    ParseBookmark,
    ListFolders,
    CreateFolder,
    DeleteFolder,
    ReorderFolders,
    ListTags,
    CreateTag,
    RenameTag,
    ListHighlights,
    CreateHighlight,
    DeleteHighlight,
}

impl Call {
    /// The endpoint the call went to.
    pub fn endpoint(&self) -> Endpoint {
        match self {
            Self::Me => Endpoint::Me,
            Self::ListBookmarks(_) => Endpoint::ListBookmarks,
            Self::SyncBookmarks(_) => Endpoint::SyncBookmarks,
            Self::SaveBookmark(_) => Endpoint::SaveBookmark,
            Self::UploadBookmark(_) => Endpoint::UploadBookmark,
            Self::UpdateBookmark(..) => Endpoint::UpdateBookmark,
            Self::DeleteBookmark(_) => Endpoint::DeleteBookmark,
            Self::MoveBookmark(..) => Endpoint::MoveBookmark,
            Self::LikeBookmark(_) => Endpoint::LikeBookmark,
            Self::UnlikeBookmark(_) => Endpoint::UnlikeBookmark,
            Self::TagBookmark(..) => Endpoint::TagBookmark,
            Self::ParseBookmark(..) => Endpoint::ParseBookmark,
            Self::ListFolders => Endpoint::ListFolders,
            Self::CreateFolder(_) => Endpoint::CreateFolder,
            Self::DeleteFolder(_) => Endpoint::DeleteFolder,
            Self::ReorderFolders(_) => Endpoint::ReorderFolders,
            Self::ListTags => Endpoint::ListTags,
            Self::CreateTag(_) => Endpoint::CreateTag,
            Self::RenameTag(..) => Endpoint::RenameTag,
            Self::ListHighlights(_) => Endpoint::ListHighlights,
            Self::CreateHighlight(..) => Endpoint::CreateHighlight,
            Self::DeleteHighlight(_) => Endpoint::DeleteHighlight,
        }
    }
}

/// What the fake does with one call, in a script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Answers by the rules, as if nothing were scripted.
    Answer,
    /// Fails with the error and changes nothing: a 401, a 429 or a 5xx, or
    /// a request that never reached the server.
    Fail(ApiError),
    /// Applies the call, then fails with the error: the server did the
    /// work, and its answer was lost on the way back.
    LoseAnswer(ApiError),
}

/// An answer the server keeps to itself: [`FakeInstapaper::hold_next`].
#[derive(Debug)]
#[must_use = "dropping it releases the answer"]
pub struct HeldAnswer {
    release: oneshot::Sender<()>,
    arrived: Option<oneshot::Receiver<()>>,
}

impl HeldAnswer {
    /// Waits until a call takes the hold. Before that nothing is on its way:
    /// a task the test spawned may not have run yet.
    pub async fn arrived(&mut self) {
        if let Some(arrived) = self.arrived.take() {
            // An error means that the server is gone, and no call can come.
            let _ = arrived.await;
        }
    }

    /// Lets the answer go, or the next call's, if none has come yet.
    pub fn release(self) {
        // An error means that the caller gave up on the answer.
        let _ = self.release.send(());
    }
}

/// The server's end of a [`HeldAnswer`].
#[derive(Debug)]
struct Hold {
    arrived: oneshot::Sender<()>,
    released: oneshot::Receiver<()>,
}

impl Hold {
    /// Tells the test that a call came, and leaves what its answer waits for.
    fn take(self) -> oneshot::Receiver<()> {
        // An error means that the test does not wait for the call.
        let _ = self.arrived.send(());
        self.released
    }
}

/// What a test does before a call: [`FakeInstapaper::before_next`].
struct Hook(Box<dyn FnOnce(&FakeInstapaper) + Send>);

impl fmt::Debug for Hook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Hook")
    }
}

/// The server's answer to a call, and what it waits for, if the test holds it.
struct Answer<T> {
    result: Result<T, ApiError>,
    held: Option<oneshot::Receiver<()>>,
}

impl<T> From<Result<T, ApiError>> for Answer<T> {
    fn from(result: Result<T, ApiError>) -> Self {
        Self { result, held: None }
    }
}

/// The `Date` header that the fake sends with the list of the folders, the first
/// answer of a pull ([`FoldersApi::list_folders_timed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateHeader {
    /// The server's own time, as a real server sends: the default.
    Server,
    /// None, as a server or a proxy that leaves it out.
    Missing,
    /// Always this time, as a cache that keeps an old answer.
    Fixed(Timestamp),
    /// The server's time, that many seconds later (or earlier, if negative): a
    /// proxy whose clock is wrong.
    Offset(i64),
}

/// How the server reads the `since` of a sync: the reference says "changed
/// since then", and not whether a change of that very second is in the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Since {
    /// Only what changed after it, as the contract says
    /// ([`SyncRequest::since`]): the default, which loses the change of a
    /// client that asks from the very second of it.
    Exclusive,
    /// What changed at it too, so a client reads some changes twice.
    Inclusive,
}

// --- Seeding ------------------------------------------------------------------

/// A bookmark to put in the account with [`FakeInstapaper::add_bookmark`],
/// as another app would have saved it. What is not set takes the value a
/// new save gets: unread, in the home list, with no tags, saved now.
#[derive(Debug, Clone, PartialEq)]
pub struct NewBookmark {
    url: Option<String>,
    private_source: Option<String>,
    content: Option<String>,
    title: Option<String>,
    description: Option<String>,
    author: Option<String>,
    image: Option<String>,
    pubtime: Option<Timestamp>,
    progress: Option<Progress>,
    liked: bool,
    archived: bool,
    folder: Option<String>,
    tags: Vec<String>,
    category: Category,
    time: Option<Timestamp>,
}

impl NewBookmark {
    /// A bookmark of `url`.
    pub fn url(url: impl Into<String>) -> Self {
        Self::new(Some(url.into()), None, None)
    }

    /// Private content, with no URL: where it came from, and its HTML.
    pub fn private(source: impl Into<String>, content: impl Into<String>) -> Self {
        Self::new(None, Some(source.into()), Some(content.into()))
    }

    fn new(url: Option<String>, private_source: Option<String>, content: Option<String>) -> Self {
        Self {
            url,
            private_source,
            content,
            title: None,
            description: None,
            author: None,
            image: None,
            pubtime: None,
            progress: None,
            liked: false,
            archived: false,
            folder: None,
            tags: Vec::new(),
            category: Category::Article,
            time: None,
        }
    }

    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub fn author(mut self, author: impl Into<String>) -> Self {
        self.author = Some(author.into());
        self
    }

    /// The thumbnail's URL.
    #[must_use]
    pub fn image(mut self, url: impl Into<String>) -> Self {
        self.image = Some(url.into());
        self
    }

    /// When the article was published.
    #[must_use]
    pub fn pubtime(mut self, time: Timestamp) -> Self {
        self.pubtime = Some(time);
        self
    }

    /// The article's HTML: what the parse returns as its body, unless
    /// [`FakeInstapaper::set_parse`] says otherwise.
    #[must_use]
    pub fn content(mut self, html: impl Into<String>) -> Self {
        self.content = Some(html.into());
        self
    }

    /// Any value, even one out of 0.0 to 1.0, as a server might send.
    #[must_use]
    pub fn progress(mut self, percentage: f64, timestamp: Timestamp) -> Self {
        self.progress = Some(Progress {
            percentage,
            timestamp,
        });
        self
    }

    #[must_use]
    pub fn liked(mut self) -> Self {
        self.liked = true;
        self
    }

    /// In the archive; a folder, when one is given too, wins.
    #[must_use]
    pub fn archived(mut self) -> Self {
        self.archived = true;
        self
    }

    /// In the folder with this title, created when the account has none.
    #[must_use]
    pub fn in_folder(mut self, title: impl Into<String>) -> Self {
        self.folder = Some(title.into());
        self
    }

    /// With the tag of this name, created when the account has none.
    #[must_use]
    pub fn tagged(mut self, name: impl Into<String>) -> Self {
        self.tags.push(name.into());
        self
    }

    #[must_use]
    pub fn category(mut self, category: Category) -> Self {
        self.category = category;
        self
    }

    /// When it was saved, which orders the lists; the default is now.
    #[must_use]
    pub fn saved_at(mut self, time: Timestamp) -> Self {
        self.time = Some(time);
        self
    }
}

// --- The fake and its connector -----------------------------------------------

/// The fake server, and a client of it that sends one token.
///
/// Clones share everything and send the same token. The connector's clients
/// share the server too, each with its own token, and each sees, seeds and
/// inspects the account its token opens.
#[derive(Debug, Clone)]
pub struct FakeInstapaper {
    server: Arc<Mutex<Server>>,
    token: Secret,
    /// Another app's client: [`Self::other_app`].
    other_app: bool,
}

/// The [`ApiConnector`] of the fake: [`FakeInstapaper::connector`].
#[derive(Debug, Clone)]
pub struct FakeConnector {
    server: Arc<Mutex<Server>>,
}

impl ApiConnector for FakeConnector {
    type Api = FakeInstapaper;

    /// A client of the same server that sends `token`, recorded in
    /// [`FakeInstapaper::connections`]. Like the real one, it does not check
    /// the token: a token no account accepts gets a 401 on every
    /// call. Inspecting or seeding through a client whose token the server
    /// never knew reaches the first account. Fails with [`ApiError::Setup`]
    /// only when [`FakeInstapaper::fail_next_connect`] asked it to.
    fn connect(&self, token: Secret) -> Result<FakeInstapaper, ApiError> {
        let mut server = lock(&self.server);
        if server.refuse_next_connect {
            server.refuse_next_connect = false;
            return Err(ApiError::Setup);
        }
        server.connections.push(token.clone());
        Ok(FakeInstapaper {
            server: Arc::clone(&self.server),
            token,
            other_app: false,
        })
    }
}

impl Default for FakeInstapaper {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeInstapaper {
    /// The token a new fake accepts, and the one it sends itself. Not a
    /// real token.
    pub const TOKEN: &'static str = "fake-instapaper-token-0123456789";

    /// A server with one free account, `reader@example.com`, that accepts
    /// [`Self::TOKEN`]; its clock reads `2026-01-01T00:00:00Z`.
    pub fn new() -> Self {
        Self {
            server: Arc::new(Mutex::new(Server::new())),
            token: Secret::new(Self::TOKEN),
            other_app: false,
        }
    }

    /// The connector whose clients share this server.
    pub fn connector(&self) -> FakeConnector {
        FakeConnector {
            server: Arc::clone(&self.server),
        }
    }

    fn server(&self) -> MutexGuard<'_, Server> {
        lock(&self.server)
    }

    /// Reads or changes the account this client's token opens.
    fn account<T>(&self, act: impl FnOnce(&mut Account) -> T) -> T {
        act(self.server().account(&self.token))
    }

    /// Changes the account as another app does. A test that drops the result,
    /// as a hook does, still finds a refusal in [`Self::unused_steps`].
    fn change<T>(
        &self,
        act: impl FnOnce(&mut Account) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let mut server = self.server();
        let result = act(server.account(&self.token));
        if result.is_err() {
            server.refused_changes += 1;
        }
        result
    }

    // --- The accounts ---

    /// The account's user, as `/me` answers it.
    pub fn user(&self) -> User {
        self.account(|account| account.user.clone())
    }

    /// Changes the user of this account, as a Premium subscription (which
    /// lifts the limits of the uploads and the highlights) or a new address
    /// does. The bookmarks stay, so keep the id: another account is
    /// [`Self::add_account`].
    pub fn set_user(&self, user: User) {
        self.account(|account| account.user = user);
    }

    /// Adds another account, which `token` opens, and returns a client of
    /// it, to seed and inspect it. It starts empty and shares with the first
    /// only the server: its clock, its id sequence, its scripts and its
    /// record.
    #[must_use]
    pub fn add_account(&self, user: User, token: Secret) -> FakeInstapaper {
        self.server().add_account(user, token.clone());
        Self {
            server: Arc::clone(&self.server),
            token,
            other_app: false,
        }
    }

    /// Another app on the same account, for the changes that the code under
    /// test did not make: the rules answer its calls, which are never
    /// recorded, take no step, hook or hold, and need no accepted token. A
    /// call takes effect even when its future is dropped, so code that is
    /// not async can write `drop(app.like_bookmark(id))`;
    /// [`Self::unused_steps`] counts the ones the rules refuse.
    #[must_use]
    pub fn other_app(&self) -> FakeInstapaper {
        Self {
            other_app: true,
            ..self.clone()
        }
    }

    /// Makes `token` open this account too.
    pub fn accept_token(&self, token: Secret) {
        let mut server = self.server();
        let account = server.account_index(&self.token);
        server.open_with(token, account);
    }

    /// Stops accepting `token`: every client that sends it gets a 401. The
    /// account stays, and a client of that token still inspects it.
    pub fn revoke_token(&self, token: &Secret) {
        for known in &mut self.server().tokens {
            if known.secret == *token {
                known.accepted = false;
            }
        }
    }

    /// The next [`ApiConnector::connect`] fails with [`ApiError::Setup`].
    pub fn fail_next_connect(&self) {
        self.server().refuse_next_connect = true;
    }

    // --- The clock ---

    /// The server's time, in whole seconds.
    pub fn now(&self) -> Timestamp {
        self.server().shared.now()
    }

    /// Sets the server's time.
    pub fn set_now(&self, now: Timestamp) {
        self.server().shared.set_now(now);
    }

    /// Moves the server's time forward. [`Self::now`] shows whole seconds,
    /// and the fractions add up.
    pub fn advance(&self, by: Duration) {
        self.server().shared.advance(by);
    }

    /// The `Date` that the list of the folders carries from now on.
    pub fn set_date(&self, date: DateHeader) {
        self.server().shared.set_date(date);
    }

    /// How the server reads `since`; a test of the pull should pass under
    /// both readings.
    pub fn set_since(&self, since: Since) {
        self.server().shared.set_since(since);
    }

    // --- Seeding ---

    /// Puts a bookmark in the account, stamped as changed now, and returns
    /// its id. A URL the account already has makes no second bookmark: the
    /// seed replaces that one, under its id.
    pub fn add_bookmark(&self, seed: NewBookmark) -> BookmarkId {
        self.account(|account| account.add(seed))
    }

    /// The id of the folder with this title, created when there is none.
    pub fn add_folder(&self, title: &str) -> FolderId {
        self.account(|account| account.folder_named(title))
    }

    /// The id of the tag with this name, created when there is none.
    pub fn add_tag(&self, name: &str) -> TagId {
        self.account(|account| account.tag_named(name).0)
    }

    /// Makes a folder without checking its title, and returns its id: two
    /// titles may then differ only by case, as a server that tells them
    /// apart would let them.
    pub fn add_raw_folder(&self, title: &str) -> FolderId {
        self.account(|account| account.insert_folder(title))
    }

    /// Makes a tag without checking its name, as
    /// [`Self::add_raw_folder`] does a folder.
    pub fn add_raw_tag(&self, name: &str) -> TagId {
        self.account(|account| account.insert_tag(name))
    }

    /// Renames a folder, as another app does: the API has no call for it. A
    /// title another folder has, an empty one and an unknown folder are a
    /// 400.
    pub fn rename_folder(&self, id: FolderId, title: &str) -> Result<Folder, ApiError> {
        self.change(|account| account.rename_folder(id, title))
    }

    /// Removes a tag from the account and from its bookmarks, as another app
    /// does: the API has no call for it. No sync brings those bookmarks: only
    /// the list of tags tells. An unknown tag is a 400.
    pub fn remove_tag(&self, id: TagId) -> Result<(), ApiError> {
        self.change(|account| account.remove_tag(id))
    }

    /// The server finds that `from` leads to `to`, by a redirect or by the
    /// page's canonical URL: from now on a save of `from` is a save of `to`,
    /// and answers with a bookmark whose URL is not the one sent, unless it
    /// sends `canonicalize: false`. A redirect leads no further than `to`.
    pub fn redirect(&self, from: &str, to: &str) {
        self.server()
            .shared
            .redirect(from.to_owned(), to.to_owned());
    }

    /// Adds a highlight, created now, past the monthly limit if need be;
    /// it counts toward the month's five. The other rules of
    /// [`HighlightsApi::create_highlight`] apply.
    pub fn add_highlight(
        &self,
        bookmark: BookmarkId,
        request: &HighlightRequest,
    ) -> Result<Highlight, ApiError> {
        self.account(|account| account.create_highlight(bookmark, request, false))
    }

    /// What the parse of `bookmark` returns from now on.
    pub fn set_parse(&self, bookmark: BookmarkId, article: ParsedArticle) {
        self.account(|account| account.parses.insert(bookmark, Some(article)));
    }

    /// The parse of `bookmark` fails with [`ApiError::ContentUnavailable`]
    /// from now on.
    pub fn set_parse_unavailable(&self, bookmark: BookmarkId) {
        self.account(|account| account.parses.insert(bookmark, None));
    }

    // --- Inspection ---

    /// The bookmark with this id, as the API returns it.
    pub fn bookmark(&self, id: BookmarkId) -> Option<Bookmark> {
        self.account(|account| account.render_id(id)).ok()
    }

    /// Every bookmark, newest first.
    pub fn bookmarks(&self) -> Vec<Bookmark> {
        self.account(|account| {
            account
                .newest_first()
                .into_iter()
                .map(|stored| account.render(stored))
                .collect()
        })
    }

    /// The ids of the deleted bookmarks, in the order they were deleted.
    pub fn deleted_ids(&self) -> Vec<BookmarkId> {
        self.account(|account| account.deleted.iter().map(|&(id, _)| id).collect())
    }

    /// The folders, in the user's order.
    pub fn folders(&self) -> Vec<Folder> {
        self.account(|account| account.folders())
    }

    /// The tags, oldest first.
    pub fn tags(&self) -> Vec<Tag> {
        self.account(|account| account.tags())
    }

    /// The highlights of `bookmark`, oldest first.
    pub fn highlights(&self, bookmark: BookmarkId) -> Vec<Highlight> {
        self.account(|account| account.highlights_of(bookmark))
            .unwrap_or_default()
    }

    // --- Failures on command ---

    /// The next call to any endpoint that no earlier step takes fails with
    /// `error`: a one-step [`Self::script`].
    pub fn fail_next(&self, error: ApiError) {
        self.script([Step::Fail(error)]);
    }

    /// The next call to `endpoint` that no earlier step takes fails with
    /// `error`: a one-step [`Self::script_on`].
    pub fn fail_next_on(&self, endpoint: Endpoint, error: ApiError) {
        self.script_on(endpoint, [Step::Fail(error)]);
    }

    /// Adds `steps` to the script of every endpoint: each call takes its
    /// next step, unless the script of the call's own endpoint has one.
    pub fn script(&self, steps: impl IntoIterator<Item = Step>) {
        self.server().script.extend(steps);
    }

    /// Adds `steps` to the script of `endpoint`, which its calls take
    /// before the script of every endpoint.
    pub fn script_on(&self, endpoint: Endpoint, steps: impl IntoIterator<Item = Step>) {
        self.server()
            .scripts
            .entry(endpoint)
            .or_default()
            .extend(steps);
    }

    /// Every call fails with `error`, changing nothing, until
    /// [`Self::end_outage`]: an outage, or a network that is down. The
    /// scripts wait meanwhile.
    pub fn fail_all(&self, error: ApiError) {
        self.server().outage = Some(error);
    }

    /// Ends [`Self::fail_all`]: the next calls take the steps that waited.
    pub fn end_outage(&self) {
        self.server().outage = None;
    }

    /// Ends [`Self::fail_all`] and forgets every script; the hooks and the
    /// holds stay.
    pub fn clear_failures(&self) {
        let mut server = self.server();
        server.outage = None;
        server.script.clear();
        server.scripts.clear();
    }

    /// How many scripted steps, hooks and holds no call has taken yet, plus
    /// the changes of other apps that the rules refused, such as a deletion
    /// of an id that does not exist. At the end of a test, 0 says that
    /// everything it set up did happen.
    pub fn unused_steps(&self) -> usize {
        let server = self.server();
        server.script.len()
            + waiting(&server.scripts)
            + waiting(&server.hooks)
            + waiting(&server.holds)
            + server.refused_changes
    }

    // --- Between two calls ---

    /// Runs `change` just before the next call to `endpoint` is recorded and
    /// answered, with [`Self::other_app`] of the client that calls: another
    /// app changes the account, or the clock moves, between two calls of a
    /// cycle. Each call takes one, in the order they were given, and
    /// `|_| {}` lets a call pass: the second hook on
    /// [`Endpoint::SyncBookmarks`] runs between the first two pages.
    pub fn before_next(
        &self,
        endpoint: Endpoint,
        change: impl FnOnce(&FakeInstapaper) + Send + 'static,
    ) {
        self.server()
            .hooks
            .entry(endpoint)
            .or_default()
            .push_back(Hook(Box::new(change)));
    }

    /// Holds the answer of the next call to `endpoint` until the test
    /// releases it, or drops the hold: the server has done the work, and the
    /// caller waits. Each call takes one, in order. A test that acts while the
    /// answer is on its way first waits for [`HeldAnswer::arrived`].
    pub fn hold_next(&self, endpoint: Endpoint) -> HeldAnswer {
        let (release, released) = oneshot::channel();
        let (arrive, arrived) = oneshot::channel();
        self.server()
            .holds
            .entry(endpoint)
            .or_default()
            .push_back(Hold {
                arrived: arrive,
                released,
            });
        HeldAnswer {
            release,
            arrived: Some(arrived),
        }
    }

    // --- The record ---

    /// Every call to a trait method, in order, with what it was sent,
    /// whatever its outcome; seeding, inspection and
    /// [`Self::other_app`]'s calls are not in it. An upload the client
    /// refuses (a file of another kind, or too large) is, although the real
    /// client sends nothing: it takes no step, hook or hold.
    pub fn calls(&self) -> Vec<Call> {
        self.server().calls.clone()
    }

    /// The calls to `endpoint`, in order.
    pub fn calls_to(&self, endpoint: Endpoint) -> Vec<Call> {
        self.server()
            .calls
            .iter()
            .filter(|call| call.endpoint() == endpoint)
            .cloned()
            .collect()
    }

    /// Forgets the calls so far, such as those of a test's own setup.
    pub fn clear_calls(&self) {
        self.server().calls.clear();
    }

    /// The tokens the connector built clients for, in order.
    pub fn connections(&self) -> Vec<Secret> {
        self.server().connections.clone()
    }

    // --- Calls ---

    /// Runs the hook of `call`, records it, takes its step, checks the
    /// token, and answers by `rules`, which change the account only when the
    /// step lets them.
    fn answer<T>(
        &self,
        call: Call,
        rules: impl FnOnce(&mut Account) -> Result<T, ApiError>,
    ) -> Answer<T> {
        if self.other_app {
            return self.change(rules).into();
        }
        let endpoint = call.endpoint();
        // Taken in a statement of its own: the hook runs without the lock.
        let hook = next(&mut self.server().hooks, endpoint);
        if let Some(Hook(change)) = hook {
            change(&self.other_app());
        }
        let mut server = self.server();
        server.calls.push(call);
        let held = next(&mut server.holds, endpoint).map(Hold::take);
        let result = match server.next_step(endpoint) {
            Step::Fail(error) => Err(error),
            _ if !server.accepts(&self.token) => Err(ApiError::Unauthorized),
            Step::Answer => rules(server.account(&self.token)),
            Step::LoseAnswer(error) => {
                // The server's answer, whatever it was, never arrives.
                let _lost = rules(server.account(&self.token));
                Err(error)
            }
        };
        Answer { result, held }
    }

    /// Records `call`, which the client refused before sending it.
    fn refuse<T>(&self, call: Call, error: ApiError) -> Answer<T> {
        if self.other_app {
            return self.change(|_| Err(error)).into();
        }
        self.server().calls.push(call);
        Err(error).into()
    }
}

/// The future of a call the server has answered: ready at once, unless the
/// test holds the answer.
async fn deliver<T>(answer: Answer<T>) -> Result<T, ApiError> {
    if let Some(released) = answer.held {
        // An error means that the test dropped its hold, which releases too.
        let _ = released.await;
    }
    answer.result
}

/// Takes what the next call to `endpoint` finds first in its queue.
fn next<T>(queues: &mut HashMap<Endpoint, VecDeque<T>>, endpoint: Endpoint) -> Option<T> {
    queues.get_mut(&endpoint).and_then(VecDeque::pop_front)
}

fn waiting<T>(queues: &HashMap<Endpoint, VecDeque<T>>) -> usize {
    queues.values().map(VecDeque::len).sum()
}

fn lock(server: &Mutex<Server>) -> MutexGuard<'_, Server> {
    // A test that panicked while holding the lock leaves the server as it
    // was; the next call still reads it.
    server.lock().unwrap_or_else(PoisonError::into_inner)
}

// --- The traits ---------------------------------------------------------------
//
// A plain `fn` each, so a call takes effect when its method is called: the
// future only delivers the answer.

impl AccountApi for FakeInstapaper {
    fn me(&self) -> impl Future<Output = Result<User, ApiError>> + Send {
        deliver(self.answer(Call::Me, |account| Ok(account.user.clone())))
    }
}

impl BookmarksApi for FakeInstapaper {
    fn list_bookmarks(
        &self,
        request: &ListRequest,
    ) -> impl Future<Output = Result<BookmarkPage, ApiError>> + Send {
        deliver(
            self.answer(Call::ListBookmarks(request.clone()), |account| {
                account.list(request)
            }),
        )
    }

    fn sync_bookmarks(
        &self,
        request: &SyncRequest,
    ) -> impl Future<Output = Result<SyncPage, ApiError>> + Send {
        deliver(
            self.answer(Call::SyncBookmarks(request.clone()), |account| {
                account.sync(request)
            }),
        )
    }

    fn save_bookmark(
        &self,
        request: &SaveRequest,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        deliver(self.answer(Call::SaveBookmark(request.clone()), |account| {
            account.save(request)
        }))
    }

    fn upload_bookmark(
        &self,
        request: &UploadRequest,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        let call = Call::UploadBookmark(request.clone());
        // The client checks the file before it sends anything.
        deliver(match upload_category(request) {
            Ok(category) => self.answer(call, |account| account.upload(request, category)),
            Err(error) => self.refuse(call, error),
        })
    }

    fn update_bookmark(
        &self,
        id: BookmarkId,
        request: &UpdateRequest,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        deliver(
            self.answer(Call::UpdateBookmark(id, request.clone()), |account| {
                account.update(id, request)
            }),
        )
    }

    fn delete_bookmark(&self, id: BookmarkId) -> impl Future<Output = Result<(), ApiError>> + Send {
        deliver(self.answer(Call::DeleteBookmark(id), |account| account.delete(id)))
    }

    fn move_bookmark(
        &self,
        id: BookmarkId,
        to: MoveTarget,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        deliver(self.answer(Call::MoveBookmark(id, to), |account| {
            account.move_to(id, to)
        }))
    }

    fn like_bookmark(
        &self,
        id: BookmarkId,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        deliver(self.answer(Call::LikeBookmark(id), |account| account.like(id, true)))
    }

    fn unlike_bookmark(
        &self,
        id: BookmarkId,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        deliver(self.answer(Call::UnlikeBookmark(id), |account| account.like(id, false)))
    }

    fn tag_bookmark(
        &self,
        id: BookmarkId,
        request: &TagsRequest,
    ) -> impl Future<Output = Result<BookmarkTags, ApiError>> + Send {
        deliver(
            self.answer(Call::TagBookmark(id, request.clone()), |account| {
                account.tag_bookmark(id, request)
            }),
        )
    }

    fn parse_bookmark(
        &self,
        id: BookmarkId,
        request: &ParseRequest,
    ) -> impl Future<Output = Result<ParsedArticle, ApiError>> + Send {
        deliver(
            self.answer(Call::ParseBookmark(id, request.clone()), |account| {
                account.parse(id, request)
            }),
        )
    }
}

impl FoldersApi for FakeInstapaper {
    fn list_folders(&self) -> impl Future<Output = Result<Vec<Folder>, ApiError>> + Send {
        deliver(self.answer(Call::ListFolders, |account| Ok(account.folders())))
    }

    /// The same call, with the `Date` of [`DateHeader`] as of the answer.
    fn list_folders_timed(
        &self,
    ) -> impl Future<Output = Result<(Vec<Folder>, Option<Timestamp>), ApiError>> + Send {
        let answer = self.answer(Call::ListFolders, |account| Ok(account.folders()));
        let date = self.server().shared.date();
        async move { deliver(answer).await.map(|folders| (folders, date)) }
    }

    fn create_folder(&self, title: &str) -> impl Future<Output = Result<Folder, ApiError>> + Send {
        deliver(
            self.answer(Call::CreateFolder(title.to_owned()), |account| {
                account.create_folder(title)
            }),
        )
    }

    fn delete_folder(&self, id: FolderId) -> impl Future<Output = Result<(), ApiError>> + Send {
        deliver(self.answer(Call::DeleteFolder(id), |account| account.delete_folder(id)))
    }

    fn reorder_folders(
        &self,
        order: &[FolderPosition],
    ) -> impl Future<Output = Result<Vec<Folder>, ApiError>> + Send {
        deliver(
            self.answer(Call::ReorderFolders(order.to_vec()), |account| {
                Ok(account.reorder_folders(order))
            }),
        )
    }
}

impl TagsApi for FakeInstapaper {
    fn list_tags(&self) -> impl Future<Output = Result<Vec<Tag>, ApiError>> + Send {
        deliver(self.answer(Call::ListTags, |account| Ok(account.tags())))
    }

    fn create_tag(&self, name: &str) -> impl Future<Output = Result<Tag, ApiError>> + Send {
        deliver(self.answer(Call::CreateTag(name.to_owned()), |account| {
            account.create_tag(name)
        }))
    }

    fn rename_tag(
        &self,
        id: TagId,
        name: &str,
    ) -> impl Future<Output = Result<Tag, ApiError>> + Send {
        deliver(
            self.answer(Call::RenameTag(id, name.to_owned()), |account| {
                account.rename_tag(id, name)
            }),
        )
    }
}

impl HighlightsApi for FakeInstapaper {
    fn list_highlights(
        &self,
        bookmark: BookmarkId,
    ) -> impl Future<Output = Result<Vec<Highlight>, ApiError>> + Send {
        deliver(self.answer(Call::ListHighlights(bookmark), |account| {
            account.highlights_of(bookmark)
        }))
    }

    fn create_highlight(
        &self,
        bookmark: BookmarkId,
        request: &HighlightRequest,
    ) -> impl Future<Output = Result<Highlight, ApiError>> + Send {
        deliver(self.answer(
            Call::CreateHighlight(bookmark, request.clone()),
            |account| account.create_highlight(bookmark, request, true),
        ))
    }

    fn delete_highlight(
        &self,
        id: HighlightId,
    ) -> impl Future<Output = Result<(), ApiError>> + Send {
        deliver(self.answer(Call::DeleteHighlight(id), |account| {
            account.delete_highlight(id)
        }))
    }
}

// --- The server ---------------------------------------------------------------

/// Everything the clients share: the accounts, the tokens that open them, the
/// scripts and the record.
#[derive(Debug)]
struct Server {
    shared: Arc<Shared>,
    /// Never empty, and none is ever removed.
    accounts: Vec<Account>,
    tokens: Vec<Token>,
    connections: Vec<Secret>,
    refuse_next_connect: bool,
    calls: Vec<Call>,
    script: VecDeque<Step>,
    scripts: HashMap<Endpoint, VecDeque<Step>>,
    outage: Option<ApiError>,
    hooks: HashMap<Endpoint, VecDeque<Hook>>,
    holds: HashMap<Endpoint, VecDeque<Hold>>,
    /// Changes of other apps that the rules refused.
    refused_changes: usize,
}

/// A token, and the account it opens while it is accepted.
#[derive(Debug)]
struct Token {
    secret: Secret,
    /// The account's place in [`Server::accounts`].
    account: usize,
    accepted: bool,
}

impl Server {
    fn new() -> Self {
        let mut server = Self {
            shared: Arc::new(Shared::new()),
            accounts: Vec::new(),
            tokens: Vec::new(),
            connections: Vec::new(),
            refuse_next_connect: false,
            calls: Vec::new(),
            script: VecDeque::new(),
            scripts: HashMap::new(),
            outage: None,
            hooks: HashMap::new(),
            holds: HashMap::new(),
            refused_changes: 0,
        };
        let reader = User {
            id: UserId(42),
            username: "reader@example.com".to_owned(),
            premium: false,
        };
        server.add_account(reader, Secret::new(FakeInstapaper::TOKEN));
        server
    }

    fn add_account(&mut self, user: User, token: Secret) {
        let account = Account::new(user, Arc::clone(&self.shared));
        self.accounts.push(account);
        self.open_with(token, self.accounts.len() - 1);
    }

    /// Makes `token` open the account at `account`, and no other.
    fn open_with(&mut self, token: Secret, account: usize) {
        self.tokens.retain(|known| known.secret != token);
        self.tokens.push(Token {
            secret: token,
            account,
            accepted: true,
        });
    }

    fn accepts(&self, token: &Secret) -> bool {
        self.tokens
            .iter()
            .any(|known| known.accepted && known.secret == *token)
    }

    /// The account of `token`, even once revoked; the first one for a token
    /// the server never knew, whose calls get a 401 anyway.
    fn account_index(&self, token: &Secret) -> usize {
        self.tokens
            .iter()
            .find(|known| known.secret == *token)
            .map_or(0, |known| known.account)
    }

    fn account(&mut self, token: &Secret) -> &mut Account {
        let account = self.account_index(token);
        &mut self.accounts[account]
    }

    /// The step of a call to `endpoint`: the outage's failure, else the
    /// next step of the endpoint's script, else of the script of every
    /// endpoint, else an answer.
    fn next_step(&mut self, endpoint: Endpoint) -> Step {
        if let Some(error) = &self.outage {
            return Step::Fail(error.clone());
        }
        next(&mut self.scripts, endpoint)
            .or_else(|| self.script.pop_front())
            .unwrap_or(Step::Answer)
    }
}
