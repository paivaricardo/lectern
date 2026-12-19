// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The account of the fake Instapaper, and the rules it answers by; the module
//! documentation of [`fake`](super) lists them.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::tz::TimeZone;
use jiff::Timestamp;

use super::{DateHeader, NewBookmark, Since};
use crate::instapaper::bookmarks::{base_name, UPLOAD_LIMIT};
use crate::instapaper::types::{
    ArticleAuthor, ArticleContent, ArticleMetadata, Bookmark, BookmarkId, BookmarkPage,
    BookmarkTags, Category, Folder, FolderId, FolderPosition, Highlight, HighlightId,
    HighlightRequest, ListRequest, MoveTarget, ParseRequest, ParsedArticle, Progress, SaveRequest,
    Section, SyncPage, SyncRequest, Tag, TagId, TagRef, TagsRequest, UpdateRequest, UploadRequest,
    User,
};
use crate::instapaper::ApiError;

/// How many highlights an account without Premium creates in a calendar
/// month.
pub const FREE_HIGHLIGHTS_PER_MONTH: usize = 5;

/// When a new fake's clock starts: `2026-01-01T00:00:00Z`, in Unix seconds.
pub(super) const START: i64 = 1_767_225_600;

/// The progress of a bookmark nobody has read.
const UNREAD: Progress = Progress {
    percentage: 0.0,
    timestamp: Timestamp::UNIX_EPOCH,
};

/// What every account of a server shares: the clock, how it reads `since`,
/// where the URLs lead, and one id sequence for every account and every kind,
/// so an id is never a valid id of anything else.
#[derive(Debug)]
pub(super) struct Shared(Mutex<Common>);

#[derive(Debug)]
struct Common {
    /// With its fraction of a second, which [`Shared::now`] leaves out.
    now: Timestamp,
    since: Since,
    date: DateHeader,
    /// Where each URL leads, for those that do not lead to themselves.
    redirects: HashMap<String, String>,
    last_id: i64,
}

impl Shared {
    pub(super) fn new() -> Self {
        Self(Mutex::new(Common {
            now: Timestamp::from_second(START).unwrap_or(Timestamp::UNIX_EPOCH),
            since: Since::Exclusive,
            date: DateHeader::Server,
            redirects: HashMap::new(),
            last_id: 0,
        }))
    }

    fn common(&self) -> MutexGuard<'_, Common> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The time in whole seconds, as the API writes it.
    pub(super) fn now(&self) -> Timestamp {
        let now = self.common().now;
        Timestamp::from_second(now.as_second()).unwrap_or(now)
    }

    pub(super) fn set_now(&self, now: Timestamp) {
        self.common().now = now;
    }

    pub(super) fn advance(&self, by: Duration) {
        let mut common = self.common();
        common.now = common.now.saturating_add(by).unwrap_or(Timestamp::MAX);
    }

    /// The `Date` of an answer now, if it has one.
    pub(super) fn date(&self) -> Option<Timestamp> {
        let date = self.common().date;
        match date {
            DateHeader::Server => Some(self.now()),
            DateHeader::Missing => None,
            DateHeader::Fixed(date) => Some(date),
            DateHeader::Offset(seconds) => {
                let date = self.now().as_second().saturating_add(seconds);
                Some(Timestamp::from_second(date).unwrap_or(Timestamp::UNIX_EPOCH))
            }
        }
    }

    pub(super) fn set_date(&self, date: DateHeader) {
        self.common().date = date;
    }

    fn since(&self) -> Since {
        self.common().since
    }

    pub(super) fn set_since(&self, since: Since) {
        self.common().since = since;
    }

    pub(super) fn redirect(&self, from: String, to: String) {
        self.common().redirects.insert(from, to);
    }

    fn resolve(&self, url: &str) -> String {
        let common = self.common();
        let to = common.redirects.get(url).map(String::as_str);
        to.unwrap_or(url).to_owned()
    }

    fn next_id(&self) -> i64 {
        let mut common = self.common();
        common.last_id += 1;
        common.last_id
    }
}

/// A bookmark as the server keeps it.
#[derive(Debug, Clone)]
pub(super) struct Stored {
    /// Its `tags` stay empty: [`Self::tag_ids`] holds them, and a rendered
    /// bookmark reads each tag's name and count from the account.
    bookmark: Bookmark,
    tag_ids: Vec<TagId>,
    /// The last time it changed, which `since` reads.
    changed: Timestamp,
    /// The HTML the parse returns: what a save or a seed sent, or an
    /// upload's text.
    content: Option<String>,
    /// An upload's name and bytes, which tell a file uploaded again.
    file: Option<(String, Vec<u8>)>,
}

