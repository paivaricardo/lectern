// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Instapaper API v2 (DEC-018), behind traits.
//!
//! One trait per resource of the reference (the account, bookmarks, folders,
//! tags and highlights) and [`InstapaperApi`], which joins the five, with a
//! blanket implementation. The real client (`client.rs`, TAR-039) implements
//! each trait in the resource's own file; the fake (`fake.rs`, TAR-044)
//! implements all five in memory for the tests. [`ApiConnector`] builds a
//! client from a token, so the facade can connect, reconnect and disconnect
//! the account at run time; both the real client and the fake have one.
//!
//! Each method returns a `Send` future, written `impl Future<Output = ...> +
//! Send`, and each trait needs `Send + Sync`: generic code over an
//! `A: InstapaperApi` can then be spawned on a multi-thread runtime, with no
//! boxing. An `impl` writes the methods as plain `async fn` (one that never
//! waits returns `std::future::ready(...)`). The traits are not
//! dyn-compatible, so their users are generic over them; the reasons are in
//! `plans/TAR-036.md`.
//!
//! Every request carries the token as `Authorization: Bearer`; the base URL
//! is <https://www.instapaper.com/api/2>.

pub mod account;
pub mod bookmarks;
pub mod client;
pub mod error;
#[cfg(any(test, feature = "testing"))]
pub mod fake;
pub mod folders;
pub mod highlights;
pub mod tags;
pub mod types;

use std::future::Future;

use jiff::Timestamp;

pub use self::error::ApiError;
use self::types::{
    Bookmark, BookmarkId, BookmarkPage, BookmarkTags, Folder, FolderId, FolderPosition, Highlight,
    HighlightId, HighlightRequest, ListRequest, MoveTarget, ParseRequest, ParsedArticle,
    SaveRequest, SyncPage, SyncRequest, Tag, TagId, TagsRequest, UpdateRequest, UploadRequest,
    User,
};
use crate::secrets::Secret;

/// The account (`/me`).
pub trait AccountApi: Send + Sync {
    /// `GET /me`: the account the token belongs to. It also checks a token:
    /// a bad one is [`ApiError::Unauthorized`].
    fn me(&self) -> impl Future<Output = Result<User, ApiError>> + Send;
}

/// The bookmarks (`/bookmarks`).
pub trait BookmarksApi: Send + Sync {
    /// `GET /bookmarks`: a page of one list.
    fn list_bookmarks(
        &self,
        request: &ListRequest,
    ) -> impl Future<Output = Result<BookmarkPage, ApiError>> + Send;

    /// `GET /bookmarks` with `since`: a page of the changes in the whole
    /// account, with the ids deleted.
    fn sync_bookmarks(
        &self,
        request: &SyncRequest,
    ) -> impl Future<Output = Result<SyncPage, ApiError>> + Send;

