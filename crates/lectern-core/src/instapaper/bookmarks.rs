// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! [`BookmarksApi`](super::BookmarksApi) for the client: list and sync,
//! save, upload, update, delete, move, like, tag and parse. Written by
//! TAR-046.
//!
//! The endpoints are the reference's
//! (<https://www.instapaper.com/developers/v2/reference/bookmarks>), on the
//! transport of `client.rs`. Two create something, the save and the upload,
//! and go as [`Retry::NotIdempotent`], whose doc says what a failed one
//! leaves on the server; the others do the same thing when sent twice.
//!
//! # What is refused before it is sent
//!
//! What the reference lists as a 400 goes to the server. What it forbids
//! without saying what happens, the client refuses, since the server might
//! accept it and do something else:
//!
//! - a page's `limit` outside 1 to [`PAGE_LIMIT`], and a `since` before 1;
//! - a progress that is not from 0 to 1, NaN included;
//! - private content with a `url`.
//!
//! Each is an [`ApiError::BadRequest`] whose message starts with `not sent:`,
//! the error the server gives for an argument it refuses. An upload has its
//! own two: [`ApiError::UnsupportedUpload`], for a name that does not end in
//! `.txt`, `.md` or `.markdown`, or has nothing before it, and
//! [`ApiError::UploadTooLarge`], over [`UPLOAD_LIMIT`]. Only the last part of
//! the name counts, and is sent: the folders before it stay here.
//!
//! # A page that cannot be read
//!
//! A page larger than the client reads, or with an entry it cannot read, is
//! [`ApiError::InvalidResponse`], which is not sent again. The caller can ask
//! for the same entries in smaller pages: the same `since` and `offset`,
//! which counts entries and not pages, with a smaller `limit`.
//!
//! # A bookmark that is gone
//!
//! On any of these endpoints, a bookmark the account no longer has is a 400:
//! [`ApiError::BadRequest`], or [`ApiError::ContentUnavailable`] on the
//! parse. It is the only 400 the reference lists for a delete, so there it
//! means that the bookmark is already deleted; the transport can cause it, by
//! sending again a delete that went through and came back as a 5xx.

use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

use reqwest::header::CONTENT_LENGTH;
use reqwest::multipart::{Form, Part};
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::client::{Client, Retry};
use super::types::{
    Bookmark, BookmarkId, BookmarkPage, BookmarkTags, ListRequest, MoveTarget, ParseRequest,
    ParsedArticle, SaveRequest, Section, SyncPage, SyncRequest, TagsRequest, UpdateRequest,
    UploadRequest,
};
use super::{ApiError, BookmarksApi};

/// The largest file an upload takes, in bytes. The reference says "5 MB",
/// with no count of bytes: this is the lower of its two readings (the other
/// is 5 × 1024 × 1024), so a file it lets through is within the limit under
/// both.
pub const UPLOAD_LIMIT: u64 = 5_000_000;

/// How long an upload may take, its answer included: five times any other
/// request, whose limit counts the sending of the body too. The largest file
/// then needs a line of some 135 kbit/s, and not of 670.
const UPLOAD_TIMEOUT: Duration = Duration::from_mins(5);

/// The most entries a page holds: the largest `limit` of a
/// [`ListRequest`] or a [`SyncRequest`].
pub const PAGE_LIMIT: u16 = 500;

impl BookmarksApi for Client {
    async fn list_bookmarks(&self, request: &ListRequest) -> Result<BookmarkPage, ApiError> {
        let (section, filter) = match &request.section {
            Section::Home => ("home", None),
            Section::Archive => ("archive", None),
            Section::Liked => ("liked", None),
            Section::Folder(id) => ("folder", Some(("folder_id", id.0.to_string()))),
            Section::Tag(name) => ("tag", Some(("tag", name.clone()))),
        };
        let mut query = vec![("section", section.to_owned())];
        query.extend(filter);
        self.page(query, request.limit, request.offset).await
    }

    async fn sync_bookmarks(&self, request: &SyncRequest) -> Result<SyncPage, ApiError> {
        let since = request.since.as_second();
        if since < 1 {
            // Taken for "no `since`", the server would answer the home list.
            return Err(refused("`since` is at least 1"));
        }
        let query = vec![("since", since.to_string())];
        self.page(query, request.limit, request.offset).await
    }

    async fn save_bookmark(&self, request: &SaveRequest) -> Result<Bookmark, ApiError> {
        if request.url.is_some() && request.private_source.is_some() {
            return Err(refused("private content has no `url`"));
        }
        self.post(&["bookmarks"], Retry::NotIdempotent, request)
            .await
    }

    /// Any 403 is [`ApiError::PremiumRequired`], since only its message would
    /// tell it from an application that is suspended or not approved; that
    /// one fails every other request, as [`ApiError::Forbidden`].
    ///
    /// Each attempt may take 300 s, for a slow line, so the call can take up
    /// to 1,290 s: only a 429 makes it send the file again, and it waits at
    /// most 30 s before each of the three retries. A file that did not arrive
    /// in that time fails with a timeout, and would fail again on the same
    /// line.
    async fn upload_bookmark(&self, request: &UploadRequest) -> Result<Bookmark, ApiError> {
        let file_name = base_name(&request.file_name);
        let content_type = content_type(file_name)?;
        if u64::try_from(request.bytes.len()).unwrap_or(u64::MAX) > UPLOAD_LIMIT {
            return Err(ApiError::UploadTooLarge {
                limit: UPLOAD_LIMIT,
            });
        }
        self.json(
            Method::POST,
            &["bookmarks", "upload"],
            Retry::NotIdempotent,
            |builder| {
                Ok(builder
                    .multipart(upload_form(request, file_name, content_type)?)
                    .timeout(UPLOAD_TIMEOUT))
            },
        )
        .await
        .map_err(|error| match error {
            ApiError::Forbidden { .. } => ApiError::PremiumRequired,
            error => error,
        })
    }

    async fn update_bookmark(
        &self,
        id: BookmarkId,
        request: &UpdateRequest,
    ) -> Result<Bookmark, ApiError> {
        if let Some(progress) = request.progress {
            // NaN is in no range.
            if !(0.0..=1.0).contains(&progress.percentage) {
                return Err(refused("the progress is from 0 to 1"));
            }
        }
        let path = ["bookmarks", &id.0.to_string()];
        self.post(&path, Retry::Idempotent, request).await
    }

    async fn delete_bookmark(&self, id: BookmarkId) -> Result<(), ApiError> {
        let path = ["bookmarks", &id.0.to_string()];
        self.empty(Method::DELETE, &path, Retry::Idempotent, Ok)
            .await
    }

    async fn move_bookmark(&self, id: BookmarkId, to: MoveTarget) -> Result<Bookmark, ApiError> {
        let section = match to {
            MoveTarget::Home => "home".to_owned(),
            MoveTarget::Archive => "archive".to_owned(),
            MoveTarget::Folder(id) => id.0.to_string(),
        };
        let path = ["bookmarks", &id.0.to_string(), "move"];
        self.post(&path, Retry::Idempotent, &MoveBody { section })
            .await
    }

    async fn like_bookmark(&self, id: BookmarkId) -> Result<Bookmark, ApiError> {
        let path = ["bookmarks", &id.0.to_string(), "like"];
        // RFC 9110, 8.6: a `POST` says that it has no body. reqwest does not.
        self.json(Method::POST, &path, Retry::Idempotent, |builder| {
            Ok(builder.header(CONTENT_LENGTH, 0))
        })
        .await
    }