impl Stored {
    fn new(bookmark: Bookmark, now: Timestamp) -> Self {
        Self {
            bookmark,
            tag_ids: Vec::new(),
            changed: now,
            content: None,
            file: None,
        }
    }
}

/// One account, and the rules of the reference.
#[derive(Debug)]
pub(super) struct Account {
    pub(super) user: User,
    shared: Arc<Shared>,
    bookmarks: BTreeMap<BookmarkId, Stored>,
    /// The deleted bookmarks, with when each was deleted.
    pub(super) deleted: Vec<(BookmarkId, Timestamp)>,
    /// Their `count` is worked out when they are read.
    folders: BTreeMap<FolderId, Folder>,
    tags: BTreeMap<TagId, Tag>,
    highlights: BTreeMap<HighlightId, Highlight>,
    /// When each highlight was created, deleted ones included, for the
    /// monthly limit.
    highlights_created: Vec<Timestamp>,
    /// A seeded parse, or `None` for an article with no readable text.
    pub(super) parses: HashMap<BookmarkId, Option<ParsedArticle>>,
}

impl Account {
    pub(super) fn new(user: User, shared: Arc<Shared>) -> Self {
        Self {
            user,
            shared,
            bookmarks: BTreeMap::new(),
            deleted: Vec::new(),
            folders: BTreeMap::new(),
            tags: BTreeMap::new(),
            highlights: BTreeMap::new(),
            highlights_created: Vec::new(),
            parses: HashMap::new(),
        }
    }

    fn now(&self) -> Timestamp {
        self.shared.now()
    }

    fn next_id(&self) -> i64 {
        self.shared.next_id()
    }

    // --- Reading ---

    pub(super) fn render(&self, stored: &Stored) -> Bookmark {
        let mut bookmark = stored.bookmark.clone();
        bookmark.tags = stored
            .tag_ids
            .iter()
            .filter_map(|&id| self.tag(id))
            .collect();
        bookmark
    }

    pub(super) fn render_id(&self, id: BookmarkId) -> Result<Bookmark, ApiError> {
        self.stored(id).map(|stored| self.render(stored))
    }

    fn stored(&self, id: BookmarkId) -> Result<&Stored, ApiError> {
        self.bookmarks.get(&id).ok_or_else(bookmark_not_found)
    }

    pub(super) fn newest_first(&self) -> Vec<&Stored> {
        let mut bookmarks: Vec<&Stored> = self.bookmarks.values().collect();
        bookmarks.sort_by_key(|stored| Reverse((stored.bookmark.time, stored.bookmark.id)));
        bookmarks
    }

    fn bookmark_by_url(&self, url: &str) -> Option<BookmarkId> {
        self.bookmarks
            .values()
            .find(|stored| stored.bookmark.url.as_deref() == Some(url))
            .map(|stored| stored.bookmark.id)
    }

    fn in_section(&self, stored: &Stored, section: &Section) -> bool {
        let bookmark = &stored.bookmark;
        match section {
            Section::Home => !bookmark.archived && bookmark.folder_id.is_none(),
            Section::Archive => bookmark.archived,
            Section::Liked => bookmark.liked,
            Section::Folder(id) => !bookmark.archived && bookmark.folder_id == Some(*id),
            Section::Tag(name) => self
                .tag_by_name(name)
                .is_some_and(|id| stored.tag_ids.contains(&id)),
        }
    }

    fn tag(&self, id: TagId) -> Option<Tag> {
        let count = count(
            self.bookmarks
                .values()
                .filter(|stored| stored.tag_ids.contains(&id))
                .count(),
        );
        self.tags.get(&id).map(|tag| Tag {
            count,
            ..tag.clone()
        })
    }

    /// The tag of this name: the exact one first, since a raw seed may have
    /// put another in the account that differs only by case.
    fn tag_by_name(&self, name: &str) -> Option<TagId> {
        let named = |same: fn(&str, &str) -> bool| {
            self.tags
                .values()
                .find(|tag| same(&tag.name, name))
                .map(|tag| tag.id)
        };
        named(|a, b| a == b).or_else(|| named(same_name))
    }