    /// `POST /bookmarks`: saves a URL or private content.
    fn save_bookmark(
        &self,
        request: &SaveRequest,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send;

    /// `POST /bookmarks/upload`: saves a plain text or Markdown file.
    fn upload_bookmark(
        &self,
        request: &UploadRequest,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send;

    /// `POST /bookmarks/{id}`: changes the title, the description or the
    /// progress.
    fn update_bookmark(
        &self,
        id: BookmarkId,
        request: &UpdateRequest,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send;

    /// `DELETE /bookmarks/{id}`: deletes it for good, which is not
    /// archiving.
    fn delete_bookmark(&self, id: BookmarkId) -> impl Future<Output = Result<(), ApiError>> + Send;

    /// `POST /bookmarks/{id}/move`: to the home list, the archive or a
    /// folder.
    fn move_bookmark(
        &self,
        id: BookmarkId,
        to: MoveTarget,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send;

    /// `POST /bookmarks/{id}/like`; liking a liked bookmark is fine.
    fn like_bookmark(
        &self,
        id: BookmarkId,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send;

    /// `DELETE /bookmarks/{id}/like`; unliking one that is not liked is
    /// fine.
    fn unlike_bookmark(
        &self,
        id: BookmarkId,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send;

    /// `POST /bookmarks/{id}/tags`: removes, then adds, tags.
    fn tag_bookmark(
        &self,
        id: BookmarkId,
        request: &TagsRequest,
    ) -> impl Future<Output = Result<BookmarkTags, ApiError>> + Send;

    /// `GET` or `POST /bookmarks/{id}/parse`: Instapaper's parse of the
    /// article (see [`ParseRequest`]).
    fn parse_bookmark(
        &self,
        id: BookmarkId,
        request: &ParseRequest,
    ) -> impl Future<Output = Result<ParsedArticle, ApiError>> + Send;
}

/// The folders (`/folders`). Renaming one has no endpoint.
pub trait FoldersApi: Send + Sync {
    /// `GET /folders`, in the user's order.
    fn list_folders(&self) -> impl Future<Output = Result<Vec<Folder>, ApiError>> + Send;

    /// [`list_folders`](Self::list_folders), with the server's time: the `Date`
    /// header of that answer, `None` when it has none or cannot be read.
    ///
    /// The pull asks the folders first in every cycle and takes from this time
    /// where the next one reads from (`sync/pull.rs`, TAR-082): the computer's
    /// clock may be far from the server's, and the server reads `since` by its
    /// own. The default has no time, and the pull then uses the computer's.
    fn list_folders_timed(
        &self,
    ) -> impl Future<Output = Result<(Vec<Folder>, Option<Timestamp>), ApiError>> + Send {
        async move { Ok((self.list_folders().await?, None)) }
    }

    /// `POST /folders`; a title the user already has is a 400.
    fn create_folder(&self, title: &str) -> impl Future<Output = Result<Folder, ApiError>> + Send;

    /// `DELETE /folders/{id}`: its bookmarks go back to the home list.
    fn delete_folder(&self, id: FolderId) -> impl Future<Output = Result<(), ApiError>> + Send;

    /// `POST /folders/reorder`: every folder, in the new order.
    fn reorder_folders(
        &self,
        order: &[FolderPosition],
    ) -> impl Future<Output = Result<Vec<Folder>, ApiError>> + Send;
}

/// The tags (`/tags`). Deleting one has no endpoint; putting tags on a
/// bookmark is [`BookmarksApi::tag_bookmark`].
pub trait TagsApi: Send + Sync {
    /// `GET /tags`.
    fn list_tags(&self) -> impl Future<Output = Result<Vec<Tag>, ApiError>> + Send;

    /// `POST /tags`; a name the user already has is a 400.
    fn create_tag(&self, name: &str) -> impl Future<Output = Result<Tag, ApiError>> + Send;

    /// `POST /tags/{id}`: renames it, with a new slug; a name the user
    /// already has is a 400.
    fn rename_tag(
        &self,
        id: TagId,
        name: &str,
    ) -> impl Future<Output = Result<Tag, ApiError>> + Send;
}

/// The highlights (`/bookmarks/{id}/highlights` and `/highlights`).
pub trait HighlightsApi: Send + Sync {
    /// `GET /bookmarks/{id}/highlights`.
    fn list_highlights(
        &self,
        bookmark: BookmarkId,
    ) -> impl Future<Output = Result<Vec<Highlight>, ApiError>> + Send;

    /// `POST /bookmarks/{id}/highlights`. Past a free account's monthly
    /// limit, [`ApiError::HighlightLimit`].
    fn create_highlight(
        &self,
        bookmark: BookmarkId,
        request: &HighlightRequest,
    ) -> impl Future<Output = Result<Highlight, ApiError>> + Send;

    /// `DELETE /highlights/{id}`.
    fn delete_highlight(
        &self,
        id: HighlightId,
    ) -> impl Future<Output = Result<(), ApiError>> + Send;
}

/// The whole API: what the sync engine and the facade hold, as a generic
/// `A: InstapaperApi`.
pub trait InstapaperApi: AccountApi + BookmarksApi + FoldersApi + TagsApi + HighlightsApi {}

impl<T> InstapaperApi for T where T: AccountApi + BookmarksApi + FoldersApi + TagsApi + HighlightsApi
{}

/// Builds an API client from a token.
///
/// The facade holds a connector, not a client: there is no client while no
/// account is connected, and each connection (a new token, or another
/// account) builds a new one. The connector keeps whatever every client
/// shares: the base URL and the HTTP client for the real one (`client.rs`,
/// TAR-039), the account in memory and its record of calls for the fake
/// (`fake.rs`, TAR-044).
///
/// The bound on [`Api`](Self::Api) is only `Send + Sync + 'static`, so the
/// real client can have a connector before it implements all five traits
/// (TAR-039 brings [`AccountApi`]; TAR-046 to TAR-049 bring the rest). A
/// caller bounds what it uses: `C::Api: AccountApi` for the account
/// (TAR-056), `C::Api: InstapaperApi` for the facade (TAR-060).
pub trait ApiConnector: Send + Sync {
    /// The client it builds.
    type Api: Send + Sync + 'static;

    /// A client that sends `token` with every request. It does not check
    /// the token, which is [`AccountApi::me`]'s job; it fails only when the
    /// client cannot be set up ([`ApiError::Setup`]).
    fn connect(&self, token: Secret) -> Result<Self::Api, ApiError>;
}
