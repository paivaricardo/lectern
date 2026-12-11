// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The values of the Instapaper API v2, as its reference describes them
//! (<https://www.instapaper.com/developers/v2/reference> and the API's own
//! description, <https://www.instapaper.com/api/2/openapi.json>, read on
//! 2026-12-11).
//!
//! A response derives `Deserialize`, in the shape the server sends, and
//! `Serialize` too, so that a test or the fake can write it as JSON. A
//! request body derives `Serialize`, leaving out what is `None` or empty, so
//! the server applies its own default. A request with no serde is shaped by
//! its endpoint: [`ListRequest`] and [`SyncRequest`] go in the query string,
//! [`UploadRequest`] in a multipart form, and [`MoveTarget`] in a JSON body,
//! `{"section": ...}`.
//!
//! Reads are tolerant only where an odd value loses nothing: a missing or
//! `null` list of deleted ids, images or created tags reads as empty, and a
//! category that is missing, `null` or unknown reads as
//! [`Category::Article`]. The bookmarks of a page and the tags of a bookmark
//! are strict: a missing or `null` value there fails the read, which the
//! client reports as [`ApiError::InvalidResponse`](super::ApiError). Read
//! as empty, a page would end the pull and move its `since` forward, and the
//! tags, since the server wins, would wipe the local ones.
//!
//! Instants are `jiff::Timestamp`, sent and received as Unix seconds.

use std::fmt;

use jiff::Timestamp;
use serde::{Deserialize, Deserializer, Serialize};

/// Reads a missing or `null` value as its default: an empty list. Used with
/// `#[serde(default)]`, which covers the missing field.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

/// The id of an Instapaper account; stable, the one to keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UserId(pub i64);

/// The id of a bookmark, stable across requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BookmarkId(pub i64);

/// The id of a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FolderId(pub i64);

/// The id of a tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TagId(pub i64);

/// The id of a highlight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HighlightId(pub i64);

// --- Account ----------------------------------------------------------------

/// The account a token belongs to (`GET /me`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: UserId,
    /// Usually an e-mail address, but not always; for display only, as it
    /// can change.
    pub username: String,
    /// Whether the account has an active Premium subscription: uploads need
    /// one, and without it highlights are limited to five a month.
    pub premium: bool,
}

// --- Bookmarks --------------------------------------------------------------

/// A saved article, or a file or private content saved without a URL.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: BookmarkId,
    /// `None` for private content saved without a URL.
    pub url: Option<String>,
    pub title: Option<String>,
    /// The description supplied, or the article's opening text.
    pub description: Option<String>,
    /// The thumbnail's URL.
    pub image: Option<String>,
    pub progress: Progress,
    /// In the liked list; independent of `archived`.
    pub liked: bool,
    /// In the archive; independent of `liked`.
    pub archived: bool,
    /// When it was saved. Saving a URL again moves it to the top, with a new
    /// time.
    #[serde(with = "jiff::fmt::serde::timestamp::second::required")]
    pub time: Timestamp,
    /// When the article was published, when known.
    #[serde(default, with = "jiff::fmt::serde::timestamp::second::optional")]
    pub pubtime: Option<Timestamp>,
    pub author: Option<String>,
    /// The folder it is in; `None` in the home list.
    pub folder_id: Option<FolderId>,
    /// Strict: the pull replaces the local tags with these.
    pub tags: Vec<Tag>,
    /// Where private content came from, when it was not saved from a URL.
    pub private_source: Option<String>,
    #[serde(default)]
    pub category: Category,
}

/// How far through an article the reader has got.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    /// From 0.0 to 1.0: the top edge of the viewport, as a fraction of the
    /// article's length.
    pub percentage: f64,
    /// When that position was recorded. The server ignores an update older
    /// than the one it has.
    #[serde(with = "jiff::fmt::serde::timestamp::second::required")]
    pub timestamp: Timestamp,
}

/// What a bookmark is. The reference says to treat an unknown value as an
/// article, since more may be added: so does this type, and with a missing
/// or `null` value too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(from = "Option<i64>", into = "i64")]
pub enum Category {
    /// 0, and any value this type does not know, or none.
    #[default]
    Article,
    /// 1.
    Email,
    /// 2.
    Video,
    /// 3.
    Pdf,
    /// 4.
    Social,
    /// 5: an uploaded plain text file.
    Text,
    /// 6: an uploaded Markdown file.
    Markdown,
    /// 7: in `openapi.json`, not yet on the reference page.
    Chat,
}