    /// The folder of this title, the exact one first, as for the tags.
    fn folder_by_title(&self, title: &str) -> Option<FolderId> {
        let titled = |same: fn(&str, &str) -> bool| {
            self.folders
                .values()
                .find(|folder| same(&folder.title, title))
                .map(|folder| folder.id)
        };
        titled(|a, b| a == b).or_else(|| titled(same_name))
    }

    fn folder(&self, folder: &Folder) -> Folder {
        let count = count(
            self.bookmarks
                .values()
                .filter(|stored| self.in_section(stored, &Section::Folder(folder.id)))
                .count(),
        );
        Folder {
            count,
            ..folder.clone()
        }
    }

    fn check_folder(&self, id: Option<FolderId>) -> Result<(), ApiError> {
        match id {
            Some(id) if !self.folders.contains_key(&id) => {
                Err(bad_request("Invalid or missing folder_id"))
            }
            _ => Ok(()),
        }
    }

    // --- Changing ---

    /// Changes a bookmark with `change`, and stamps it as changed now when
    /// it did change.
    fn modify(
        &mut self,
        id: BookmarkId,
        change: impl FnOnce(&mut Stored),
    ) -> Result<Bookmark, ApiError> {
        let now = self.now();
        let stored = self.bookmarks.get_mut(&id).ok_or_else(bookmark_not_found)?;
        let (bookmark, tag_ids) = (stored.bookmark.clone(), stored.tag_ids.clone());
        change(stored);
        if stored.bookmark != bookmark || stored.tag_ids != tag_ids {
            stored.changed = now;
        }
        self.render_id(id)
    }

    /// The id of the folder titled `title`, created when there is none.
    pub(super) fn folder_named(&mut self, title: &str) -> FolderId {
        self.folder_by_title(title)
            .unwrap_or_else(|| self.insert_folder(title))
    }

    /// Makes a folder, which sorts last, without checking its title.
    pub(super) fn insert_folder(&mut self, title: &str) -> FolderId {
        let id = FolderId(self.next_id());
        let position = self
            .folders
            .values()
            .map(|folder| folder.position + 1)
            .max()
            .unwrap_or(1)
            .max(self.now().as_second());
        let title = title.trim().to_owned();
        self.folders.insert(
            id,
            Folder {
                id,
                slug: slug(&title),
                title,
                position,
                public: false,
                count: 0,
            },
        );
        id
    }

    /// The id of the tag named `name`, created when there is none, and
    /// whether it was.
    pub(super) fn tag_named(&mut self, name: &str) -> (TagId, bool) {
        match self.tag_by_name(name) {
            Some(id) => (id, false),
            None => (self.insert_tag(name), true),
        }
    }

    /// Makes a tag without checking its name.
    pub(super) fn insert_tag(&mut self, name: &str) -> TagId {
        let id = TagId(self.next_id());
        let name = name.trim().to_owned();
        self.tags.insert(
            id,
            Tag {
                id,
                slug: slug(&name),
                name,
                count: 0,
            },
        );
        id
    }