    async fn unlike_bookmark(&self, id: BookmarkId) -> Result<Bookmark, ApiError> {
        let path = ["bookmarks", &id.0.to_string(), "like"];
        self.json(Method::DELETE, &path, Retry::Idempotent, Ok)
            .await
    }

    /// A tag created by a first attempt that came back as a 5xx is not in
    /// the `created_tags` of the second; `tags` always has it.
    async fn tag_bookmark(
        &self,
        id: BookmarkId,
        request: &TagsRequest,
    ) -> Result<BookmarkTags, ApiError> {
        let path = ["bookmarks", &id.0.to_string(), "tags"];
        self.post(&path, Retry::Idempotent, request).await
    }

    /// Any 400 is [`ApiError::ContentUnavailable`]: only its message would
    /// tell a bookmark the account does not have from an article with no
    /// readable text.
    ///
    /// A success may have no text either: `content.body` comes as the server
    /// sent it, and is `None` when it was `null` or missing, or may be blank.
    /// The caller treats each of these as "no text", as it does
    /// [`ApiError::ContentUnavailable`].
    async fn parse_bookmark(
        &self,
        id: BookmarkId,
        request: &ParseRequest,
    ) -> Result<ParsedArticle, ApiError> {
        let path = ["bookmarks", &id.0.to_string(), "parse"];
        let parsed = if request.content.is_some() {
            self.post(&path, Retry::Idempotent, request).await
        } else {
            // Only the values the reference gives: the others are the
            // server's defaults, and `force=0` might be read as a yes.
            let mut query = Vec::new();
            if request.use_cache == Some(false) {
                query.push(("use_cache", "0"));
            }
            if request.force == Some(true) {
                query.push(("force", "1"));
            }
            self.json(Method::GET, &path, Retry::Idempotent, |builder| {
                Ok(builder.query(&query))
            })
            .await
        };
        parsed.map_err(|error| match error {
            ApiError::BadRequest { .. } => ApiError::ContentUnavailable,
            error => error,
        })
    }
}

impl Client {
    /// `GET /bookmarks` with `query`: at most `limit` entries, after the
    /// first `offset`.
    async fn page<T: DeserializeOwned>(
        &self,
        mut query: Vec<(&'static str, String)>,
        limit: u16,
        offset: u64,
    ) -> Result<T, ApiError> {
        if !(1..=PAGE_LIMIT).contains(&limit) {
            // Cut to 500 in silence, a page would look like the last one.
            return Err(refused("a page's `limit` is from 1 to 500"));
        }
        query.push(("limit", limit.to_string()));
        query.push(("offset", offset.to_string()));
        self.json(Method::GET, &["bookmarks"], Retry::Idempotent, |builder| {
            Ok(builder.query(&query))
        })
        .await
    }
}

/// The body of `POST /bookmarks/{id}/move`.
#[derive(Serialize)]
struct MoveBody {
    section: String,
}

/// The error of a request the client does not send. `rule` is the one it
/// breaks, with none of its values.
fn refused(rule: &str) -> ApiError {
    ApiError::BadRequest {
        message: format!("not sent: {rule}"),
    }
}

/// The last part of a file's name: its folders are the user's, and stay here.
/// Both separators count, whatever the system, so a name that holds a
/// backslash, which Linux allows, loses what comes before it. The fake takes
/// the name of an upload with it too.
pub(super) fn base_name(file_name: &str) -> &str {
    file_name.rsplit(['/', '\\']).next().unwrap_or_default()
}

/// The `Content-Type` of a file to upload, from the extension of its name,
/// in any case.
fn content_type(file_name: &str) -> Result<&'static str, ApiError> {
    let extension = Path::new(file_name)
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("txt") => Ok("text/plain"),
        Some("md" | "markdown") => Ok("text/markdown"),
        _ => Err(ApiError::UnsupportedUpload),
    }
}