impl From<i64> for Category {
    fn from(value: i64) -> Self {
        match value {
            1 => Self::Email,
            2 => Self::Video,
            3 => Self::Pdf,
            4 => Self::Social,
            5 => Self::Text,
            6 => Self::Markdown,
            7 => Self::Chat,
            _ => Self::Article,
        }
    }
}

impl From<Option<i64>> for Category {
    fn from(value: Option<i64>) -> Self {
        value.map_or(Self::Article, Self::from)
    }
}

impl From<Category> for i64 {
    fn from(category: Category) -> Self {
        match category {
            Category::Article => 0,
            Category::Email => 1,
            Category::Video => 2,
            Category::Pdf => 3,
            Category::Social => 4,
            Category::Text => 5,
            Category::Markdown => 6,
            Category::Chat => 7,
        }
    }
}

/// The list `GET /bookmarks` reads when it has no `since`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    /// The home list (`section=home`), the default.
    Home,
    /// `section=archive`.
    Archive,
    /// `section=liked`.
    Liked,
    /// One folder (`section=folder&folder_id=...`).
    Folder(FolderId),
    /// The bookmarks with a tag, by its name (`section=tag&tag=...`).
    Tag(String),
}

/// A page of one list (`GET /bookmarks` without `since`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRequest {
    pub section: Section,
    /// From 1 to 500; the server's default is 25.
    pub limit: u16,
    /// How many bookmarks to skip.
    pub offset: u64,
}

/// A page of everything that changed in the account (`GET /bookmarks` with
/// `since`), across every section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncRequest {
    /// Changes after this instant; at least one second after the epoch.
    pub since: Timestamp,
    /// From 1 to 500. A page holds up to `limit` bookmarks and deleted ids
    /// together.
    pub limit: u16,
    /// How many entries to skip: the bookmarks plus the deleted ids of the
    /// pages already read.
    pub offset: u64,
}

/// A page of one list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookmarkPage {
    /// Newest first. Strict: an empty page ends the listing.
    pub bookmarks: Vec<Bookmark>,
    /// The size of the whole list, not of this page.
    pub total: u64,
}

/// A page of changes: the bookmarks changed and the ids deleted since the
/// request's `since`. The last page holds fewer than `limit` entries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncPage {
    /// Strict: an empty page ends the pull and moves its `since` forward.
    pub bookmarks: Vec<Bookmark>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub deleted_ids: Vec<BookmarkId>,
    /// The changed bookmarks and the deleted ids, together, in all pages.
    pub total: u64,
}

/// A tag by name, in a new bookmark or an upload; a name that does not exist
/// yet is created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagName {
    pub name: String,
}

/// Save a bookmark (`POST /bookmarks`): a URL, or private content
/// (`content` with `private_source`, and no `url`). Saving a URL the account
/// already has updates that bookmark instead of making a second one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SaveRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Without it, the server looks the title up before it answers, which
    /// is slower.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<FolderId>,
    /// The server's default is `false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    /// `false` skips resolving redirects and canonicalizing the URL; the
    /// server's default is `true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canonicalize: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<TagName>,
    /// The article's full HTML, when Lectern already has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// A short label for where private content came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private_source: Option<String>,
}

/// Save a plain text or Markdown file (`POST /bookmarks/upload`, multipart,
/// Premium only). Uploading a file the account already has moves that
/// bookmark instead of making a second one.
///
/// The endpoint checks the file before sending it: its name ends in `.txt`
/// (sent as `text/plain`), `.md` or `.markdown` (`text/markdown`), and it is
/// at most 5 MB; else it returns `ApiError::UnsupportedUpload` or
/// `ApiError::UploadTooLarge`, and sends nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct UploadRequest {
    pub file_name: String,
    /// The file's bytes, in UTF-8.
    pub bytes: Vec<u8>,
    pub folder_id: Option<FolderId>,
    /// Ignored by the server when `folder_id` is sent.
    pub archived: Option<bool>,
    /// Sent as a JSON array in its own part.
    pub tags: Vec<TagName>,
}

impl fmt::Debug for UploadRequest {
    // The size, not the bytes: a log line has no room for 5 MB.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadRequest")
            .field("file_name", &self.file_name)
            .field("bytes", &self.bytes.len())
            .field("folder_id", &self.folder_id)
            .field("archived", &self.archived)
            .field("tags", &self.tags)
            .finish()
    }
}

/// Change a bookmark (`POST /bookmarks/{id}`); what is `None` stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct UpdateRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
}

/// Where `POST /bookmarks/{id}/move` puts a bookmark: its `section`,
/// `"home"`, `"archive"` or the folder's id as a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoveTarget {
    Home,
    Archive,
    Folder(FolderId),
}