    fn tags_named<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) -> Vec<TagId> {
        names
            .into_iter()
            .map(|name| self.tag_named(name).0)
            .collect()
    }

    pub(super) fn add(&mut self, seed: NewBookmark) -> BookmarkId {
        let folder = seed.folder.as_deref().map(|title| self.folder_named(title));
        let tag_ids = self.tags_named(seed.tags.iter().map(String::as_str));
        let id = seed
            .url
            .as_deref()
            .and_then(|url| self.bookmark_by_url(url))
            .unwrap_or_else(|| BookmarkId(self.next_id()));
        let mut bookmark = Bookmark {
            url: seed.url,
            title: seed.title,
            description: seed.description,
            progress: seed.progress.unwrap_or(UNREAD),
            liked: seed.liked,
            archived: seed.archived,
            time: seed.time.unwrap_or(self.now()),
            author: seed.author,
            image: seed.image,
            pubtime: seed.pubtime,
            private_source: seed.private_source,
            category: seed.category,
            ..blank(id, self.now())
        };
        if let Some(folder) = folder {
            place(&mut bookmark, MoveTarget::Folder(folder));
        }
        let mut stored = Stored::new(bookmark, self.now());
        add_tags(&mut stored.tag_ids, tag_ids);
        stored.content = seed.content;
        self.bookmarks.insert(id, stored);
        id
    }

    // --- Bookmarks ---

    pub(super) fn list(&self, request: &ListRequest) -> Result<BookmarkPage, ApiError> {
        check_limit(request.limit)?;
        if let Section::Folder(id) = request.section {
            self.check_folder(Some(id))?;
        }
        let section: Vec<&Stored> = self
            .newest_first()
            .into_iter()
            .filter(|stored| self.in_section(stored, &request.section))
            .collect();
        let total = count(section.len());
        let bookmarks = section
            .into_iter()
            .skip(skip(request.offset))
            .take(usize::from(request.limit))
            .map(|stored| self.render(stored))
            .collect();
        Ok(BookmarkPage { bookmarks, total })
    }

    pub(super) fn sync(&self, request: &SyncRequest) -> Result<SyncPage, ApiError> {
        check_limit(request.limit)?;
        if request.since.as_second() < 1 {
            return Err(bad_request("Invalid request"));
        }
        // The request carries whole seconds.
        let since = request.since.as_second();
        let reading = self.shared.since();
        let is_new = |changed: Timestamp| match reading {
            Since::Exclusive => changed.as_second() > since,
            Since::Inclusive => changed.as_second() >= since,
        };
        // Each change: when, which bookmark, and the bookmark unless it was
        // deleted.
        let mut changes: Vec<(Timestamp, BookmarkId, Option<&Stored>)> = self
            .bookmarks
            .values()
            .filter(|stored| is_new(stored.changed))
            .map(|stored| (stored.changed, stored.bookmark.id, Some(stored)))
            .chain(
                self.deleted
                    .iter()
                    .filter(|&&(_, deleted)| is_new(deleted))
                    .map(|&(id, deleted)| (deleted, id, None)),
            )
            .collect();
        changes.sort_by_key(|&(changed, id, _)| Reverse((changed, id)));
        let mut page = SyncPage {
            bookmarks: Vec::new(),
            deleted_ids: Vec::new(),
            total: count(changes.len()),
        };
        let window = changes
            .into_iter()
            .skip(skip(request.offset))
            .take(usize::from(request.limit));
        for (_, id, stored) in window {
            match stored {
                Some(stored) => page.bookmarks.push(self.render(stored)),
                None => page.deleted_ids.push(id),
            }
        }
        Ok(page)
    }

    pub(super) fn save(&mut self, request: &SaveRequest) -> Result<Bookmark, ApiError> {
        if request.private_source.is_some() && request.content.is_none() {
            return Err(bad_request("Private bookmarks require supplied content"));
        }
        match (&request.url, &request.private_source) {
            (Some(_), Some(_)) => {
                return Err(bad_request("Private bookmarks do not take a url"));
            }
            (Some(url), None) => check_url(url)?,
            (None, Some(_)) => {}
            (None, None) => {
                return Err(bad_request("url is required (unless using private_source)"));
            }
        }
        self.check_folder(request.folder_id)?;
        check_names(request.tags.iter().map(|tag| tag.name.as_str()))?;

        let url = match &request.url {
            Some(url) if request.canonicalize != Some(false) => Some(self.shared.resolve(url)),
            url => url.clone(),
        };
        let existing = url.as_deref().and_then(|url| self.bookmark_by_url(url));
        let id = existing.unwrap_or_else(|| {
            let id = BookmarkId(self.next_id());
            let mut bookmark = blank(id, self.now());
            bookmark.url = url;
            bookmark.private_source.clone_from(&request.private_source);
            self.bookmarks.insert(id, Stored::new(bookmark, self.now()));
            id
        });
        let tag_ids = self.tags_named(request.tags.iter().map(|tag| tag.name.as_str()));
        let now = self.now();
        let stored = self.bookmarks.get_mut(&id).ok_or_else(bookmark_not_found)?;
        let bookmark = &mut stored.bookmark;
        if let Some(title) = &request.title {
            bookmark.title = Some(title.clone());
        }
        if let Some(description) = &request.description {
            bookmark.description = Some(description.clone());
        }
        // Saved again, it moves to the top of the list the save names.
        place(bookmark, destination(request.folder_id, request.archived));
        bookmark.time = now;
        if let Some(content) = &request.content {
            stored.content = Some(content.clone());
        }
        add_tags(&mut stored.tag_ids, tag_ids);
        stored.changed = now;
        self.render_id(id)
    }

    pub(super) fn upload(
        &mut self,
        request: &UploadRequest,
        category: Category,
    ) -> Result<Bookmark, ApiError> {
        if !self.user.premium {
            return Err(ApiError::PremiumRequired);
        }
        let text = std::str::from_utf8(&request.bytes)
            .ok()
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| bad_request("File is empty or is not valid text"))?;
        self.check_folder(request.folder_id)?;
        check_names(request.tags.iter().map(|tag| tag.name.as_str()))?;

        let target = destination(request.folder_id, request.archived);
        // What the client sends of it: its folders stay on the reader's side.
        let file_name = base_name(&request.file_name);
        let file = (file_name.to_owned(), request.bytes.clone());
        let existing = self
            .bookmarks
            .values()
            .find(|stored| stored.file.as_ref() == Some(&file))
            .map(|stored| stored.bookmark.id);
        let tag_ids = self.tags_named(request.tags.iter().map(|tag| tag.name.as_str()));
        if let Some(id) = existing {
            // Uploaded again, it moves to the place the upload names.
            return self.modify(id, |stored| {
                place(&mut stored.bookmark, target);
                add_tags(&mut stored.tag_ids, tag_ids);
            });
        }
        let id = BookmarkId(self.next_id());
        let mut bookmark = blank(id, self.now());
        bookmark.title = Some(file_name.to_owned());
        bookmark.category = category;
        place(&mut bookmark, target);
        let mut stored = Stored::new(bookmark, self.now());
        add_tags(&mut stored.tag_ids, tag_ids);
        stored.content = Some(format!("<pre>{}</pre>", escape(text)));
        stored.file = Some(file);
        self.bookmarks.insert(id, stored);
        self.render_id(id)
    }

    pub(super) fn update(
        &mut self,
        id: BookmarkId,
        request: &UpdateRequest,
    ) -> Result<Bookmark, ApiError> {
        if request
            .progress
            .is_some_and(|progress| !(0.0..=1.0).contains(&progress.percentage))
        {
            return Err(bad_request("Invalid or missing progress"));
        }
        self.modify(id, |stored| {
            let bookmark = &mut stored.bookmark;
            if let Some(title) = &request.title {
                bookmark.title = Some(title.clone());
            }
            if let Some(description) = &request.description {
                bookmark.description = Some(description.clone());
            }
            match request.progress {
                Some(progress) if progress.timestamp >= bookmark.progress.timestamp => {
                    bookmark.progress = progress;
                }
                // Older than the stored one: ignored.
                _ => {}
            }
        })
    }

    pub(super) fn delete(&mut self, id: BookmarkId) -> Result<(), ApiError> {
        self.bookmarks.remove(&id).ok_or_else(bookmark_not_found)?;
        self.deleted.push((id, self.now()));
        self.highlights
            .retain(|_, highlight| highlight.bookmark_id != id);
        self.parses.remove(&id);
        Ok(())
    }

    pub(super) fn move_to(
        &mut self,
        id: BookmarkId,
        target: MoveTarget,
    ) -> Result<Bookmark, ApiError> {
        self.stored(id)?;
        if let MoveTarget::Folder(folder) = target {
            self.check_folder(Some(folder))?;
        }
        self.modify(id, |stored| place(&mut stored.bookmark, target))
    }

    pub(super) fn like(&mut self, id: BookmarkId, liked: bool) -> Result<Bookmark, ApiError> {
        self.modify(id, |stored| stored.bookmark.liked = liked)
    }

    pub(super) fn tag_bookmark(
        &mut self,
        id: BookmarkId,
        request: &TagsRequest,
    ) -> Result<BookmarkTags, ApiError> {
        self.stored(id)?;
        if request.add_tags.is_empty() && request.remove_tags.is_empty() {
            return Err(bad_request("remove_tags or add_tags is required"));
        }
        let known = |tag: &TagId| self.tags.contains_key(tag);
        let ids_known = request.remove_tags.iter().all(|tag| known(&tag.id))
            && request.add_tags.iter().all(|tag| match tag {
                TagRef::Id(id) => known(id),
                TagRef::Name(_) => true,
            });
        if !ids_known {
            return Err(bad_request("Invalid or missing tag_id"));
        }
        check_names(request.add_tags.iter().filter_map(|tag| match tag {
            TagRef::Name(name) => Some(name.as_str()),
            TagRef::Id(_) => None,
        }))?;

        let mut created = Vec::new();
        let mut additions = Vec::new();
        for tag in &request.add_tags {
            match tag {
                TagRef::Id(id) => additions.push(*id),
                TagRef::Name(name) => {
                    let (id, new) = self.tag_named(name);
                    if new {
                        created.push(id);
                    }
                    additions.push(id);
                }
            }
        }
        let removals: Vec<TagId> = request.remove_tags.iter().map(|tag| tag.id).collect();
        let bookmark = self.modify(id, |stored| {
            stored.tag_ids.retain(|tag| !removals.contains(tag));
            add_tags(&mut stored.tag_ids, additions);
        })?;
        Ok(BookmarkTags {
            created_tags: created.into_iter().filter_map(|id| self.tag(id)).collect(),
            tags: bookmark.tags,
        })
    }

    pub(super) fn parse(
        &self,
        id: BookmarkId,
        request: &ParseRequest,
    ) -> Result<ParsedArticle, ApiError> {
        // A 400 as the unreadable article's is, and the client reads the
        // status, never the message: both are the same error to its caller.
        let stored = self
            .bookmarks
            .get(&id)
            .ok_or(ApiError::ContentUnavailable)?;
        let bookmark = self.render(stored);
        if let Some(content) = &request.content {
            return Ok(article(&bookmark, content));
        }
        match self.parses.get(&id) {
            Some(Some(parsed)) => Ok(parsed.clone()),
            Some(None) => Err(ApiError::ContentUnavailable),
            None => {
                let body = stored.content.clone().unwrap_or_else(|| {
                    let name = bookmark.title.as_deref().or(bookmark.url.as_deref());
                    format!(
                        "<p>The text of {}.</p>",
                        escape(name.unwrap_or("an article"))
                    )
                });
                Ok(article(&bookmark, &body))
            }
        }
    }

    // --- Folders ---

    pub(super) fn folders(&self) -> Vec<Folder> {
        let mut folders: Vec<Folder> = self
            .folders
            .values()
            .map(|folder| self.folder(folder))
            .collect();
        folders.sort_by_key(|folder| (folder.position, folder.id));
        folders
    }

    pub(super) fn create_folder(&mut self, title: &str) -> Result<Folder, ApiError> {
        self.check_title(title, None)?;
        let id = self.insert_folder(title);
        self.folder_by_id(id)
    }

    /// Another app's change: the API has no call for it. The bookmarks keep
    /// their folder's id, so none of them changes.
    pub(super) fn rename_folder(&mut self, id: FolderId, title: &str) -> Result<Folder, ApiError> {
        self.check_folder(Some(id))?;
        self.check_title(title, Some(id))?;
        if let Some(folder) = self.folders.get_mut(&id) {
            title.trim().clone_into(&mut folder.title);
            folder.slug = slug(&folder.title);
        }
        self.folder_by_id(id)
    }

    /// Refuses an empty title, and one that a folder other than `own` has.
    fn check_title(&self, title: &str, own: Option<FolderId>) -> Result<(), ApiError> {
        if title.trim().is_empty() {
            return Err(bad_request("Invalid or missing title"));
        }
        let mut others = self.folders.values().filter(|f| Some(f.id) != own);
        if others.any(|folder| same_name(&folder.title, title)) {
            return Err(bad_request("User already has a folder with this title"));
        }
        Ok(())
    }

    fn folder_by_id(&self, id: FolderId) -> Result<Folder, ApiError> {
        self.folders
            .get(&id)
            .map(|folder| self.folder(folder))
            .ok_or_else(|| bad_request("Invalid or missing folder_id"))
    }

    pub(super) fn delete_folder(&mut self, id: FolderId) -> Result<(), ApiError> {
        self.folders
            .remove(&id)
            .ok_or_else(|| bad_request("Invalid or missing folder_id"))?;
        // Silent for a sync, as the choices say: only the list of folders
        // tells that it is gone.
        for stored in self.bookmarks.values_mut() {
            if stored.bookmark.folder_id == Some(id) {
                place(&mut stored.bookmark, MoveTarget::Home);
            }
        }
        Ok(())
    }

    /// Entries naming a folder the account does not have are skipped, and
    /// the folders left out keep their positions.
    pub(super) fn reorder_folders(&mut self, order: &[FolderPosition]) -> Vec<Folder> {
        for entry in order {
            if let Some(folder) = self.folders.get_mut(&entry.folder_id) {
                folder.position = entry.position;
            }
        }
        self.folders()
    }

    // --- Tags ---

    pub(super) fn tags(&self) -> Vec<Tag> {
        self.tags.keys().filter_map(|&id| self.tag(id)).collect()
    }

    pub(super) fn create_tag(&mut self, name: &str) -> Result<Tag, ApiError> {
        self.check_tag_name(name, None)?;
        let id = self.insert_tag(name);
        self.tag_by_id(id)
    }

    pub(super) fn rename_tag(&mut self, id: TagId, name: &str) -> Result<Tag, ApiError> {
        self.tag_by_id(id)?;
        self.check_tag_name(name, Some(id))?;
        if let Some(tag) = self.tags.get_mut(&id) {
            name.trim().clone_into(&mut tag.name);
            tag.slug = slug(&tag.name);
        }
        self.tag_by_id(id)
    }

    /// Another app's change: the API has no call for it. The tag leaves its
    /// bookmarks without counting as a change of theirs, so a sync says
    /// nothing and only the list of tags tells.
    pub(super) fn remove_tag(&mut self, id: TagId) -> Result<(), ApiError> {
        self.tag_by_id(id)?;
        self.tags.remove(&id);
        for stored in self.bookmarks.values_mut() {
            stored.tag_ids.retain(|&tag| tag != id);
        }
        Ok(())
    }

    /// Refuses an empty name, and one that a tag other than `own` has.
    fn check_tag_name(&self, name: &str, own: Option<TagId>) -> Result<(), ApiError> {
        check_names([name])?;
        let mut others = self.tags.values().filter(|tag| Some(tag.id) != own);
        if others.any(|tag| same_name(&tag.name, name)) {
            return Err(bad_request("User already has a tag with this name"));
        }
        Ok(())
    }

    fn tag_by_id(&self, id: TagId) -> Result<Tag, ApiError> {
        self.tag(id)
            .ok_or_else(|| bad_request("Invalid or missing tag_id"))
    }

    // --- Highlights ---

    pub(super) fn highlights_of(&self, bookmark: BookmarkId) -> Result<Vec<Highlight>, ApiError> {
        self.stored(bookmark)?;
        Ok(self
            .highlights
            .values()
            .filter(|highlight| highlight.bookmark_id == bookmark)
            .cloned()
            .collect())
    }

    /// A new highlight; `limited` applies the monthly limit of an account
    /// without Premium.
    pub(super) fn create_highlight(
        &mut self,
        bookmark: BookmarkId,
        request: &HighlightRequest,
        limited: bool,
    ) -> Result<Highlight, ApiError> {
        self.stored(bookmark)?;
        let text = request.text.trim();
        if text.is_empty() {
            return Err(bad_request("Cannot create highlight with empty text"));
        }
        let position = request.position.unwrap_or(0);
        if self.highlights.values().any(|highlight| {
            highlight.bookmark_id == bookmark
                && highlight.position == position
                && highlight.text == text
        }) {
            return Err(bad_request(
                "Highlight already exists with same bookmark ID, position, and text",
            ));
        }
        let this_month = month(self.now());
        let used = self
            .highlights_created
            .iter()
            .filter(|&&created| month(created) == this_month)
            .count();
        if limited && !self.user.premium && used >= FREE_HIGHLIGHTS_PER_MONTH {
            return Err(ApiError::HighlightLimit);
        }
        let highlight = Highlight {
            id: HighlightId(self.next_id()),
            bookmark_id: bookmark,
            text: text.to_owned(),
            note: request.note.clone(),
            position,
            time: self.now(),
        };
        self.highlights.insert(highlight.id, highlight.clone());
        self.highlights_created.push(self.now());
        Ok(highlight)
    }

    pub(super) fn delete_highlight(&mut self, id: HighlightId) -> Result<(), ApiError> {
        self.highlights
            .remove(&id)
            .map(|_| ())
            .ok_or_else(|| bad_request("Invalid or missing highlight_id"))
    }
}