/// The form of an upload. The bytes are UTF-8, which the server takes for
/// granted when the part names no `charset`.
fn upload_form(
    request: &UploadRequest,
    file_name: &str,
    content_type: &str,
) -> Result<Form, ApiError> {
    // A line break in the name, which a file may have, would end the header
    // of the part.
    let file_name = file_name.replace(char::is_control, " ");
    let file = Part::bytes(request.bytes.clone())
        .file_name(file_name)
        .mime_str(content_type)
        .map_err(|_| ApiError::Setup)?;
    let mut form = Form::new().part("file", file);
    if let Some(folder) = request.folder_id {
        form = form.text("folder_id", folder.0.to_string());
    }
    // The reference gives `1` for yes; no is the server's default.
    if request.archived == Some(true) {
        form = form.text("archived", "1");
    }
    if !request.tags.is_empty() {
        let tags = serde_json::to_string(&request.tags).map_err(|_| ApiError::Setup)?;
        form = form.text("tags", tags);
    }
    Ok(form)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use jiff::Timestamp;
    use mockito::Server;
    use tokio::time::Instant;

    use super::*;
    use crate::instapaper::client::testing::{
        answer_all, assert_all, assert_hidden, client, error_body, expect_nothing, mock,
        paused_client, LogCapture, Sent, TestResult, FAKE_TOKEN,
    };
    use crate::instapaper::client::Connector;
    use crate::instapaper::fake::{FakeInstapaper, NewBookmark};
    use crate::instapaper::types::{
        ArticleAuthor, Category, FolderId, Progress, Tag, TagId, TagIdRef, TagName, TagRef,
    };
    use crate::instapaper::ApiConnector;
    use crate::net::RequestFailure;
    use crate::secrets::Secret;

    /// The bookmark every request but a page's is about.
    const ID: BookmarkId = BookmarkId(12345);

    /// A bookmark as the server writes it, with every field filled.
    const BOOKMARK: &str = r#"{
        "id": 12345,
        "url": "https://example.com/article",
        "title": "An Article",
        "description": "The opening lines.",
        "image": "https://example.com/image.jpg",
        "progress": {"percentage": 0.42, "timestamp": 1755000000},
        "liked": true,
        "archived": false,
        "time": 1755000001,
        "pubtime": 1705276800,
        "author": "Jane Doe",
        "folder_id": 99,
        "tags": [{"id": 9, "name": "Recipes", "slug": "recipes", "count": 12, "baton": null}],
        "private_source": null,
        "category": 2
    }"#;

    /// [`BOOKMARK`], read.
    fn bookmark() -> Result<Bookmark, jiff::Error> {
        Ok(Bookmark {
            id: ID,
            url: Some("https://example.com/article".to_owned()),
            title: Some("An Article".to_owned()),
            description: Some("The opening lines.".to_owned()),
            image: Some("https://example.com/image.jpg".to_owned()),
            progress: progress(0.42)?,
            liked: true,
            archived: false,
            time: Timestamp::from_second(1_755_000_001)?,
            pubtime: Some(Timestamp::from_second(1_705_276_800)?),
            author: Some("Jane Doe".to_owned()),
            folder_id: Some(FolderId(99)),
            tags: vec![recipes()],
            private_source: None,
            category: Category::Video,
        })
    }

    fn recipes() -> Tag {
        Tag {
            id: TagId(9),
            name: "Recipes".to_owned(),
            slug: "recipes".to_owned(),
            count: 12,
        }
    }

    fn progress(percentage: f64) -> Result<Progress, jiff::Error> {
        Ok(Progress {
            percentage,
            timestamp: Timestamp::from_second(1_755_000_000)?,
        })
    }

    fn names(names: &[&str]) -> Vec<TagName> {
        let tag = |&name: &&str| TagName {
            name: name.to_owned(),
        };
        names.iter().map(tag).collect()
    }

    fn upload(file_name: &str, bytes: &[u8]) -> UploadRequest {
        UploadRequest {
            file_name: file_name.to_owned(),
            bytes: bytes.to_vec(),
            folder_id: None,
            archived: None,
            tags: Vec::new(),
        }
    }

    fn list(section: Section, limit: u16) -> ListRequest {
        ListRequest {
            section,
            limit,
            offset: 0,
        }
    }

    fn sync(since: i64, limit: u16, offset: u64) -> Result<SyncRequest, jiff::Error> {
        Ok(SyncRequest {
            since: Timestamp::from_second(since)?,
            limit,
            offset,
        })
    }

    fn is_not_sent<T>(result: &Result<T, ApiError>) -> bool {
        matches!(result, Err(ApiError::BadRequest { message }) if message.starts_with("not sent: "))
    }

    // --- List ---------------------------------------------------------------

    #[tokio::test]
    async fn a_list_asks_for_a_page_of_its_section() -> TestResult {
        let mut server = Server::new_async().await;
        for (section, query) in [
            (Section::Home, "section=home"),
            (Section::Archive, "section=archive"),
            (Section::Liked, "section=liked"),
            (Section::Folder(FolderId(99)), "section=folder&folder_id=99"),
            (
                Section::Tag("C++ & é".to_owned()),
                "section=tag&tag=C%2B%2B+%26+%C3%A9",
            ),
        ] {
            let target = format!("/bookmarks?{query}&limit=25&offset=50");
            let mock = mock(&mut server, "GET", &target, "")
                .with_body(format!(r#"{{"bookmarks": [{BOOKMARK}], "total": 214}}"#))
                .create_async()
                .await;

            let request = ListRequest {
                section,
                limit: 25,
                offset: 50,
            };
            let page = client(&server)?.list_bookmarks(&request).await;

            mock.assert_async().await;
            assert_eq!(
                page?,
                BookmarkPage {
                    bookmarks: vec![bookmark()?],
                    total: 214,
                }
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_list_of_a_folder_that_is_gone_is_a_bad_request() -> TestResult {
        let mut server = Server::new_async().await;
        let target = "/bookmarks?section=folder&folder_id=7&limit=25&offset=0";
        let mock = mock(&mut server, "GET", target, "")
            .with_status(400)
            .with_body(error_body(400, "Invalid or missing folder_id"))
            .create_async()
            .await;

        let request = list(Section::Folder(FolderId(7)), 25);
        let result = client(&server)?.list_bookmarks(&request).await;

        mock.assert_async().await;
        assert_eq!(
            result,
            Err(ApiError::BadRequest {
                message: "Invalid or missing folder_id".to_owned(),
            })
        );
        Ok(())
    }

    // --- Sync ---------------------------------------------------------------

    #[tokio::test]
    async fn a_sync_asks_for_a_page_of_the_changes() -> TestResult {
        let mut server = Server::new_async().await;
        let target = "/bookmarks?since=1755000000&limit=500&offset=1000";
        let mock = mock(&mut server, "GET", target, "")
            .with_body(format!(
                r#"{{"bookmarks": [{BOOKMARK}], "deleted_ids": [12346, 12347], "total": 1003}}"#
            ))
            .create_async()
            .await;

        // The API takes whole seconds: the fraction is left out, so the page
        // holds the whole of that second.
        let request = SyncRequest {
            since: Timestamp::new(1_755_000_000, 900_000_000)?,
            limit: 500,
            offset: 1000,
        };
        let page = client(&server)?.sync_bookmarks(&request).await;

        mock.assert_async().await;
        assert_eq!(
            page?,
            SyncPage {
                bookmarks: vec![bookmark()?],
                deleted_ids: vec![BookmarkId(12346), BookmarkId(12347)],
                total: 1003,
            }
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_sync_with_a_bad_token_is_unauthorized() -> TestResult {
        let mut server = Server::new_async().await;
        let target = "/bookmarks?since=1&limit=1&offset=0";
        let mock = mock(&mut server, "GET", target, "")
            .with_status(401)
            .with_body(error_body(401, "Authentication failed"))
            .create_async()
            .await;

        let result = client(&server)?.sync_bookmarks(&sync(1, 1, 0)?).await;

        mock.assert_async().await;
        assert_eq!(result, Err(ApiError::Unauthorized));
        Ok(())
    }

    #[tokio::test]
    async fn a_page_that_cannot_be_read_can_be_asked_for_in_smaller_ones() -> TestResult {
        let mut server = Server::new_async().await;
        // One entry of the page has no title and no tags: the whole page is
        // lost.
        let whole = mock(
            &mut server,
            "GET",
            "/bookmarks?since=1755000000&limit=500&offset=500",
            "",
        )
        .with_body(format!(
            r#"{{"bookmarks": [{BOOKMARK}, {{"id": 1}}], "deleted_ids": [], "total": 502}}"#
        ))
        .create_async()
        .await;
        let smaller = mock(
            &mut server,
            "GET",
            "/bookmarks?since=1755000000&limit=1&offset=500",
            "",
        )
        .with_body(format!(
            r#"{{"bookmarks": [{BOOKMARK}], "deleted_ids": [], "total": 502}}"#
        ))
        .create_async()
        .await;

        let client = client(&server)?;
        let unreadable = client.sync_bookmarks(&sync(1_755_000_000, 500, 500)?).await;
        let page = client.sync_bookmarks(&sync(1_755_000_000, 1, 500)?).await;

        // The client did not ask for the first page again by itself.
        whole.assert_async().await;
        smaller.assert_async().await;
        assert_eq!(unreadable, Err(ApiError::InvalidResponse));
        assert_eq!(page?.bookmarks, [bookmark()?]);
        Ok(())
    }

    #[tokio::test]
    async fn a_page_with_a_limit_the_api_does_not_take_is_not_sent() -> TestResult {
        let mut server = Server::new_async().await;
        let nothing = expect_nothing(&mut server).await;
        let client = client(&server)?;
        for limit in [0, 501, u16::MAX] {
            let listed = client.list_bookmarks(&list(Section::Home, limit)).await;
            assert!(is_not_sent(&listed), "{limit}: {listed:?}");
            let synced = client.sync_bookmarks(&sync(1, limit, 0)?).await;
            assert!(is_not_sent(&synced), "{limit}: {synced:?}");
        }
        assert_all(&nothing).await;
        Ok(())
    }

    #[tokio::test]
    async fn a_sync_since_the_epoch_or_before_is_not_sent() -> TestResult {
        let mut server = Server::new_async().await;
        let nothing = expect_nothing(&mut server).await;
        let client = client(&server)?;
        for since in [
            Timestamp::UNIX_EPOCH,
            Timestamp::new(0, 999_999_999)?,
            Timestamp::from_second(-1)?,
        ] {
            let request = SyncRequest {
                since,
                limit: 500,
                offset: 0,
            };
            let synced = client.sync_bookmarks(&request).await;
            assert!(is_not_sent(&synced), "{since}: {synced:?}");
        }
        assert_all(&nothing).await;
        Ok(())
    }

    // --- Save ---------------------------------------------------------------

    #[tokio::test]
    async fn a_save_sends_only_what_it_names() -> TestResult {
        let mut server = Server::new_async().await;
        for (request, body) in [
            (
                SaveRequest {
                    url: Some("https://example.com/article".to_owned()),
                    ..SaveRequest::default()
                },
                r#"{"url":"https://example.com/article"}"#,
            ),
            (
                SaveRequest {
                    url: Some("https://example.com/article".to_owned()),
                    title: Some("An Article".to_owned()),
                    description: Some("The opening lines.".to_owned()),
                    folder_id: Some(FolderId(99)),
                    archived: Some(true),
                    canonicalize: Some(false),
                    tags: names(&["Recipes", "Work"]),
                    content: Some("<p>The article.</p>".to_owned()),
                    private_source: None,
                },
                concat!(
                    r#"{"url":"https://example.com/article","title":"An Article","#,
                    r#""description":"The opening lines.","folder_id":99,"archived":true,"#,
                    r#""canonicalize":false,"tags":[{"name":"Recipes"},{"name":"Work"}],"#,
                    r#""content":"<p>The article.</p>"}"#,
                ),
            ),
            (
                SaveRequest {
                    title: Some("A Letter".to_owned()),
                    content: Some("<p>Dear reader</p>".to_owned()),
                    private_source: Some("Lectern".to_owned()),
                    ..SaveRequest::default()
                },
                concat!(
                    r#"{"title":"A Letter","content":"<p>Dear reader</p>","#,
                    r#""private_source":"Lectern"}"#,
                ),
            ),
        ] {
            let mock = mock(&mut server, "POST", "/bookmarks", body)
                .with_body(BOOKMARK)
                .create_async()
                .await;

            let saved = client(&server)?.save_bookmark(&request).await;

            mock.assert_async().await;
            assert_eq!(saved?, bookmark()?);
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_save_of_an_invalid_url_is_a_bad_request() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = mock(&mut server, "POST", "/bookmarks", r#"{"url":"article"}"#)
            .with_status(400)
            .with_body(error_body(400, "Invalid URL specified"))
            .create_async()
            .await;

        let request = SaveRequest {
            url: Some("article".to_owned()),
            ..SaveRequest::default()
        };
        let result = client(&server)?.save_bookmark(&request).await;

        mock.assert_async().await;
        let error = result.err().ok_or("the server took it")?;
        assert_eq!(
            error,
            ApiError::BadRequest {
                message: "Invalid URL specified".to_owned(),
            }
        );
        assert_eq!(
            error.to_string(),
            "the request to Instapaper was refused as invalid: Invalid URL specified"
        );
        Ok(())
    }

    #[tokio::test]
    async fn private_content_with_a_url_is_not_sent() -> TestResult {
        let mut server = Server::new_async().await;
        let nothing = expect_nothing(&mut server).await;
        let request = SaveRequest {
            url: Some("https://example.com/article".to_owned()),
            content: Some("<p>Dear reader</p>".to_owned()),
            private_source: Some("Lectern".to_owned()),
            ..SaveRequest::default()
        };
        let result = client(&server)?.save_bookmark(&request).await;
        assert!(is_not_sent(&result), "{result:?}");
        assert_all(&nothing).await;
        // The log does not say that the server refused it.
        let error = result.err().ok_or("the client took it")?;
        assert_eq!(
            error.to_string(),
            "the request to Instapaper was refused as invalid: \
             not sent: private content has no `url`"
        );
        Ok(())
    }

    // --- Upload -------------------------------------------------------------

    /// Uploads `request` to a server that keeps the form and answers
    /// `status` and `body`. The form comes back with `BOUNDARY` in place of
    /// the one reqwest draws for each, and its CRLFs as line feeds.
    async fn upload_to_server(
        request: &UploadRequest,
        status: usize,
        body: &str,
    ) -> Result<(String, Result<Bookmark, ApiError>), Box<dyn std::error::Error>> {
        let mut server = Server::new_async().await;
        let sent = Arc::new(Mutex::new(String::new()));
        let kept = Arc::clone(&sent);
        let mock = server
            .mock("POST", "/api/2/bookmarks/upload")
            .match_request(move |request| {
                let content_type = request
                    .header("content-type")
                    .first()
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or_default();
                let form = request.utf8_lossy_body().unwrap_or_default();
                if let Some(boundary) = content_type.strip_prefix("multipart/form-data; boundary=")
                {
                    *kept.lock().unwrap_or_else(PoisonError::into_inner) =
                        form.replace(boundary, "BOUNDARY").replace("\r\n", "\n");
                }
                true
            })
            .with_status(status)
            .with_body(body)
            .expect(1)
            .create_async()
            .await;

        let result = client(&server)?.upload_bookmark(request).await;

        mock.assert_async().await;
        let sent = sent.lock().unwrap_or_else(PoisonError::into_inner).clone();
        Ok((sent, result))
    }

    #[tokio::test]
    async fn an_upload_sends_the_file_in_a_form() -> TestResult {
        let request = UploadRequest {
            folder_id: Some(FolderId(99)),
            archived: Some(true),
            tags: names(&["Recipes", "Work"]),
            ..upload("notes.md", "# Notes\n\nCafé.".as_bytes())
        };
        let (sent, saved) = upload_to_server(&request, 200, BOOKMARK).await?;
        assert_eq!(saved?, bookmark()?);
        let form = concat!(
            "--BOUNDARY\n",
            "Content-Disposition: form-data; name=\"file\"; filename=\"notes.md\"\n",
            "Content-Type: text/markdown\n",
            "\n",
            "# Notes\n\nCafé.\n",
            "--BOUNDARY\n",
            "Content-Disposition: form-data; name=\"folder_id\"\n",
            "\n",
            "99\n",
            "--BOUNDARY\n",
            "Content-Disposition: form-data; name=\"archived\"\n",
            "\n",
            "1\n",
            "--BOUNDARY\n",
            "Content-Disposition: form-data; name=\"tags\"\n",
            "\n",
            "[{\"name\":\"Recipes\"},{\"name\":\"Work\"}]\n",
            "--BOUNDARY--\n",
        );
        assert_eq!(sent, form);

        // Only the file, when nothing else is asked for: not archived is the
        // server's default.
        let request = UploadRequest {
            archived: Some(false),
            ..upload("todo.txt", b"Milk")
        };
        let (sent, saved) = upload_to_server(&request, 200, BOOKMARK).await?;
        assert_eq!(saved?, bookmark()?);
        let form = concat!(
            "--BOUNDARY\n",
            "Content-Disposition: form-data; name=\"file\"; filename=\"todo.txt\"\n",
            "Content-Type: text/plain\n",
            "\n",
            "Milk\n",
            "--BOUNDARY--\n",
        );
        assert_eq!(sent, form);
        Ok(())
    }

    #[tokio::test]
    async fn a_line_break_in_a_file_name_does_not_end_its_header() -> TestResult {
        let request = upload("my \"notes\"\r\nX-Other: 1\0.md", b"Text");
        let (sent, saved) = upload_to_server(&request, 200, BOOKMARK).await?;
        assert_eq!(saved?, bookmark()?);
        let header = concat!(
            "Content-Disposition: form-data; name=\"file\"; ",
            "filename=\"my \\\"notes\\\"  X-Other: 1 .md\"\n",
        );
        assert!(sent.contains(header), "{sent:?}");
        Ok(())
    }

    #[tokio::test]
    async fn the_folders_of_a_file_are_not_sent() -> TestResult {
        for file_name in [
            "my-folder/notes.md",
            "/home/reader/my-folder/notes.md",
            "../my-folder/../notes.md",
            r"C:\my-folder\notes.md",
            r"my-folder/a\notes.md",
        ] {
            let request = upload(file_name, b"Text");
            let (sent, saved) = upload_to_server(&request, 200, BOOKMARK).await?;
            assert_eq!(saved?, bookmark()?);
            assert!(sent.contains("filename=\"notes.md\"\n"), "{sent}");
        }
        // With nothing after the last separator, there is no name.
        let mut server = Server::new_async().await;
        let nothing = expect_nothing(&mut server).await;
        let client = client(&server)?;
        for file_name in ["notes.md/", r"notes.md\", "my-folder/.md", "/", ".."] {
            let result = client.upload_bookmark(&upload(file_name, b"Text")).await;
            assert_eq!(result, Err(ApiError::UnsupportedUpload), "{file_name}");
        }
        assert_all(&nothing).await;
        Ok(())
    }

    #[test]
    fn the_type_of_an_upload_is_its_names_extension() {
        for (file_name, expected) in [
            ("todo.txt", Ok("text/plain")),
            ("TODO.TXT", Ok("text/plain")),
            ("notes.md", Ok("text/markdown")),
            ("notes.Markdown", Ok("text/markdown")),
            ("paper.pdf.md", Ok("text/markdown")),
            ("paper.pdf", Err(ApiError::UnsupportedUpload)),
            ("notes.md.pdf", Err(ApiError::UnsupportedUpload)),
            ("notes", Err(ApiError::UnsupportedUpload)),
            ("notes.", Err(ApiError::UnsupportedUpload)),
            ("md", Err(ApiError::UnsupportedUpload)),
            (".md", Err(ApiError::UnsupportedUpload)),
            ("", Err(ApiError::UnsupportedUpload)),
        ] {
            assert_eq!(content_type(file_name), expected, "{file_name}");
        }
    }

    #[tokio::test]
    async fn a_file_the_api_does_not_take_is_not_sent() -> TestResult {
        let mut server = Server::new_async().await;
        let nothing = expect_nothing(&mut server).await;
        let client = client(&server)?;
        // The kind comes before the size: a smaller PDF would not do either.
        let large = vec![b'a'; 5_000_001];
        for (file_name, bytes) in [
            ("paper.pdf", &b"Text"[..]),
            ("", b"Text"),
            ("a.pdf", &large),
        ] {
            let result = client.upload_bookmark(&upload(file_name, bytes)).await;
            assert_eq!(result, Err(ApiError::UnsupportedUpload), "{file_name}");
        }
        assert_eq!(
            client.upload_bookmark(&upload("large.txt", &large)).await,
            Err(ApiError::UploadTooLarge { limit: 5_000_000 })
        );
        assert_all(&nothing).await;
        Ok(())
    }

    #[tokio::test]
    async fn a_file_of_exactly_the_limit_is_sent() -> TestResult {
        let request = upload("large.txt", &vec![b'a'; 5_000_000]);
        let (sent, saved) = upload_to_server(&request, 200, BOOKMARK).await?;
        assert_eq!(saved?, bookmark()?);
        // Not `assert_eq`, which would print it.
        assert!(sent.contains(&"a".repeat(5_000_000)));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn an_upload_has_longer_to_finish_than_a_save() -> TestResult {
        // The kernel accepts the connections into the backlog, and nobody
        // ever reads them; the paused clock jumps to each timeout.
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let client = Connector::with_base_url(&format!("http://{}", listener.local_addr()?))?
            .connect(Secret::new(FAKE_TOKEN))?;
        let never = Duration::from_secs(3600);

        let start = Instant::now();
        let file = upload("notes.md", b"Text");
        let uploaded = tokio::time::timeout(never, client.upload_bookmark(&file)).await?;
        assert_eq!(uploaded, Err(ApiError::Network(RequestFailure::Timeout)));
        assert_eq!(start.elapsed(), Duration::from_secs(300));

        let start = Instant::now();
        let request = SaveRequest::default();
        let saved = tokio::time::timeout(never, client.save_bookmark(&request)).await?;
        assert_eq!(saved, Err(ApiError::Network(RequestFailure::Timeout)));
        assert_eq!(start.elapsed(), Duration::from_secs(60));
        drop(listener);
        Ok(())
    }

    #[tokio::test]
    async fn the_bytes_of_a_file_are_sent_as_they_are() -> TestResult {
        // Not UTF-8, with a line break of each kind: the server judges them.
        let bytes = b"\xff\xfe\r\n\x00caf\xe9\n";
        let mut server = Server::new_async().await;
        let mock = server
            .mock("POST", "/api/2/bookmarks/upload")
            .match_request(move |request| {
                // The file ends at the line break before the boundary.
                let part = [b"\r\n\r\n", &bytes[..], b"\r\n--"].concat();
                let matches = |form: &Vec<u8>| form.windows(part.len()).any(|here| here == part);
                request.body().is_ok_and(matches)
            })
            .with_body(BOOKMARK)
            .expect(1)
            .create_async()
            .await;

        let uploaded = client(&server)?
            .upload_bookmark(&upload("notes.txt", bytes))
            .await;

        mock.assert_async().await;
        assert_eq!(uploaded?, bookmark()?);
        Ok(())
    }

    /// The 401 above all: it is what stops the queue and asks for the token.
    #[tokio::test]
    async fn every_other_error_of_an_upload_stays_as_it_is() -> TestResult {
        let mut server = Server::new_async().await;
        for (status, expected) in [
            (401, ApiError::Unauthorized),
            (402, ApiError::QuotaExhausted),
            (404, ApiError::NotFound),
            (413, ApiError::UnexpectedStatus { status: 413 }),
            (429, rate_limited()),
        ] {
            let mock = server
                .mock("POST", "/api/2/bookmarks/upload")
                .with_status(status)
                .with_header("retry-after", "60")
                .with_body(error_body(403, "Premium account required"))
                .expect(1)
                .create_async()
                .await;

            let result = client(&server)?
                .upload_bookmark(&upload("notes.md", b"Text"))
                .await;

            mock.assert_async().await;
            assert_eq!(result, Err(expected), "{status}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn an_upload_without_premium_says_so() -> TestResult {
        // Whatever the message: the status decides.
        for message in ["Premium account required", "Subscribe first", ""] {
            let request = upload("notes.md", b"Text");
            let (_, result) = upload_to_server(&request, 403, &error_body(403, message)).await?;
            assert_eq!(result, Err(ApiError::PremiumRequired));
        }
        let (_, result) = upload_to_server(
            &upload("empty.txt", b""),
            400,
            &error_body(400, "File is empty or is not valid text"),
        )
        .await?;
        assert_eq!(
            result,
            Err(ApiError::BadRequest {
                message: "File is empty or is not valid text".to_owned(),
            })
        );
        Ok(())
    }

    // --- Update -------------------------------------------------------------

    #[tokio::test]
    async fn an_update_sends_only_what_changes() -> TestResult {
        let mut server = Server::new_async().await;
        for (request, body) in [
            (
                UpdateRequest {
                    title: Some("A New Title".to_owned()),
                    description: Some(String::new()),
                    progress: None,
                },
                r#"{"title":"A New Title","description":""}"#,
            ),
            (
                UpdateRequest {
                    progress: Some(progress(0.5)?),
                    ..UpdateRequest::default()
                },
                r#"{"progress":{"percentage":0.5,"timestamp":1755000000}}"#,
            ),
            (
                UpdateRequest {
                    progress: Some(progress(0.0)?),
                    ..UpdateRequest::default()
                },
                r#"{"progress":{"percentage":0.0,"timestamp":1755000000}}"#,
            ),
            (
                UpdateRequest {
                    progress: Some(progress(1.0)?),
                    ..UpdateRequest::default()
                },
                r#"{"progress":{"percentage":1.0,"timestamp":1755000000}}"#,
            ),
        ] {
            let mock = mock(&mut server, "POST", "/bookmarks/12345", body)
                .with_body(BOOKMARK)
                .create_async()
                .await;

            let updated = client(&server)?.update_bookmark(ID, &request).await;

            mock.assert_async().await;
            assert_eq!(updated?, bookmark()?);
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_progress_outside_0_to_1_is_not_sent() -> TestResult {
        let mut server = Server::new_async().await;
        let nothing = expect_nothing(&mut server).await;
        let client = client(&server)?;
        for percentage in [
            -0.01,
            1.000_001,
            42.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let request = UpdateRequest {
                progress: Some(progress(percentage)?),
                ..UpdateRequest::default()
            };
            let result = client.update_bookmark(ID, &request).await;
            assert!(is_not_sent(&result), "{percentage}: {result:?}");
        }
        assert_all(&nothing).await;
        Ok(())
    }

    // --- Delete -------------------------------------------------------------

    #[tokio::test]
    async fn a_delete_reads_no_answer() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = mock(&mut server, "DELETE", "/bookmarks/12345", "")
            .create_async()
            .await;

        let result = client(&server)?.delete_bookmark(ID).await;

        mock.assert_async().await;
        assert_eq!(result, Ok(()));
        Ok(())
    }

    // --- Move ---------------------------------------------------------------

    #[tokio::test]
    async fn a_move_names_the_section_or_the_folder() -> TestResult {
        let mut server = Server::new_async().await;
        for (target, body) in [
            (MoveTarget::Home, r#"{"section":"home"}"#),
            (MoveTarget::Archive, r#"{"section":"archive"}"#),
            (MoveTarget::Folder(FolderId(99)), r#"{"section":"99"}"#),
        ] {
            let mock = mock(&mut server, "POST", "/bookmarks/12345/move", body)
                .with_body(BOOKMARK)
                .create_async()
                .await;

            let moved = client(&server)?.move_bookmark(ID, target).await;

            mock.assert_async().await;
            assert_eq!(moved?, bookmark()?);
        }
        Ok(())
    }

    // --- Like ---------------------------------------------------------------

    #[tokio::test]
    async fn a_like_posts_and_an_unlike_deletes() -> TestResult {
        let mut server = Server::new_async().await;
        // A `POST` without a body says so: some servers refuse one that does
        // not (411).
        let liked = mock(&mut server, "POST", "/bookmarks/12345/like", "")
            .match_header("content-length", "0")
            .with_body(BOOKMARK)
            .create_async()
            .await;
        let unliked = mock(&mut server, "DELETE", "/bookmarks/12345/like", "")
            .with_body(BOOKMARK)
            .create_async()
            .await;

        let client = client(&server)?;
        let like = client.like_bookmark(ID).await;
        liked.assert_async().await;
        let unlike = client.unlike_bookmark(ID).await;
        unliked.assert_async().await;

        assert_eq!(like?, bookmark()?);
        assert_eq!(unlike?, bookmark()?);
        Ok(())
    }

    // --- Tags ---------------------------------------------------------------

    #[tokio::test]
    async fn a_bookmarks_tags_are_added_and_removed() -> TestResult {
        let mut server = Server::new_async().await;
        let body = r#"{"add_tags":[{"id":7},{"name":"Recipes"}],"remove_tags":[{"id":8}]}"#;
        let mock = mock(&mut server, "POST", "/bookmarks/12345/tags", body)
            .with_body(
                r#"{
                    "created_tags": [
                        {"id": 9, "name": "Recipes", "slug": "recipes", "count": 12, "baton": null}
                    ],
                    "tags": [
                        {"id": 7, "name": "Work", "slug": "work", "count": 3},
                        {"id": 9, "name": "Recipes", "slug": "recipes", "count": 12}
                    ]
                }"#,
            )
            .create_async()
            .await;

        let request = TagsRequest {
            add_tags: vec![TagRef::Id(TagId(7)), TagRef::Name("Recipes".to_owned())],
            remove_tags: vec![TagIdRef { id: TagId(8) }],
        };
        let tags = client(&server)?.tag_bookmark(ID, &request).await;

        mock.assert_async().await;
        let work = Tag {
            id: TagId(7),
            name: "Work".to_owned(),
            slug: "work".to_owned(),
            count: 3,
        };
        assert_eq!(
            tags?,
            BookmarkTags {
                created_tags: vec![recipes()],
                tags: vec![work, recipes()],
            }
        );
        Ok(())
    }

    // --- Parse --------------------------------------------------------------

    const PARSED: &str = r#"{
        "metadata": {
            "title": "An Article",
            "author": {"name": "Jane Doe", "url": null},
            "pubtime": 1705276800,
            "thumbnail": "https://example.com/image.jpg",
            "description": "The opening lines.",
            "private_source": null,
            "category": 0
        },
        "content": {
            "body": "<p>The article.</p>",
            "images": ["https://example.com/image.jpg"],
            "words": 2,
            "paywalled": false,
            "direction": "ltr"
        }
    }"#;

    /// The error of a 429 that asks for a wait of 60 s: longer than the
    /// transport waits, so the request is not sent again.
    fn rate_limited() -> ApiError {
        ApiError::RateLimited {
            retry_after: Some(Duration::from_mins(1)),
        }
    }

    /// Checks the parts of [`PARSED`] no type test covers.
    fn assert_parsed(parsed: &ParsedArticle) {
        assert_eq!(parsed.metadata.title.as_deref(), Some("An Article"));
        assert_eq!(
            parsed.metadata.author,
            Some(ArticleAuthor {
                name: "Jane Doe".to_owned(),
                url: None,
            })
        );
        assert_eq!(parsed.content.body.as_deref(), Some("<p>The article.</p>"));
        assert_eq!(parsed.content.images, ["https://example.com/image.jpg"]);
        assert_eq!(parsed.content.words, Some(2));
    }

    #[tokio::test]
    async fn a_parse_is_read_with_the_options_the_reference_gives() -> TestResult {
        let mut server = Server::new_async().await;
        for (use_cache, force, query) in [
            (None, None, ""),
            // The server's defaults are left out.
            (Some(true), Some(false), ""),
            (Some(false), None, "?use_cache=0"),
            (None, Some(true), "?force=1"),
            (Some(false), Some(true), "?use_cache=0&force=1"),
        ] {
            let target = format!("/bookmarks/12345/parse{query}");
            let mock = mock(&mut server, "GET", &target, "")
                .with_body(PARSED)
                .create_async()
                .await;

            let request = ParseRequest {
                use_cache,
                force,
                content: None,
            };
            let parsed = client(&server)?.parse_bookmark(ID, &request).await;

            mock.assert_async().await;
            assert_parsed(&parsed?);
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_parse_of_content_lectern_has_is_posted() -> TestResult {
        let mut server = Server::new_async().await;
        let article = "<p>The article.</p>";
        for (use_cache, force, content, body) in [
            (None, None, article, r#"{"content":"<p>The article.</p>"}"#),
            (
                Some(false),
                Some(true),
                article,
                r#"{"use_cache":false,"force":true,"content":"<p>The article.</p>"}"#,
            ),
            // Empty, it is still what the caller has: a `GET` would fetch the
            // page instead.
            (None, None, "", r#"{"content":""}"#),
        ] {
            let mock = mock(&mut server, "POST", "/bookmarks/12345/parse", body)
                .with_body(PARSED)
                .create_async()
                .await;

            let request = ParseRequest {
                use_cache,
                force,
                content: Some(content.to_owned()),
            };
            let parsed = client(&server)?.parse_bookmark(ID, &request).await;

            mock.assert_async().await;
            assert_parsed(&parsed?);
        }
        Ok(())
    }

    #[tokio::test]
    async fn every_400_of_a_parse_is_unavailable_content() -> TestResult {
        let mut server = Server::new_async().await;
        for answer in [
            error_body(400, "Parsed content unavailable"),
            error_body(400, "Bookmark not found"),
            error_body(400, "Anything else"),
            String::new(),
        ] {
            let target = "/bookmarks/12345/parse";
            let read = mock(&mut server, "GET", target, "")
                .with_status(400)
                .with_body(&answer)
                .create_async()
                .await;
            let posted = mock(&mut server, "POST", target, r#"{"content":"<p></p>"}"#)
                .with_status(400)
                .with_body(&answer)
                .create_async()
                .await;

            let client = client(&server)?;
            let without = client.parse_bookmark(ID, &ParseRequest::default()).await;
            let request = ParseRequest {
                content: Some("<p></p>".to_owned()),
                ..ParseRequest::default()
            };
            let with = client.parse_bookmark(ID, &request).await;

            read.assert_async().await;
            posted.assert_async().await;
            assert_eq!(without, Err(ApiError::ContentUnavailable), "{answer}");
            assert_eq!(with, Err(ApiError::ContentUnavailable), "{answer}");
        }
        Ok(())
    }

    /// The 401 above all: it is what stops the queue and asks for the token.
    #[tokio::test]
    async fn every_other_error_of_a_parse_stays_as_it_is() -> TestResult {
        let mut server = Server::new_async().await;
        let no = error_body(400, "No");
        for (status, answer, expected) in [
            (401, no.as_str(), ApiError::Unauthorized),
            (402, &no, ApiError::QuotaExhausted),
            (
                403,
                &no,
                ApiError::Forbidden {
                    message: "No".to_owned(),
                },
            ),
            (404, &no, ApiError::NotFound),
            (413, &no, ApiError::UnexpectedStatus { status: 413 }),
            (429, &no, rate_limited()),
            // An answer that is not a parse.
            (200, &no, ApiError::InvalidResponse),
            (200, "", ApiError::InvalidResponse),
        ] {
            let target = "/bookmarks/12345/parse";
            let read = mock(&mut server, "GET", target, "")
                .with_status(status)
                .with_header("retry-after", "60")
                .with_body(answer)
                .create_async()
                .await;
            let posted = mock(&mut server, "POST", target, r#"{"content":"<p></p>"}"#)
                .with_status(status)
                .with_header("retry-after", "60")
                .with_body(answer)
                .create_async()
                .await;

            let client = client(&server)?;
            let without = client.parse_bookmark(ID, &ParseRequest::default()).await;
            let request = ParseRequest {
                content: Some("<p></p>".to_owned()),
                ..ParseRequest::default()
            };
            let with = client.parse_bookmark(ID, &request).await;

            read.assert_async().await;
            posted.assert_async().await;
            assert_eq!(without, Err(expected.clone()));
            assert_eq!(with, Err(expected));
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_parse_with_no_text_is_not_an_error() -> TestResult {
        let mut server = Server::new_async().await;
        for (content, body) in [
            (r#"{"body": null}"#, None),
            ("{}", None),
            (r#"{"body": ""}"#, Some("")),
            (r#"{"body": " \n"}"#, Some(" \n")),
        ] {
            let mock = mock(&mut server, "GET", "/bookmarks/12345/parse", "")
                .with_body(format!(r#"{{"metadata": {{}}, "content": {content}}}"#))
                .create_async()
                .await;

            let parsed = client(&server)?
                .parse_bookmark(ID, &ParseRequest::default())
                .await;

            mock.assert_async().await;
            assert_eq!(parsed?.content.body.as_deref(), body, "{content}");
        }
        Ok(())
    }

    // --- Every endpoint -----------------------------------------------------

    /// The requests [`errors`] sends, in its order.
    const ENDPOINTS: [Sent; 12] = [
        (
            "GET",
            "/bookmarks?section=tag&tag=My+secret&limit=500&offset=0",
            4,
        ),
        ("GET", "/bookmarks?since=1&limit=500&offset=0", 4),
        ("POST", "/bookmarks", 1),
        ("POST", "/bookmarks/upload", 1),
        ("POST", "/bookmarks/12345", 4),
        ("DELETE", "/bookmarks/12345", 4),
        ("POST", "/bookmarks/12345/move", 4),
        ("POST", "/bookmarks/12345/like", 4),
        ("DELETE", "/bookmarks/12345/like", 4),
        ("POST", "/bookmarks/12345/tags", 4),
        ("GET", "/bookmarks/12345/parse", 4),
        ("POST", "/bookmarks/12345/parse", 4),
    ];

    /// The places of the upload and of the two parses in [`ENDPOINTS`].
    const UPLOAD: usize = 3;
    const PARSES: [usize; 2] = [10, 11];

    /// Calls every endpoint, with a secret of the user's in every value that
    /// can hold one, and returns the error of each, in the order of
    /// [`ENDPOINTS`]. It is for a test on a paused clock, which it lets run
    /// during the upload: that request has a timeout of its own, and a paused
    /// clock would jump to it.
    async fn errors(client: &Client) -> Result<Vec<Option<ApiError>>, jiff::Error> {
        let secret = || Some("My secret".to_owned());
        let section = Section::Tag("My secret".to_owned());
        let save = SaveRequest {
            url: Some("https://secret.example/my-secret".to_owned()),
            title: secret(),
            description: secret(),
            tags: names(&["My secret"]),
            content: secret(),
            ..SaveRequest::default()
        };
        let file = UploadRequest {
            tags: names(&["My secret"]),
            ..upload("my-secret.md", b"My secret")
        };
        let update = UpdateRequest {
            title: secret(),
            description: secret(),
            progress: Some(progress(0.5)?),
        };
        let tags = TagsRequest {
            add_tags: vec![TagRef::Name("My secret".to_owned())],
            remove_tags: Vec::new(),
        };
        let parse = ParseRequest::default();
        let content = ParseRequest {
            content: secret(),
            ..ParseRequest::default()
        };
        tokio::time::resume();
        let uploaded = client.upload_bookmark(&file).await;
        tokio::time::pause();
        Ok(vec![
            client.list_bookmarks(&list(section, 500)).await.err(),
            client.sync_bookmarks(&sync(1, 500, 0)?).await.err(),
            client.save_bookmark(&save).await.err(),
            uploaded.err(),
            client.update_bookmark(ID, &update).await.err(),
            client.delete_bookmark(ID).await.err(),
            client.move_bookmark(ID, MoveTarget::Home).await.err(),
            client.like_bookmark(ID).await.err(),
            client.unlike_bookmark(ID).await.err(),
            client.tag_bookmark(ID, &tags).await.err(),
            client.parse_bookmark(ID, &parse).await.err(),
            client.parse_bookmark(ID, &content).await.err(),
        ])
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_parse_has_its_own_400() -> TestResult {
        let mut server = Server::new_async().await;
        let body = error_body(400, "Bookmark not found");
        let mocks = answer_all(&mut server, &ENDPOINTS, 400, &body).await;

        let errors = errors(&paused_client(&server)?).await?;

        assert_all(&mocks).await;
        for (place, error) in errors.into_iter().enumerate() {
            let expected = if PARSES.contains(&place) {
                ApiError::ContentUnavailable
            } else {
                ApiError::BadRequest {
                    message: "Bookmark not found".to_owned(),
                }
            };
            assert_eq!(error, Some(expected), "{:?}", ENDPOINTS.get(place));
        }
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn only_an_upload_has_its_own_403() -> TestResult {
        let mut server = Server::new_async().await;
        let body = error_body(403, "Application is suspended");
        let mocks = answer_all(&mut server, &ENDPOINTS, 403, &body).await;

        let errors = errors(&paused_client(&server)?).await?;

        assert_all(&mocks).await;
        for (place, error) in errors.into_iter().enumerate() {
            let expected = if place == UPLOAD {
                ApiError::PremiumRequired
            } else {
                ApiError::Forbidden {
                    message: "Application is suspended".to_owned(),
                }
            };
            assert_eq!(error, Some(expected), "{:?}", ENDPOINTS.get(place));
        }
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn every_endpoint_says_that_the_token_was_refused() -> TestResult {
        let mut server = Server::new_async().await;
        let body = error_body(401, "Authentication failed");
        let mocks = answer_all(&mut server, &ENDPOINTS, 401, &body).await;

        let errors = errors(&paused_client(&server)?).await?;

        assert_all(&mocks).await;
        let refused = |error: &Option<ApiError>| error.as_ref() == Some(&ApiError::Unauthorized);
        assert!(errors.iter().all(refused), "{errors:?}");
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_save_and_an_upload_are_not_sent_again_after_a_5xx() -> TestResult {
        let mut server = Server::new_async().await;
        let mocks = answer_all(&mut server, &ENDPOINTS, 500, "").await;

        let errors = errors(&paused_client(&server)?).await?;

        assert_all(&mocks).await;
        let failed = ApiError::Server {
            status: 500,
            retry_after: None,
        };
        assert!(
            errors.iter().all(|error| error.as_ref() == Some(&failed)),
            "{errors:?}"
        );
        Ok(())
    }

    /// The error of each request the client refuses before it sends it, with
    /// what the request breaks. `id` is a bookmark the account has.
    async fn refusals(
        api: &impl BookmarksApi,
        id: BookmarkId,
    ) -> Result<Vec<(String, Option<ApiError>)>, jiff::Error> {
        let mut refusals = Vec::new();
        for limit in [0, 501] {
            let listed = api.list_bookmarks(&list(Section::Home, limit)).await;
            refusals.push((format!("list, limit {limit}"), listed.err()));
            let synced = api.sync_bookmarks(&sync(1, limit, 0)?).await;
            refusals.push((format!("sync, limit {limit}"), synced.err()));
        }
        let synced = api.sync_bookmarks(&sync(0, 500, 0)?).await;
        refusals.push(("sync, since 0".to_owned(), synced.err()));
        for percentage in [-0.01, 1.01, f64::NAN] {
            let request = UpdateRequest {
                progress: Some(progress(percentage)?),
                ..UpdateRequest::default()
            };
            let updated = api.update_bookmark(id, &request).await;
            refusals.push((format!("progress {percentage}"), updated.err()));
        }
        let request = SaveRequest {
            url: Some("https://example.com/article".to_owned()),
            content: Some("<p>Dear reader</p>".to_owned()),
            private_source: Some("Lectern".to_owned()),
            ..SaveRequest::default()
        };
        let saved = api.save_bookmark(&request).await;
        refusals.push(("private, with a url".to_owned(), saved.err()));
        for file_name in ["paper.pdf", "notes.", "notes.md/", "md", ".md", ""] {
            let uploaded = api.upload_bookmark(&upload(file_name, b"Text")).await;
            refusals.push((format!("upload of {file_name:?}"), uploaded.err()));
        }
        let uploaded = api
            .upload_bookmark(&upload("large.txt", &vec![b'a'; 5_000_001]))
            .await;
        refusals.push(("upload, too large".to_owned(), uploaded.err()));
        Ok(refusals)
    }

    /// The sync engine's tests run on the fake, so it refuses what the client
    /// does, with the same error (the messages may differ: they are for the
    /// log).
    #[tokio::test]
    async fn the_fake_refuses_what_the_client_does() -> TestResult {
        let mut server = Server::new_async().await;
        let nothing = expect_nothing(&mut server).await;
        let fake = FakeInstapaper::new();
        let id = fake.add_bookmark(NewBookmark::url("https://example.com/article"));

        let client = refusals(&client(&server)?, id).await?;
        let fake = refusals(&fake, id).await?;

        assert_all(&nothing).await;
        for ((request, client), (_, fake)) in client.into_iter().zip(fake) {
            let client = client.ok_or_else(|| format!("{request}: the client took it"))?;
            let fake = fake.ok_or_else(|| format!("{request}: the fake took it"))?;
            assert_eq!(
                std::mem::discriminant(&client),
                std::mem::discriminant(&fake),
                "{request}: {client:?} {fake:?}"
            );
        }
        Ok(())
    }

    /// Nothing the user wrote or read goes into an error or the log, even
    /// when the server sends it back. (The message of a `BadRequest` or a
    /// `Forbidden` is the server's own, by contract: a fixed sentence, in
    /// the reference.)
    #[tokio::test(start_paused = true)]
    async fn no_error_and_no_log_line_holds_anything_private() -> TestResult {
        let log = LogCapture::start();
        let mut shown = Vec::new();
        for (status, body) in [
            (503, "My secret"),
            // An answer that is not the type, and quotes the request.
            (200, r#"{"bookmarks": "My secret", "id": "My secret"}"#),
        ] {
            let mut server = Server::new_async().await;
            let _mocks = answer_all(&mut server, &ENDPOINTS, status, body).await;
            let errors = errors(&paused_client(&server)?).await?;
            // All but a delete, whose answer is not read.
            let failed = errors.iter().flatten().count();
            assert_eq!(failed, if status == 200 { 11 } else { 12 });
            for error in errors.into_iter().flatten() {
                let error = format!("{error} {error:?}");
                assert_hidden(&error, &server);
                shown.push(error);
            }
            assert_hidden(&log.text(), &server);
        }

        let shown = shown.join("\n");
        assert!(!shown.to_lowercase().contains("secret"), "{shown}");
        let log = log.text();
        for logged in ["status=503", "category=Data"] {
            assert!(log.contains(logged), "{log}");
        }
        assert!(!log.to_lowercase().contains("secret"), "{log}");
        Ok(())
    }

    /// Nor do the errors this module gives itself, where the server's message
    /// stays out, and so does what is not sent.
    #[tokio::test]
    async fn no_error_of_the_bookmarks_holds_anything_private() -> TestResult {
        let log = LogCapture::start();
        let mut server = Server::new_async().await;
        let client = client(&server)?;

        let body = error_body(400, "My secret is not valid");
        let _refused = answer_all(&mut server, &ENDPOINTS, 400, &body).await;
        let parsed = client.parse_bookmark(ID, &ParseRequest::default()).await;
        server.reset();
        let body = error_body(403, "My secret needs Premium");
        let _refused = answer_all(&mut server, &ENDPOINTS, 403, &body).await;
        let uploaded = client.upload_bookmark(&upload("my-secret.md", b"")).await;

        let named = client.upload_bookmark(&upload("my-secret.pdf", b"")).await;
        let both = SaveRequest {
            url: Some("https://secret.example".to_owned()),
            private_source: Some("My secret".to_owned()),
            ..SaveRequest::default()
        };
        let saved = client.save_bookmark(&both).await;
        assert!(is_not_sent(&saved), "{saved:?}");

        for error in [parsed.err(), uploaded.err(), named.err(), saved.err()] {
            let error = error.ok_or("the request succeeded")?;
            let shown = format!("{error} {error:?}");
            assert!(!shown.to_lowercase().contains("secret"), "{shown}");
        }
        let log = log.text();
        assert!(!log.to_lowercase().contains("secret"), "{log}");
        Ok(())
    }
}