/// Add and remove a bookmark's tags (`POST /bookmarks/{id}/tags`). At least
/// one of the two lists is not empty; removals apply before additions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TagsRequest {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_tags: Vec<TagRef>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_tags: Vec<TagIdRef>,
}

/// A tag to add: `{"id": 7}`, or `{"name": "Recipes"}`, created when no tag
/// has that name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TagRef {
    Id(TagId),
    Name(String),
}

/// A tag to remove, by id only: `{"id": 7}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TagIdRef {
    pub id: TagId,
}

/// A bookmark's tags after `POST /bookmarks/{id}/tags`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkTags {
    /// Only the tags this call created.
    #[serde(default, deserialize_with = "null_as_default")]
    pub created_tags: Vec<Tag>,
    /// The bookmark's whole list of tags. Strict: it replaces the local
    /// ones.
    pub tags: Vec<Tag>,
}

/// Options of the parse (`GET` or `POST /bookmarks/{id}/parse`). Without
/// `content` the endpoint sends a `GET`, with the options in the query
/// string (`use_cache=0`, `force=1`); with it, a `POST`, with this as the
/// JSON body. No Instaparser key: the use is personal (DEC-019).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ParseRequest {
    /// `false` bypasses the parser's cache; the server's default is to use
    /// it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_cache: Option<bool>,
    /// `true` parses again instead of serving a stored copy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
    /// HTML Lectern already has, parsed instead of fetching the URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

/// Instapaper's parse of a saved article.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedArticle {
    pub metadata: ArticleMetadata,
    pub content: ArticleContent,
}

/// What the page says about the article.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArticleMetadata {
    pub title: Option<String>,
    pub author: Option<ArticleAuthor>,
    #[serde(default, with = "jiff::fmt::serde::timestamp::second::optional")]
    pub pubtime: Option<Timestamp>,
    /// The lead image's URL.
    pub thumbnail: Option<String>,
    pub description: Option<String>,
    pub private_source: Option<String>,
    #[serde(default)]
    pub category: Category,
}

/// The byline of a parsed article.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArticleAuthor {
    pub name: String,
    /// The author's page, when the article links one.
    pub url: Option<String>,
}

/// The parsed article itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArticleContent {
    /// The article's HTML, in UTF-8, without scripts.
    pub body: Option<String>,
    /// The URLs of the images the body keeps.
    #[serde(default, deserialize_with = "null_as_default")]
    pub images: Vec<String>,
    pub words: Option<u64>,
    /// The page looked paywalled, so the body may be a preview.
    #[serde(default)]
    pub paywalled: bool,
    /// `"ltr"` or `"rtl"`.
    pub direction: Option<String>,
}

// --- Folders ----------------------------------------------------------------

/// A folder of the user's (`GET /folders`). The home list, the archive and
/// the liked list are sections, not folders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: FolderId,
    pub title: String,
    /// The title in a URL-safe form.
    pub slug: String,
    /// The sort key, ascending; gaps are normal.
    pub position: i64,
    /// Published on the user's public profile.
    pub public: bool,
    /// How many bookmarks it holds.
    pub count: u64,
}

/// One entry of `POST /folders/reorder`. A partial list is fine: the folders
/// left out keep their positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FolderPosition {
    pub folder_id: FolderId,
    pub position: i64,
}

// --- Tags -------------------------------------------------------------------

/// A tag (`GET /tags`), and an entry of a bookmark's `tags`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub id: TagId,
    /// As the user typed it.
    pub name: String,
    /// The name in a URL-safe form; a rename makes a new one.
    pub slug: String,
    /// How many bookmarks have it.
    pub count: u64,
}

// --- Highlights -------------------------------------------------------------

/// A passage the user marked in an article, with an optional note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Highlight {
    pub id: HighlightId,
    pub bookmark_id: BookmarkId,
    pub text: String,
    pub note: Option<String>,
    /// Which occurrence of `text` in the article's body it marks, from 0.
    pub position: u32,
    /// When it was created.
    #[serde(with = "jiff::fmt::serde::timestamp::second::required")]
    pub time: Timestamp,
}