// --- Helpers ------------------------------------------------------------------

fn bad_request(message: &str) -> ApiError {
    ApiError::BadRequest {
        message: message.to_owned(),
    }
}

fn bookmark_not_found() -> ApiError {
    bad_request("Bookmark not found")
}

fn check_limit(limit: u16) -> Result<(), ApiError> {
    if (1..=500).contains(&limit) {
        Ok(())
    } else {
        Err(bad_request("Invalid request"))
    }
}

fn check_url(url: &str) -> Result<(), ApiError> {
    match url::Url::parse(url) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") && parsed.has_host() => Ok(()),
        _ => Err(bad_request("Invalid URL specified")),
    }
}

fn check_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<(), ApiError> {
    if names.into_iter().any(|name| name.trim().is_empty()) {
        Err(bad_request("Invalid or missing name"))
    } else {
        Ok(())
    }
}

/// The client's own check of an upload, before it sends anything: the
/// file's kind, from the last part of its name, and its size.
pub(super) fn upload_category(request: &UploadRequest) -> Result<Category, ApiError> {
    let extension = Path::new(base_name(&request.file_name))
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    let category = match extension.as_deref() {
        Some("txt") => Category::Text,
        Some("md" | "markdown") => Category::Markdown,
        _ => return Err(ApiError::UnsupportedUpload),
    };
    if count(request.bytes.len()) > UPLOAD_LIMIT {
        return Err(ApiError::UploadTooLarge {
            limit: UPLOAD_LIMIT,
        });
    }
    Ok(category)
}

/// A new bookmark as the server makes it: no title, unread, in the home
/// list, saved now.
fn blank(id: BookmarkId, now: Timestamp) -> Bookmark {
    Bookmark {
        id,
        url: None,
        title: None,
        description: None,
        image: None,
        progress: UNREAD,
        liked: false,
        archived: false,
        time: now,
        pubtime: None,
        author: None,
        folder_id: None,
        tags: Vec::new(),
        private_source: None,
        category: Category::Article,
    }
}

/// Where a save or an upload puts its bookmark, new or not: the folder, else
/// the archive, else the home list, since `archived` is false by default.
fn destination(folder: Option<FolderId>, archived: Option<bool>) -> MoveTarget {
    match (folder, archived) {
        (Some(folder), _) => MoveTarget::Folder(folder),
        (None, Some(true)) => MoveTarget::Archive,
        (None, _) => MoveTarget::Home,
    }
}

/// Puts a bookmark in one place: the home list, the archive or a folder.
fn place(bookmark: &mut Bookmark, target: MoveTarget) {
    let (archived, folder_id) = match target {
        MoveTarget::Home => (false, None),
        MoveTarget::Archive => (true, None),
        MoveTarget::Folder(folder) => (false, Some(folder)),
    };
    bookmark.archived = archived;
    bookmark.folder_id = folder_id;
}