/// A new highlight (`POST /bookmarks/{id}/highlights`). The same text at the
/// same position of the same bookmark is refused as a duplicate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HighlightRequest {
    /// Trimmed by the server; it cannot be empty.
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Which occurrence of `text` to mark, from 0; the server's default is 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bookmark as the reference shows it, of the given `category` (its
    /// JSON).
    fn bookmark_json(category: &str) -> String {
        format!(
            r#"{{
                "id": 12345,
                "url": "https://example.com/article",
                "title": "An Article",
                "description": null,
                "image": null,
                "progress": {{ "percentage": 0.42, "timestamp": 1755000000 }},
                "liked": false,
                "archived": true,
                "time": 1755000000,
                "pubtime": null,
                "author": null,
                "folder_id": 99,
                "tags": [{{ "id": 9, "name": "Recipes", "slug": "recipes", "count": 12, "baton": null }}],
                "private_source": null,
                "category": {category}
            }}"#
        )
    }

    #[test]
    fn bookmark_reads_the_reference_shape() -> Result<(), Box<dyn std::error::Error>> {
        let bookmark: Bookmark = serde_json::from_str(&bookmark_json("6"))?;
        assert_eq!(bookmark.id, BookmarkId(12345));
        assert_eq!(bookmark.time, Timestamp::from_second(1_755_000_000)?);
        assert_eq!(bookmark.progress.timestamp, bookmark.time);
        assert_eq!(bookmark.pubtime, None);
        assert_eq!(bookmark.folder_id, Some(FolderId(99)));
        assert_eq!(bookmark.tags.first().map(|tag| tag.id), Some(TagId(9)));
        assert_eq!(bookmark.category, Category::Markdown);
        Ok(())
    }

    #[test]
    fn unknown_category_is_an_article() -> Result<(), serde_json::Error> {
        let bookmark: Bookmark = serde_json::from_str(&bookmark_json("42"))?;
        assert_eq!(bookmark.category, Category::Article);
        Ok(())
    }

    #[test]
    fn odd_values_that_lose_nothing_do_not_fail_the_page() -> Result<(), serde_json::Error> {
        let bookmark: Bookmark = serde_json::from_str(&bookmark_json("null"))?;
        assert_eq!(bookmark.category, Category::Article);

        // A bookmark with no `category`, in a page whose `deleted_ids` is
        // `null`.
        let mut bookmark = serde_json::from_str::<serde_json::Value>(&bookmark_json("1"))?;
        if let Some(fields) = bookmark.as_object_mut() {
            fields.remove("category");
        }
        let page: SyncPage = serde_json::from_value(serde_json::json!({
            "bookmarks": [bookmark],
            "deleted_ids": null,
            "total": 1,
        }))?;
        assert_eq!(
            page.bookmarks.first().map(|bookmark| bookmark.category),
            Some(Category::Article)
        );
        assert!(page.deleted_ids.is_empty());

        let tags: BookmarkTags = serde_json::from_str(r#"{ "created_tags": null, "tags": [] }"#)?;
        assert!(tags.created_tags.is_empty());

        let content: ArticleContent = serde_json::from_str(r#"{ "body": null, "images": null }"#)?;
        assert!(content.images.is_empty());
        Ok(())
    }

    #[test]
    fn missing_or_null_bookmarks_and_tags_fail_the_read() -> Result<(), serde_json::Error> {
        for page in [r#"{ "bookmarks": null, "total": 0 }"#, r#"{ "total": 0 }"#] {
            assert!(
                serde_json::from_str::<BookmarkPage>(page).is_err(),
                "{page}"
            );
            assert!(serde_json::from_str::<SyncPage>(page).is_err(), "{page}");
        }

        for tags in [Some(serde_json::Value::Null), None] {
            let mut bookmark = serde_json::from_str::<serde_json::Value>(&bookmark_json("0"))?;
            if let Some(fields) = bookmark.as_object_mut() {
                match &tags {
                    Some(null) => fields.insert("tags".into(), null.clone()),
                    None => fields.remove("tags"),
                };
            }
            assert!(
                serde_json::from_value::<Bookmark>(bookmark).is_err(),
                "{tags:?}"
            );
        }

        for tags in [
            r#"{ "created_tags": [], "tags": null }"#,
            r#"{ "created_tags": [] }"#,
        ] {
            assert!(
                serde_json::from_str::<BookmarkTags>(tags).is_err(),
                "{tags}"
            );
        }
        Ok(())
    }

    #[test]
    fn tags_request_has_the_reference_shape() -> Result<(), serde_json::Error> {
        let request = TagsRequest {
            add_tags: vec![TagRef::Id(TagId(7)), TagRef::Name("Recipes".into())],
            remove_tags: vec![TagIdRef { id: TagId(8) }],
        };
        assert_eq!(
            serde_json::to_value(&request)?,
            serde_json::json!({
                "add_tags": [{ "id": 7 }, { "name": "Recipes" }],
                "remove_tags": [{ "id": 8 }],
            })
        );
        Ok(())
    }
}