fn add_tags(tag_ids: &mut Vec<TagId>, additions: impl IntoIterator<Item = TagId>) {
    for tag in additions {
        if !tag_ids.contains(&tag) {
            tag_ids.push(tag);
        }
    }
}

/// The parse of a bookmark whose article's HTML is `body`.
fn article(bookmark: &Bookmark, body: &str) -> ParsedArticle {
    ParsedArticle {
        metadata: ArticleMetadata {
            title: bookmark.title.clone(),
            author: bookmark
                .author
                .clone()
                .map(|name| ArticleAuthor { name, url: None }),
            pubtime: bookmark.pubtime,
            thumbnail: bookmark.image.clone(),
            description: bookmark.description.clone(),
            private_source: bookmark.private_source.clone(),
            category: bookmark.category,
        },
        content: ArticleContent {
            body: Some(body.to_owned()),
            images: Vec::new(),
            words: Some(words(body)),
            paywalled: false,
            direction: Some("ltr".to_owned()),
        },
    }
}

/// The words of an HTML text, its tags left out.
fn words(html: &str) -> u64 {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for character in html.chars() {
        match character {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(character),
            _ => {}
        }
    }
    count(text.split_whitespace().count())
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// A name in a URL-safe form: lower case, with a hyphen for each run of
/// other characters.
fn slug(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    for character in name.chars().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() {
            slug.push(character);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(slug.trim_end_matches('-').len());
    slug
}

/// Whether two folder titles or tag names are the same to the server.
fn same_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// The calendar month of `at`, in UTC.
fn month(at: Timestamp) -> (i16, i8) {
    let date = at.to_zoned_datetime(TimeZone::UTC);
    (date.year(), date.month())
}

pub(super) fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn skip(offset: u64) -> usize {
    usize::try_from(offset).unwrap_or(usize::MAX)
}
