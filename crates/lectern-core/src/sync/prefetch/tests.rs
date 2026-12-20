// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tests of the prefetch, against the fake Instapaper, mockito for the
//! pages and the images, a library in memory, a cache in a temporary folder
//! and a clock of their own: no wait is real. The tests of the rules of
//! `policy.rs` are in that file.
//!
//! A mockito server and a paused clock do not go together (the clock jumps
//! while a socket waits, and the timeouts of the download fire), so nothing
//! here pauses tokio's.

use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicI64, AtomicUsize};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use mockito::{Matcher, Mock, Server, ServerGuard};
use rusqlite::{params, Connection, OptionalExtension as _};
use tempfile::TempDir;
use tokio::net::TcpListener;

use super::*;
use crate::content::markdown::MAX_HTML;
use crate::content::metrics::measure;
use crate::instapaper::fake::{Call, Endpoint, FakeInstapaper, HeldAnswer, NewBookmark, Step};
use crate::instapaper::types::{
    ArticleContent, ArticleMetadata, Bookmark, BookmarkId, BookmarkPage, BookmarkTags, Category,
    ListRequest, MoveTarget, ParseRequest, ParsedArticle, SaveRequest, SyncPage, SyncRequest,
    TagsRequest, UpdateRequest, UploadRequest,
};
use crate::library::content::{Text, LONGEST_WAIT};
use crate::library::items::NewItem;
use crate::library::settings::{InstapaperLink, INSTAPAPER_LINK, INSTAPAPER_SYNC};
use crate::library::types::{Content, FolderId, Origin, Residence, TextDirection};
use crate::net::RequestFailure;
use crate::testing::logged;

type TestResult = Result<(), Box<dyn Error>>;

/// The clock of a test begins here, in Unix seconds.
const START: i64 = 1_800_000_000;
const ACCOUNT: UserId = UserId(7);
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and the rest of the image";
/// Nobody listens here: a request fails to connect, at once.
const NOBODY: &str = "http://127.0.0.1:1/post";
const FOLDER: FolderId = FolderId(1);
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// A page with an article that the extraction finds, and `extra` at its end.
fn page(title: &str, extra: &str) -> String {
    let paragraph = "The walnut desk stood by the window, where the morning light fell on \
                     its worn brass handles and on the books that nobody had opened for \
                     years, and the lamp beside it hummed. "
        .repeat(3);
    format!(
        "<html><head><title>{title}</title></head><body><article><h1>{title}</h1>\
         <p>{paragraph}</p><p>{paragraph}</p><p>{paragraph}</p>{extra}</article></body></html>"
    )
}

/// The parse of an article whose body is `body`, and nothing else is said.
fn parsed(body: Option<&str>) -> ParsedArticle {
    ParsedArticle {
        metadata: ArticleMetadata {
            title: None,
            author: None,
            pubtime: None,
            thumbnail: None,
            description: None,
            private_source: None,
            category: Category::default(),
        },
        content: ArticleContent {
            body: body.map(str::to_owned),
            images: Vec::new(),
            words: None,
            paywalled: false,
            direction: None,
        },
    }
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

/// The ids of the items whose text matches `query`, in order.
fn search(connection: &Connection, query: &str) -> rusqlite::Result<Vec<ItemId>> {
    let mut statement = connection
        .prepare("SELECT rowid FROM items_fts WHERE items_fts MATCH ?1 ORDER BY rowid")?;
    let ids = statement.query_map([query], |row| row.get(0))?;
    ids.collect()
}

fn server_error() -> ApiError {
    ApiError::Server {
        status: 500,
        retry_after: None,
    }
}

/// Everything a test needs, with one library, one fake account, one server
/// of pages and images, and one cache.
struct App {
    library: Library,
    fake: FakeInstapaper,
    server: ServerGuard,
    /// Held for its drop, which deletes the folder.
    _dir: TempDir,
    folder: PathBuf,
    cache: ImageCache,
    clock: Arc<AtomicI64>,
    prefetcher: Prefetcher,
}

impl App {
    async fn new() -> Result<Self, Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path().join("images");
        Self::in_folder(dir, folder).await
    }

    /// An app whose cache is in `folder`.
    async fn in_folder(dir: TempDir, folder: PathBuf) -> Result<Self, Box<dyn Error>> {
        let library = Library::open_in_memory().await?;
        library
            .call(|connection| {
                connection.execute(
                    "INSERT INTO folders (id, residence, title, position)
                     VALUES (1, 'instapaper', 'Someday', 1)",
                    [],
                )?;
                Ok(())
            })
            .await?;
        let cache = ImageCache::new(&folder)?;
        let clock = Arc::new(AtomicI64::new(START));
        Ok(Self {
            prefetcher: Self::session(&library, &cache, &folder, &clock)?,
            library,
            fake: FakeInstapaper::new(),
            server: Server::new_async().await,
            _dir: dir,
            folder,
            cache,
            clock,
        })
    }

    fn session(
        library: &Library,
        cache: &ImageCache,
        folder: &Path,
        clock: &Arc<AtomicI64>,
    ) -> Result<Prefetcher, Box<dyn Error>> {
        let clock = Arc::clone(clock);
        Ok(
            Prefetcher::new(library.clone(), Fetcher::new()?, cache.clone(), folder)
                .with_clock(move || at(clock.load(Ordering::Relaxed))),
        )
    }

    /// The app starts again: nothing of the session is remembered.
    fn new_session(&mut self) -> TestResult {
        self.prefetcher = Self::session(&self.library, &self.cache, &self.folder, &self.clock)?;
        Ok(())
    }

    fn advance(&self, seconds: i64) {
        self.clock.fetch_add(seconds, Ordering::Relaxed);
    }

    // --- The library ---

    async fn sql<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, Box<dyn Error>> {
        Ok(self
            .library
            .call(move |connection| Ok(work(connection)?))
            .await?)
    }

    async fn put(&self, item: NewItem) -> Result<ItemId, Box<dyn Error>> {
        Ok(self
            .library
            .call(move |connection| items::upsert(connection, &item).map(|(id, _)| id))
            .await?)
    }

    /// An item on Instapaper with its bookmark, which the fake parses as
    /// "The text of {n}."; `change` puts it where the test wants it.
    async fn on_instapaper(
        &self,
        n: i64,
        change: impl FnOnce(&mut NewItem),
    ) -> Result<ItemId, Box<dyn Error>> {
        let url = format!("https://example.org/{n}");
        let html = format!("<p>The text of {n}.</p>");
        let bookmark = self.fake.add_bookmark(NewBookmark::url(&url).content(html));
        let mut item = NewItem {
            remote_id: Some(bookmark),
            url: Some(url),
            ..NewItem::new(Origin::Instapaper, Residence::Instapaper, at(n))
        };
        change(&mut item);
        self.put(item).await
    }

    /// An item of the user's own, whose page is `path` of the server.
    async fn local(
        &self,
        n: i64,
        path: &str,
        change: impl FnOnce(&mut NewItem),
    ) -> Result<ItemId, Box<dyn Error>> {
        let mut item = NewItem {
            url: Some(self.address(path)),
            ..NewItem::new(Origin::Url, Residence::Local, at(n))
        };
        change(&mut item);
        self.put(item).await
    }

    async fn bookmark(&self, id: ItemId) -> Result<BookmarkId, Box<dyn Error>> {
        let item = self
            .library
            .call(move |connection| items::get(connection, id))
            .await?;
        item.remote_id.ok_or_else(|| "no bookmark".into())
    }

    /// What the parse of the item's bookmark says from now on.
    async fn parses_as(&self, id: ItemId, article: ParsedArticle) -> TestResult {
        self.fake.set_parse(self.bookmark(id).await?, article);
        Ok(())
    }

    async fn text(&self, id: ItemId) -> Result<Text, Box<dyn Error>> {
        Ok(self
            .library
            .call(move |connection| content::get(connection, id))
            .await?)
    }

    async fn ready(&self, id: ItemId) -> Result<Content, Box<dyn Error>> {
        match self.text(id).await? {
            Text::Ready(content) => Ok(content),
            other => Err(format!("not a text: {other:?}").into()),
        }
    }

    /// The failed tries and the wait of a text or of images: the row of
    /// `fetches`.
    async fn tries(
        &self,
        id: ItemId,
        kind: &'static str,
    ) -> Result<Option<(u32, Option<i64>)>, Box<dyn Error>> {
        self.sql(move |connection| {
            connection
                .query_row(
                    "SELECT attempts, not_before FROM fetches WHERE item_id = ?1 AND kind = ?2",
                    params![id, kind],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
        })
        .await
    }

    async fn pending(&self, id: ItemId) -> Result<Option<images::Unfetched>, Box<dyn Error>> {
        Ok(self
            .library
            .call(move |connection| images::of_item(connection, id))
            .await?)
    }

    // --- The account ---

    /// The account is connected with the switch on: what a cycle gets.
    async fn connect(&self) -> Result<Parse<FakeInstapaper>, Box<dyn Error>> {
        self.library
            .call(|connection| {
                connection.execute(
                    "INSERT INTO sync_state (service, account_id) VALUES ('instapaper', ?1)
                     ON CONFLICT (service) DO UPDATE SET account_id = excluded.account_id",
                    [ACCOUNT],
                )?;
                INSTAPAPER_LINK.write(connection, &InstapaperLink::Connected)?;
                INSTAPAPER_SYNC.write(connection, &true)
            })
            .await?;
        Ok(Parse {
            api: Arc::new(self.fake.clone()),
            account: ACCOUNT,
        })
    }

    fn parses(&self) -> usize {
        self.fake.calls_to(Endpoint::ParseBookmark).len()
    }

    fn calls(&self) -> usize {
        self.fake.calls().len()
    }

    async fn run<A: BookmarksApi + 'static>(&self, parse: Option<&Parse<A>>) -> Report {
        self.prefetcher.run(parse.cloned()).await
    }

    /// A cycle that says what arrived for which item, in the order it did.
    async fn run_told<A: BookmarksApi + 'static>(
        &self,
        parse: Option<&Parse<A>>,
    ) -> (Report, Vec<(ItemId, Arrival)>) {
        let told = Arc::new(Mutex::new(Vec::new()));
        let arrived: Arrived = {
            let told = Arc::clone(&told);
            Arc::new(move |item, what| told.lock().expect("the list").push((item, what)))
        };
        let report = self
            .prefetcher
            .run_with(parse.cloned(), Scope::All, Some(arrived))
            .await;
        let told = told.lock().expect("the list").clone();
        (report, told)
    }

    /// A cycle with no account.
    async fn run_alone(&self) -> Report {
        self.prefetcher.run(None::<Parse<FakeInstapaper>>).await
    }

    // --- The server ---

    /// The page at `path`, and how many times it is asked for.
    async fn serve(&mut self, path: &str, html: String, times: usize) -> Mock {
        self.server
            .mock("GET", path)
            .with_header("content-type", "text/html")
            .with_body(html)
            .expect(times)
            .create_async()
            .await
    }

    /// The image at `path`.
    async fn picture(&mut self, path: &str, times: usize) -> Mock {
        self.server
            .mock("GET", path)
            .with_header("content-type", "image/png")
            .with_body(PNG)
            .expect(times)
            .create_async()
            .await
    }

    /// `path` answers with `status`, `times` times.
    async fn refuse(&mut self, path: &str, status: usize, times: usize) -> Mock {
        self.server
            .mock("GET", path)
            .with_status(status)
            .expect(times)
            .create_async()
            .await
    }

    fn address(&self, path: &str) -> String {
        format!("{}{path}", self.server.url())
    }

    async fn has_image(&self, path: &str) -> Result<bool, Box<dyn Error>> {
        Ok(self.cache.find(&self.address(path)).await?.is_some())
    }

    /// The image of `path`, made as old as the cleaning takes for old.
    async fn age(&self, path: &str) -> TestResult {
        let image = self.cache.find(&self.address(path)).await?;
        let image = image.ok_or("the image is not there")?;
        let old = SystemTime::now() - Duration::from_hours(2);
        fs::File::open(image.path)?.set_modified(old)?;
        Ok(())
    }
}

/// The HTML of a parse that cites `images`, which the server of `app` has.
fn citing(app: &App, images: &[&str]) -> String {
    let mut tags = String::new();
    for path in images {
        write!(tags, "<img src=\"{}\">", app.address(path)).unwrap();
    }
    format!("<p>The walnut desk.</p>{tags}")
}

/// A cycle that waits for the answer of the first parse, which the test
/// holds back while it changes what the cycle works on.
struct Held {
    cycle: tokio::task::JoinHandle<Report>,
    hold: HeldAnswer,
}

impl Held {
    async fn begin(app: &App, parse: &Parse<FakeInstapaper>) -> Self {
        let mut hold = app.fake.hold_next(Endpoint::ParseBookmark);
        let (prefetcher, parse) = (app.prefetcher.clone(), parse.clone());
        let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });
        hold.arrived().await;
        Self { cycle, hold }
    }

    async fn end(self) -> Result<Report, Box<dyn Error>> {
        self.hold.release();
        Ok(self.cycle.await?)
    }
}

/// A cycle in which the first calls of the parse, as many as can be in flight,
/// are held until all of them have arrived, so that they are answered
/// together, in the order they were made.
async fn held_together(app: &App, parse: &Parse<FakeInstapaper>) -> Result<Report, Box<dyn Error>> {
    let mut holds: Vec<_> = (0..AT_ONCE)
        .map(|_| app.fake.hold_next(Endpoint::ParseBookmark))
        .collect();
    let (prefetcher, parse) = (app.prefetcher.clone(), parse.clone());
    let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });
    for hold in &mut holds {
        hold.arrived().await;
    }
    for hold in holds {
        hold.release();
    }
    Ok(cycle.await?)
}

/// A server of pages that keeps each request until the test lets it go, and
/// then answers with a 500, as a site in trouble does: the page fails while
/// the test changes what the cycle works on.
struct HeldPages {
    address: String,
    arrived: tokio::sync::mpsc::UnboundedReceiver<()>,
    release: std::sync::mpsc::Sender<()>,
}

impl HeldPages {
    /// A server that takes `requests` requests, no more.
    fn start(requests: usize) -> Result<Self, Box<dyn Error>> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let address = format!("http://{}/post", listener.local_addr()?);
        let (arrive, arrived) = tokio::sync::mpsc::unbounded_channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = Arc::new(Mutex::new(released));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().take(requests).flatten() {
                let (arrive, released) = (arrive.clone(), Arc::clone(&released));
                std::thread::spawn(move || {
                    let mut seen = Vec::new();
                    let mut chunk = [0; 1024];
                    while !seen.windows(4).any(|end| end == b"\r\n\r\n") {
                        match std::io::Read::read(&mut stream, &mut chunk) {
                            Ok(read) if read > 0 => seen.extend_from_slice(&chunk[..read]),
                            _ => return,
                        }
                    }
                    let _ = arrive.send(());
                    let _ = released.lock().map(|turns| turns.recv());
                    let _ = std::io::Write::write_all(
                        &mut stream,
                        b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\n\
                          connection: close\r\n\r\n",
                    );
                });
            }
        });
        Ok(Self {
            address,
            arrived,
            release,
        })
    }

    /// Waits until a request is on its way.
    async fn arrived(&mut self) {
        self.arrived.recv().await;
    }

    /// Answers the oldest request that waits, or the next to come.
    fn release(&self) {
        let _ = self.release.send(());
    }
}

/// The fake Instapaper, except that the parse of some bookmarks fails with
/// the error that the test gives it: articles that Instapaper is too slow
/// for, or that it cannot parse. Every call of the parse is noted, in order,
/// with the ones that failed.
struct Picky {
    fake: FakeInstapaper,
    fails: Mutex<std::collections::HashMap<BookmarkId, ApiError>>,
    asked: Mutex<Vec<BookmarkId>>,
    /// The requests that run out of time are answered together, once all of
    /// them have been made, so that no answer comes between them.
    together: tokio::sync::Barrier,
}

impl Picky {
    /// `together` is how many of the requests that fail with a network error
    /// are made in a wave.
    fn new(fake: &FakeInstapaper, together: usize) -> Arc<Self> {
        Arc::new(Self {
            fake: fake.clone(),
            fails: Mutex::default(),
            asked: Mutex::default(),
            together: tokio::sync::Barrier::new(together),
        })
    }

    /// The parse of `bookmarks` fails with `error` from now on.
    fn fail(&self, bookmarks: &[BookmarkId], error: &ApiError) {
        let mut fails = self.fails.lock().unwrap_or_else(PoisonError::into_inner);
        for bookmark in bookmarks {
            fails.insert(*bookmark, error.clone());
        }
    }

    /// The parse works for every bookmark again.
    fn heal(&self) {
        self.fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// How many calls were made since the last time [`Self::asked`] was.
    fn count(&self) -> usize {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// The bookmarks asked since the last time, in the order of the calls.
    fn asked(&self) -> Vec<BookmarkId> {
        std::mem::take(&mut *self.asked.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl BookmarksApi for Picky {
    fn list_bookmarks(
        &self,
        request: &ListRequest,
    ) -> impl Future<Output = Result<BookmarkPage, ApiError>> + Send {
        self.fake.list_bookmarks(request)
    }

    fn sync_bookmarks(
        &self,
        request: &SyncRequest,
    ) -> impl Future<Output = Result<SyncPage, ApiError>> + Send {
        self.fake.sync_bookmarks(request)
    }

    fn save_bookmark(
        &self,
        request: &SaveRequest,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        self.fake.save_bookmark(request)
    }

    fn upload_bookmark(
        &self,
        request: &UploadRequest,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        self.fake.upload_bookmark(request)
    }

    fn update_bookmark(
        &self,
        id: BookmarkId,
        request: &UpdateRequest,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        self.fake.update_bookmark(id, request)
    }

    fn delete_bookmark(&self, id: BookmarkId) -> impl Future<Output = Result<(), ApiError>> + Send {
        self.fake.delete_bookmark(id)
    }

    fn move_bookmark(
        &self,
        id: BookmarkId,
        to: MoveTarget,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        self.fake.move_bookmark(id, to)
    }

    fn like_bookmark(
        &self,
        id: BookmarkId,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        self.fake.like_bookmark(id)
    }

    fn unlike_bookmark(
        &self,
        id: BookmarkId,
    ) -> impl Future<Output = Result<Bookmark, ApiError>> + Send {
        self.fake.unlike_bookmark(id)
    }

    fn tag_bookmark(
        &self,
        id: BookmarkId,
        request: &TagsRequest,
    ) -> impl Future<Output = Result<BookmarkTags, ApiError>> + Send {
        self.fake.tag_bookmark(id, request)
    }

    async fn parse_bookmark(
        &self,
        id: BookmarkId,
        request: &ParseRequest,
    ) -> Result<ParsedArticle, ApiError> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(id);
        let failure = self
            .fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned();
        match failure {
            Some(error) => {
                if matches!(error, ApiError::Network(_)) {
                    // Not for long: a call that no other joins is a test that
                    // went wrong, and fails all the same.
                    let _ =
                        tokio::time::timeout(Duration::from_secs(5), self.together.wait()).await;
                }
                Err(error)
            }
            None => self.fake.parse_bookmark(id, request).await,
        }
    }
}

/// The parse of the bookmarks of `ids`, `Picky`'s way.
async fn bookmarks_of(app: &App, ids: &[ItemId]) -> Result<Vec<BookmarkId>, Box<dyn Error>> {
    let mut bookmarks = Vec::new();
    for id in ids {
        bookmarks.push(app.bookmark(*id).await?);
    }
    Ok(bookmarks)
}

// --- The four cases ---------------------------------------------------------

#[tokio::test]
async fn what_is_not_archived_and_the_favorites_are_downloaded_and_the_rest_waits() -> TestResult {
    let app = App::new().await?;
    let inbox = app.on_instapaper(1, |_| {}).await?;
    let folder = app
        .on_instapaper(2, |item| item.folder_id = Some(FOLDER))
        .await?;
    let favorite = app
        .on_instapaper(3, |item| {
            item.archived = true;
            item.liked = true;
        })
        .await?;
    let archived = app.on_instapaper(4, |item| item.archived = true).await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    for id in [inbox, folder, favorite] {
        assert_eq!(app.ready(id).await?.source, ContentSource::Instapaper);
    }
    assert_eq!(app.text(archived).await?, Text::NotFetched);
    assert_eq!(app.parses(), 3);
    assert_eq!(report.texts_stored, 3);
    assert!(report.is_complete(), "{report:?}");

    // Until it is opened.
    assert_eq!(
        app.prefetcher.fetch_text(archived, Some(&parse)).await?,
        Fetched::Stored
    );
    assert_eq!(app.parses(), 4);
    assert!(app
        .ready(archived)
        .await?
        .markdown
        .contains("The text of 4"));
    Ok(())
}

#[tokio::test]
async fn an_archived_item_that_becomes_a_favorite_enters_the_next_cycle() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |item| item.archived = true).await?;
    let parse = app.connect().await?;
    assert_eq!(app.run(Some(&parse)).await, Report::default());

    app.library
        .call(move |connection| items::set_liked(connection, id, true))
        .await?;
    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_stored, 1);
    assert!(matches!(app.text(id).await?, Text::Ready(_)));
    Ok(())
}

#[tokio::test]
async fn archiving_an_item_that_was_downloaded_keeps_its_text() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |_| {}).await?;
    let parse = app.connect().await?;
    app.run(Some(&parse)).await;
    let before = app.ready(id).await?;

    app.library
        .call(move |connection| items::set_archived(connection, id, true).map(|_| ()))
        .await?;
    let report = app.run(Some(&parse)).await;

    assert_eq!(report, Report::default());
    assert_eq!(app.ready(id).await?, before);
    assert_eq!(app.parses(), 1);
    Ok(())
}

// --- Where the text comes from ---------------------------------------------

#[tokio::test]
async fn an_item_on_instapaper_is_parsed_and_the_others_are_extracted() -> TestResult {
    let mut app = App::new().await?;
    let served = app.serve("/post", page("The desk", ""), 1).await;
    let remote = app.on_instapaper(1, |_| {}).await?;
    let own = app.local(2, "/post", |_| {}).await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_stored, 2);
    assert_eq!(app.ready(remote).await?.source, ContentSource::Instapaper);
    let own = app.ready(own).await?;
    assert_eq!(own.source, ContentSource::Local);
    assert!(own.markdown.contains("walnut desk"), "{}", own.markdown);
    assert_eq!(app.parses(), 1);
    served.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn with_no_parse_not_a_single_call_reaches_the_api() -> TestResult {
    let mut app = App::new().await?;
    let served = app.serve("/post", page("The desk", ""), 1).await;
    // On Instapaper, with a page: the extraction does it.
    let address = app.address("/post");
    let with_page = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    // A private bookmark has no page: it waits for the switch.
    let private = app.on_instapaper(2, |item| item.url = None).await?;

    let report = app.run_alone().await;

    assert_eq!(app.ready(with_page).await?.source, ContentSource::Local);
    assert_eq!(app.text(private).await?, Text::NotFetched);
    assert_eq!((report.texts_stored, report.texts_left), (1, 1));
    assert!(report.is_complete());
    assert_eq!(app.calls(), 0);
    served.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn an_item_not_sent_to_instapaper_yet_is_extracted_from_its_page() -> TestResult {
    let mut app = App::new().await?;
    let served = app.serve("/post", page("The desk", ""), 1).await;
    let id = app
        .put(NewItem {
            url: Some(app.address("/post")),
            ..NewItem::new(Origin::Url, Residence::Instapaper, at(1))
        })
        .await?;
    let parse = app.connect().await?;

    app.run(Some(&parse)).await;

    assert_eq!(app.ready(id).await?.source, ContentSource::Local);
    assert_eq!(app.calls(), 0);
    served.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn the_text_has_the_words_and_the_direction_of_the_parse_when_it_gives_them() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |_| {}).await?;
    let plain = app.on_instapaper(2, |_| {}).await?;
    let mut full = parsed(Some("<p>The <b>walnut</b> desk of the old house.</p>"));
    full.content.words = Some(1234);
    full.content.paywalled = true;
    full.content.direction = Some("RTL ".to_owned());
    app.parses_as(id, full).await?;
    let english = "<p>The walnut desk stood by the window of the old house, and the \
                   morning light fell on its worn brass handles, as it did every day.</p>";
    app.parses_as(plain, parsed(Some(english))).await?;
    let parse = app.connect().await?;

    app.run(Some(&parse)).await;

    let full = app.ready(id).await?;
    assert_eq!(full.words, Some(1234));
    assert!(full.paywalled);
    assert_eq!(full.direction, Some(TextDirection::RightToLeft));
    assert_eq!(full.markdown, "The **walnut** desk of the old house.");
    assert_eq!(full.plain_text, "The walnut desk of the old house.");
    // What it does not say is measured.
    let bare = app.ready(plain).await?;
    let measured = measure(&bare.markdown);
    assert!(measured.words > 20);
    assert_eq!(bare.words, Some(measured.words));
    assert!(!bare.paywalled);
    assert_eq!(bare.direction, Some(TextDirection::LeftToRight));
    assert_eq!(bare.language.as_deref(), Some("en"));
    // The plain text is what the search reads.
    let found = app.sql(|connection| search(connection, "walnut")).await?;
    assert_eq!(found, [id, plain]);
    Ok(())
}

#[tokio::test]
async fn the_text_of_a_page_is_measured_and_cites_its_images() -> TestResult {
    let mut app = App::new().await?;
    let cited = app.address("/desk.png");
    let html = page("The desk", &format!("<img src=\"{cited}\">"));
    app.serve("/post", html, 1).await;
    let id = app.local(1, "/post", |_| {}).await?;

    app.run_alone().await;

    let content = app.ready(id).await?;
    assert_eq!(content.images, [cited]);
    assert!(content.words > Some(50), "{:?}", content.words);
    assert!(!content.paywalled);
    assert_eq!(content.language.as_deref(), Some("en"));
    assert_eq!(content.fetched_at, at(START));
    Ok(())
}

// --- Only what lives in Lectern ------------------------------------------------------

impl App {
    /// A cycle for the texts of what lives in Lectern alone, with no parse.
    async fn run_only_here(&self) -> Report {
        self.prefetcher
            .run_with(None::<Parse<FakeInstapaper>>, Scope::OnlyHere, None)
            .await
    }
}

#[tokio::test]
async fn a_cycle_only_for_what_lives_here_takes_the_texts_of_lectern_and_leaves_instapaper(
) -> TestResult {
    let mut app = App::new().await?;
    let mine = app.serve("/mine", page("My page", ""), 1).await;
    // The page of the item of Instapaper is not to be asked: its text is the
    // parse's, and not before the token works.
    let theirs = app.serve("/theirs", page("Their page", ""), 0).await;
    let (here, there) = (
        app.local(1, "/mine", |_| {}).await?,
        app.on_instapaper(2, |item| item.url = Some(app.address("/theirs")))
            .await?,
    );

    let report = app.run_only_here().await;

    assert_eq!(report.texts_stored, 1);
    assert_eq!((report.texts_postponed, report.texts_marked), (0, 0));
    assert!(matches!(app.text(here).await?, Text::Ready(_)));
    assert_eq!(app.text(there).await?, Text::NotFetched);
    assert_eq!(app.tries(there, "text").await?, None, "nothing was charged");
    assert_eq!(app.calls(), 0);
    mine.assert_async().await;
    theirs.assert_async().await;
    // The token works again: the item of Instapaper gets its parse.
    let parse = app.connect().await?;
    let report = app.run(Some(&parse)).await;
    assert_eq!(report.texts_stored, 1);
    assert_eq!(app.ready(there).await?.source, ContentSource::Instapaper);
    Ok(())
}

#[tokio::test]
async fn a_cycle_only_for_what_lives_here_still_downloads_the_images_of_all() -> TestResult {
    let mut app = App::new().await?;
    let down = app.refuse("/a.png", 500, 1).await;
    let id = app.on_instapaper(1, |_| {}).await?;
    let html = citing(&app, &["/a.png"]);
    app.parses_as(id, parsed(Some(&html))).await?;
    // The text came while the token worked; the image did not.
    let parse = app.connect().await?;
    let report = app.run(Some(&parse)).await;
    assert_eq!((report.texts_stored, report.images_postponed), (1, 1));
    down.assert_async().await;
    down.remove_async().await;
    let picture = app.picture("/a.png", 1).await;
    app.advance(HOUR + 1);

    let report = app.run_only_here().await;

    assert_eq!(report.images_done, 1);
    assert!(app.has_image("/a.png").await?);
    assert_eq!(app.pending(id).await?, None);
    picture.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_cycle_only_for_what_lives_here_keeps_the_items_that_were_spared_for_last() -> TestResult
{
    let app = App::new().await?;
    app.local(1, "/mine", |_| {}).await?;
    let there = app.on_instapaper(2, |_| {}).await?;
    app.prefetcher.session.keep_last(&[there]);

    app.run_only_here().await;

    // The list was read to the end, and the item of Instapaper is on it: it
    // stays in the set, though this cycle did not ask for it.
    assert_eq!(app.prefetcher.session.kept_last(), [there]);
    Ok(())
}

// --- What the page says of itself ---------------------------------------------------

/// A page with its title, and its author in the head.
fn page_by(title: &str, author: &str) -> String {
    page(title, "").replace(
        "</head>",
        &format!("<meta name=\"author\" content=\"{author}\"></head>"),
    )
}

impl App {
    async fn item(&self, id: ItemId) -> Result<crate::library::types::Item, Box<dyn Error>> {
        Ok(self
            .library
            .call(move |connection| items::get(connection, id))
            .await?)
    }
}

#[tokio::test]
async fn an_item_of_lectern_with_no_title_and_no_author_takes_the_ones_of_its_page() -> TestResult {
    let mut app = App::new().await?;
    app.serve("/post", page_by("The walnut desk", "Ana Souza"), 1)
        .await;
    let id = app.local(1, "/post", |_| {}).await?;
    assert_eq!(app.item(id).await?.title, None);

    let report = app.run_alone().await;

    assert_eq!(report.texts_stored, 1);
    let item = app.item(id).await?;
    assert_eq!(item.title.as_deref(), Some("The walnut desk"));
    assert_eq!(item.author.as_deref(), Some("Ana Souza"));
    Ok(())
}

#[tokio::test]
async fn what_the_item_has_is_never_replaced_by_what_its_page_says() -> TestResult {
    let mut app = App::new().await?;
    app.serve("/one", page_by("The page's title", "Page Author"), 1)
        .await;
    app.serve("/two", page_by("The page's title", "Page Author"), 1)
        .await;
    let (titled, authored) = (
        app.local(1, "/one", |item| {
            item.title = Some("My own title".to_owned());
        })
        .await?,
        app.local(2, "/two", |item| item.author = Some("Me".to_owned()))
            .await?,
    );

    app.run_alone().await;

    let item = app.item(titled).await?;
    assert_eq!(item.title.as_deref(), Some("My own title"));
    assert_eq!(item.author.as_deref(), Some("Page Author"));
    let item = app.item(authored).await?;
    assert_eq!(item.title.as_deref(), Some("The page's title"));
    assert_eq!(item.author.as_deref(), Some("Me"));
    Ok(())
}

#[tokio::test]
async fn an_item_of_instapaper_keeps_what_its_bookmark_has_though_its_page_gave_the_text(
) -> TestResult {
    let mut app = App::new().await?;
    app.serve("/post", page_by("The page's title", "Page Author"), 1)
        .await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    app.fake.set_parse_unavailable(app.bookmark(id).await?);
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_stored, 1);
    assert_eq!(app.ready(id).await?.source, ContentSource::Local);
    let item = app.item(id).await?;
    assert_eq!((item.title, item.author), (None, None));
    Ok(())
}

#[tokio::test]
async fn a_page_with_no_title_and_no_author_leaves_the_item_as_it_is() -> TestResult {
    let mut app = App::new().await?;
    app.serve("/post", page("", ""), 1).await;
    let id = app.local(1, "/post", |_| {}).await?;

    app.run_alone().await;

    let item = app.item(id).await?;
    assert_eq!((item.title, item.author), (None, None));
    assert!(matches!(app.text(id).await?, Text::Ready(_)));
    Ok(())
}

#[tokio::test]
async fn an_item_that_opens_takes_the_title_of_its_page_too() -> TestResult {
    let mut app = App::new().await?;
    app.serve("/post", page_by("The walnut desk", "Ana Souza"), 1)
        .await;
    let id = app.local(1, "/post", |_| {}).await?;

    let fetched = app
        .prefetcher
        .fetch_text(id, None::<&Parse<FakeInstapaper>>)
        .await?;

    assert_eq!(fetched, Fetched::Stored);
    let item = app.item(id).await?;
    assert_eq!(item.title.as_deref(), Some("The walnut desk"));
    assert_eq!(item.author.as_deref(), Some("Ana Souza"));
    Ok(())
}

#[test]
fn what_a_page_called_itself_is_not_in_the_debug() {
    let titles = Titles {
        title: Some("A very private title".to_owned()),
        author: Some("A private author".to_owned()),
    };
    let printed = format!("{titles:?}");
    assert!(!printed.contains("private"), "{printed}");
}

// --- When there is no text ----------------------------------------------------

#[tokio::test]
async fn when_the_parse_has_no_text_the_page_is_tried_before_the_item_is_marked() -> TestResult {
    let mut app = App::new().await?;
    let served = app.serve("/post", page("The desk", ""), 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    app.fake.set_parse_unavailable(app.bookmark(id).await?);
    let parse = app.connect().await?;

    app.run(Some(&parse)).await;

    assert_eq!(app.ready(id).await?.source, ContentSource::Local);
    assert_eq!(app.parses(), 1);
    served.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_parse_with_no_text_and_no_page_marks_the_item_for_good() -> TestResult {
    let app = App::new().await?;
    let parse = app.connect().await?;
    let mut ids = Vec::new();
    // No body, a blank one, one with nothing left once it is cleaned, and the
    // 400.
    for (n, body) in [
        (1, None),
        (2, Some("")),
        (3, Some(" \n ")),
        (4, Some("<p> </p>")),
    ] {
        let id = app.on_instapaper(n, |item| item.url = None).await?;
        app.parses_as(id, parsed(body)).await?;
        ids.push(id);
    }
    let id = app.on_instapaper(5, |item| item.url = None).await?;
    app.fake.set_parse_unavailable(app.bookmark(id).await?);
    ids.push(id);

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_marked, 5);
    for id in &ids {
        assert_eq!(app.text(*id).await?, Text::Unavailable);
        // Instapaper is who said there is no text.
        let source: ContentSource = {
            let id = *id;
            app.sql(move |connection| {
                connection.query_row(
                    "SELECT source FROM content WHERE item_id = ?1",
                    [id],
                    |row| row.get(0),
                )
            })
            .await?
        };
        assert_eq!(source, ContentSource::Instapaper);
    }
    // Not asked again.
    app.advance(DAY);
    assert_eq!(app.run(Some(&parse)).await, Report::default());
    assert_eq!(app.parses(), 5);
    Ok(())
}

#[tokio::test]
async fn a_page_that_is_gone_marks_the_item_and_is_not_asked_again() -> TestResult {
    let mut app = App::new().await?;
    let gone = app.refuse("/post", 404, 1).await;
    let id = app.local(1, "/post", |_| {}).await?;

    let report = app.run_alone().await;
    app.advance(3 * DAY);
    let later = app.run_alone().await;

    assert_eq!(report.texts_marked, 1);
    assert_eq!(later, Report::default());
    assert_eq!(app.text(id).await?, Text::Unavailable);
    let (source, marked_at): (ContentSource, i64) = app
        .sql(move |connection| {
            connection.query_row(
                "SELECT source, fetched_at FROM content WHERE item_id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })
        .await?;
    assert_eq!(source, ContentSource::Local);
    // Marked when it was given up, not at some other time.
    assert_eq!(marked_at, START);
    gone.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_network_failure_does_not_mark_and_the_wait_grows() -> TestResult {
    let app = App::new().await?;
    let id = app
        .put(NewItem {
            url: Some(NOBODY.to_owned()),
            ..NewItem::new(Origin::Url, Residence::Local, at(1))
        })
        .await?;

    let first = app.run_alone().await;
    assert_eq!(first.texts_postponed, 1);
    assert_eq!(app.text(id).await?, Text::NotFetched);
    assert_eq!(app.tries(id, "text").await?, Some((1, Some(START + HOUR))));

    // Not before the wait is over.
    app.advance(HOUR - 1);
    assert_eq!(app.run_alone().await, Report::default());
    app.advance(1);
    assert_eq!(app.run_alone().await.texts_postponed, 1);
    assert_eq!(
        app.tries(id, "text").await?,
        Some((2, Some(START + HOUR + 2 * HOUR)))
    );
    Ok(())
}

#[tokio::test]
async fn a_page_with_no_article_is_given_up_on_the_third_day() -> TestResult {
    let mut app = App::new().await?;
    let empty = app.serve("/post", String::new(), 3).await;
    let id = app.local(1, "/post", |_| {}).await?;

    assert_eq!(app.run_alone().await.texts_postponed, 1);
    assert_eq!(app.tries(id, "text").await?, Some((1, Some(START + DAY))));
    // The same day, nothing.
    app.advance(DAY - 1);
    assert_eq!(app.run_alone().await, Report::default());
    app.advance(1);
    assert_eq!(app.run_alone().await.texts_postponed, 1);
    assert_eq!(app.text(id).await?, Text::NotFetched);
    app.advance(DAY);
    let third = app.run_alone().await;

    assert_eq!((third.texts_marked, third.texts_postponed), (1, 0));
    assert_eq!(app.text(id).await?, Text::Unavailable);
    empty.assert_async().await;
    Ok(())
}

// --- When the parse fails --------------------------------------------------------

#[tokio::test]
async fn after_three_failed_parses_the_page_comes_first() -> TestResult {
    let mut app = App::new().await?;
    let served = app.serve("/post", page("The desk", ""), 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    app.fake
        .script_on(Endpoint::ParseBookmark, vec![Step::Fail(server_error()); 3]);
    let parse = app.connect().await?;

    for (parses, waited) in [(1, HOUR), (2, 2 * HOUR), (3, 4 * HOUR)] {
        let report = app.run(Some(&parse)).await;
        assert_eq!(report.texts_postponed, 1);
        assert_eq!(app.parses(), parses);
        assert_eq!(app.text(id).await?, Text::NotFetched);
        app.advance(waited);
    }
    // The fourth time the parse is left alone.
    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_stored, 1);
    assert_eq!(app.parses(), 3);
    assert_eq!(app.ready(id).await?.source, ContentSource::Local);
    served.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn when_the_page_fails_too_after_three_failed_parses_the_item_is_marked() -> TestResult {
    let mut app = App::new().await?;
    app.refuse("/post", 404, 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    // The fourth time the page comes first and fails, and then the parse is
    // asked, and says it has no text.
    app.fake.script_on(
        Endpoint::ParseBookmark,
        [
            Step::Fail(server_error()),
            Step::Fail(server_error()),
            Step::Fail(server_error()),
            Step::Fail(ApiError::ContentUnavailable),
        ],
    );
    let parse = app.connect().await?;
    for waited in [HOUR, 2 * HOUR, 4 * HOUR] {
        app.run(Some(&parse)).await;
        app.advance(waited);
    }

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_marked, 1);
    assert_eq!(app.parses(), 4);
    assert_eq!(app.text(id).await?, Text::Unavailable);
    Ok(())
}

#[tokio::test]
async fn a_parse_that_fails_too_is_no_reason_to_mark_what_the_page_says_is_gone() -> TestResult {
    let mut app = App::new().await?;
    app.refuse("/post", 404, 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    app.fake
        .script_on(Endpoint::ParseBookmark, vec![Step::Fail(server_error()); 4]);
    let parse = app.connect().await?;
    for waited in [HOUR, 2 * HOUR, 4 * HOUR] {
        app.run(Some(&parse)).await;
        app.advance(waited);
    }

    let report = app.run(Some(&parse)).await;

    // Nobody said that Instapaper has no text.
    assert_eq!((report.texts_marked, report.texts_postponed), (0, 1));
    assert_eq!(app.parses(), 4);
    assert_eq!(app.text(id).await?, Text::NotFetched);
    Ok(())
}

#[tokio::test]
async fn a_page_that_is_gone_is_marked_at_the_seventh_failure_of_a_parse_that_always_fails(
) -> TestResult {
    // The page is gone for good and the parse always fails, with a 500 or with
    // an answer that cannot be read: nobody would ever say that there is no
    // text.
    for error in [server_error(), ApiError::InvalidResponse] {
        let mut app = App::new().await?;
        let gone = app.refuse("/post", 404, 4).await;
        let address = app.address("/post");
        let id = app
            .on_instapaper(1, |item| item.url = Some(address))
            .await?;
        app.fake
            .script_on(Endpoint::ParseBookmark, vec![Step::Fail(error.clone()); 7]);
        let parse = app.connect().await?;
        // Three tries of the parse, and then the page first, which fails, and
        // the parse after it.
        for waited in [HOUR, 2 * HOUR, 4 * HOUR, DAY, DAY, DAY] {
            let report = app.run(Some(&parse)).await;
            assert_eq!((report.texts_marked, report.texts_postponed), (0, 1));
            app.advance(waited);
        }
        let tries = app.tries(id, "text").await?;
        assert_eq!(tries.map(|(tries, _)| tries), Some(6), "{error:?}");

        let report = app.run(Some(&parse)).await;

        assert_eq!((report.texts_marked, report.texts_postponed), (1, 0));
        assert_eq!(app.text(id).await?, Text::Unavailable, "{error:?}");
        assert_eq!(app.parses(), 7);
        gone.assert_async().await;
        // Opening it asks again, as for any that was marked.
        assert!(matches!(
            app.prefetcher.fetch_text(id, Some(&parse)).await,
            Ok(Fetched::Stored)
        ));
    }
    Ok(())
}

#[tokio::test]
async fn a_silence_of_the_parse_never_marks_what_the_count_of_the_days_would() -> TestResult {
    let mut app = App::new().await?;
    // A week with the switch off: the page is gone each day, and the count of
    // the item holds each of them.
    let gone = app.refuse("/post", 404, 6 + 3 + 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    for _ in 0..6 {
        let report = app.run_alone().await;
        assert_eq!((report.texts_marked, report.texts_postponed), (0, 1));
        app.advance(DAY);
    }
    assert_eq!(
        app.tries(id, "text").await?.map(|(tries, _)| tries),
        Some(6)
    );
    let parse = app.connect().await?;

    // The switch is on, and the parse does not answer: it may be the article,
    // or Instapaper, and it says nothing of the text. Not now, and not at the
    // tries that come.
    for later in 0..3 {
        app.fake.script_on(
            Endpoint::ParseBookmark,
            [Step::Fail(ApiError::Network(RequestFailure::Timeout))],
        );
        let report = app.run(Some(&parse)).await;
        assert_eq!(report.parse_stopped, None, "{later}");
        assert_eq!(
            (report.texts_marked, report.texts_postponed),
            (0, 1),
            "{later}"
        );
        assert_eq!(app.text(id).await?, Text::NotFetched, "{later}");
        app.advance(DAY);
    }
    assert_eq!(
        app.tries(id, "text").await?.map(|(tries, _)| tries),
        Some(9)
    );

    // An answer of Instapaper that fails with the item does, and at once:
    // the count is past the seventh.
    app.fake
        .script_on(Endpoint::ParseBookmark, [Step::Fail(server_error())]);
    let report = app.run(Some(&parse)).await;
    assert_eq!((report.texts_marked, report.texts_postponed), (1, 0));
    assert_eq!(app.text(id).await?, Text::Unavailable);
    gone.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_body_that_breaks_is_a_silence_and_never_marks() -> TestResult {
    let mut app = App::new().await?;
    let gone = app.refuse("/post", 404, 3).await;
    let address = app.address("/post");
    let id = page_first(&app, 1, &address).await?;
    app.sql(move |connection| {
        connection.execute("UPDATE fetches SET attempts = 6 WHERE item_id = ?1", [id])
    })
    .await?;
    let parse = app.connect().await?;
    for _ in 0..3 {
        app.fake.script_on(
            Endpoint::ParseBookmark,
            [Step::Fail(ApiError::Network(RequestFailure::Body))],
        );
        let report = app.run(Some(&parse)).await;
        assert_eq!((report.texts_marked, report.texts_postponed), (0, 1));
        app.advance(DAY);
    }
    assert_eq!(app.text(id).await?, Text::NotFetched);
    gone.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_page_that_is_gone_is_not_marked_while_the_account_is_refused() -> TestResult {
    let mut app = App::new().await?;
    let gone = app.refuse("/post", 404, 10).await;
    let address = app.address("/post");
    let id = page_first(&app, 1, &address).await?;
    app.fake.script_on(
        Endpoint::ParseBookmark,
        vec![Step::Fail(ApiError::Unauthorized); 10],
    );
    let parse = app.connect().await?;
    // Ten days, and the token is no good in each of them: Instapaper was
    // asked, and said nothing of the text.
    for _ in 0..10 {
        let report = app.run(Some(&parse)).await;
        assert_eq!(report.parse_stopped, Some(ParseStop::Unauthorized));
        assert_eq!((report.texts_marked, report.texts_postponed), (0, 1));
        app.advance(DAY);
    }
    assert_eq!(app.text(id).await?, Text::NotFetched);
    gone.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_page_that_is_gone_is_not_marked_for_the_days_that_the_parse_is_not_at_hand() -> TestResult
{
    let mut app = App::new().await?;
    // Ten days with the switch off, and Instapaper never asked.
    let gone = app.refuse("/post", 404, 11).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    for _ in 0..10 {
        let report = app.run_alone().await;
        assert_eq!((report.texts_marked, report.texts_postponed), (0, 1));
        app.advance(DAY);
    }
    assert_eq!(app.text(id).await?, Text::NotFetched);

    // The switch is on again, and Instapaper has the text.
    let parse = app.connect().await?;
    assert_eq!(app.run(Some(&parse)).await.texts_stored, 1);
    assert_eq!(app.ready(id).await?.source, ContentSource::Instapaper);
    gone.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_parse_that_is_back_is_asked_when_the_page_fails_after_three_tries() -> TestResult {
    let mut app = App::new().await?;
    // Three failures of Instapaper, and then a page that is down.
    let down = app.refuse("/post", 503, 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    app.fake
        .script_on(Endpoint::ParseBookmark, vec![Step::Fail(server_error()); 3]);
    let parse = app.connect().await?;
    for waited in [HOUR, 2 * HOUR, 4 * HOUR] {
        app.run(Some(&parse)).await;
        app.advance(waited);
    }

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_stored, 1);
    assert_eq!(app.parses(), 4);
    assert_eq!(app.ready(id).await?.source, ContentSource::Instapaper);
    down.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_page_that_failed_while_the_switch_was_off_does_not_close_the_parse() -> TestResult {
    let mut app = App::new().await?;
    let down = app.refuse("/post", 503, 4).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    for waited in [HOUR, 2 * HOUR, 4 * HOUR] {
        assert_eq!(app.run_alone().await.texts_postponed, 1);
        app.advance(waited);
    }
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_stored, 1);
    assert_eq!(app.parses(), 1);
    assert_eq!(app.ready(id).await?.source, ContentSource::Instapaper);
    down.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn the_parse_that_stops_in_the_try_after_the_page_leaves_the_item_waiting() -> TestResult {
    let mut app = App::new().await?;
    app.refuse("/post", 404, 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    let parse = app.connect().await?;
    for waited in [HOUR, 2 * HOUR, 4 * HOUR] {
        app.fake
            .script_on(Endpoint::ParseBookmark, [Step::Fail(server_error())]);
        app.run(Some(&parse)).await;
        app.advance(waited);
    }
    app.fake.script_on(
        Endpoint::ParseBookmark,
        [Step::Fail(ApiError::Unauthorized)],
    );

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.parse_stopped, Some(ParseStop::Unauthorized));
    assert_eq!((report.texts_marked, report.texts_postponed), (0, 1));
    assert_eq!(app.text(id).await?, Text::NotFetched);
    Ok(())
}

#[tokio::test]
async fn an_item_with_a_bookmark_is_not_marked_while_the_parse_is_not_at_hand() -> TestResult {
    let mut app = App::new().await?;
    let gone = app.refuse("/post", 404, 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;

    let report = app.run_alone().await;

    assert_eq!((report.texts_marked, report.texts_postponed), (0, 1));
    assert_eq!(app.text(id).await?, Text::NotFetched);
    assert_eq!(app.tries(id, "text").await?, Some((1, Some(START + DAY))));
    // The switch is on again, and Instapaper has the text.
    let parse = app.connect().await?;
    app.advance(DAY);
    assert_eq!(app.run(Some(&parse)).await.texts_stored, 1);
    assert_eq!(app.ready(id).await?.source, ContentSource::Instapaper);
    gone.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_body_that_does_not_convert_falls_to_the_page() -> TestResult {
    let mut app = App::new().await?;
    let served = app.serve("/post", page("The desk", ""), 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    let huge = format!("<p>{}</p>", "a".repeat(MAX_HTML + 1));
    app.parses_as(id, parsed(Some(&huge))).await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_stored, 1);
    assert_eq!(app.ready(id).await?.source, ContentSource::Local);
    served.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_body_that_does_not_convert_and_no_page_marks_the_item() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |item| item.url = None).await?;
    let huge = format!("<p>{}</p>", "a".repeat(MAX_HTML + 1));
    app.parses_as(id, parsed(Some(&huge))).await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_marked, 1);
    assert_eq!(app.text(id).await?, Text::Unavailable);
    Ok(())
}

#[tokio::test]
async fn the_timeout_of_the_parse_is_the_items_and_stops_no_other() -> TestResult {
    let mut app = App::new().await?;
    let served = app.serve("/post", page("The desk", ""), 1).await;
    // More than a page of items, one of which the parse fails with.
    let mut ids = Vec::new();
    for n in 1..=i64::from(PAGE) + 5 {
        let address = app.address("/post");
        ids.push(
            app.on_instapaper(n, |item| item.url = Some(address))
                .await?,
        );
    }
    let timeout = ApiError::Network(RequestFailure::Timeout);
    app.fake
        .script_on(Endpoint::ParseBookmark, [Step::Fail(timeout.clone())]);
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.parse_stopped, None);
    assert!(report.is_complete(), "{report:?}");
    assert_eq!((report.texts_stored, report.texts_postponed), (24, 1));
    let mut slow = None;
    for id in ids {
        if app.text(id).await? == Text::NotFetched {
            slow = Some(id);
        }
    }
    let slow = slow.ok_or("every text was stored")?;
    assert_eq!(
        app.tries(slow, "text").await?,
        Some((1, Some(START + HOUR)))
    );
    // After three, the page.
    for waited in [HOUR, 2 * HOUR] {
        app.advance(waited);
        app.fake
            .script_on(Endpoint::ParseBookmark, [Step::Fail(timeout.clone())]);
        assert_eq!(app.run(Some(&parse)).await.texts_postponed, 1);
    }
    app.advance(4 * HOUR);
    assert_eq!(app.run(Some(&parse)).await.texts_stored, 1);
    assert_eq!(app.ready(slow).await?.source, ContentSource::Local);
    served.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_parse_that_stays_silent_is_left_alone_at_the_third_and_charges_no_item() -> TestResult {
    let mut app = App::new().await?;
    let served = app.serve("/post", page("The desk", ""), 0).await;
    let mut ids = Vec::new();
    for n in 1..=12 {
        let address = app.address("/post");
        ids.push(
            app.on_instapaper(n, |item| item.url = Some(address))
                .await?,
        );
    }
    let parse = app.connect().await?;
    let timeout = ApiError::Network(RequestFailure::Timeout);

    // Three cycles, enough to push every item that was charged to its page.
    // Each begins with three that were not spared before, which are in flight
    // together: the ones that were are asked for last.
    for cycle in 1..=3 {
        app.fake.script_on(
            Endpoint::ParseBookmark,
            vec![Step::Fail(timeout.clone()); AT_ONCE],
        );
        let report = held_together(&app, &parse).await?;

        assert_eq!(
            report.parse_stopped,
            Some(ParseStop::Unreachable),
            "{cycle}"
        );
        assert!(!report.is_complete());
        assert_eq!(
            (
                report.texts_stored,
                report.texts_postponed,
                report.texts_left
            ),
            (0, 0, 12),
            "{cycle}"
        );
        assert_eq!(
            app.parses(),
            cycle * AT_ONCE,
            "no more than the ones in flight"
        );
        for id in &ids {
            assert_eq!(app.tries(*id, "text").await?, None, "{cycle}");
        }
    }

    // Instapaper is back: every text is its own, and no page was asked.
    let report = app.run(Some(&parse)).await;
    assert_eq!(report.texts_stored, 12);
    assert!(report.is_complete(), "{report:?}");
    for id in ids {
        assert_eq!(app.ready(id).await?.source, ContentSource::Instapaper);
    }
    served.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn silences_with_an_answer_between_are_the_items_own() -> TestResult {
    let app = App::new().await?;
    let mut ids = Vec::new();
    for n in 1..=9 {
        ids.push(app.on_instapaper(n, |_| {}).await?);
    }
    let timeout = ApiError::Network(RequestFailure::Timeout);
    // Two in a row, and then an answer, each time: never three. The answer
    // is a failure of the server in one, which is an answer all the same.
    let fail = Step::Fail(timeout);
    app.fake.script_on(
        Endpoint::ParseBookmark,
        [
            fail.clone(),
            fail.clone(),
            Step::Fail(server_error()),
            fail.clone(),
            fail.clone(),
            Step::Answer,
            fail.clone(),
            fail,
            Step::Answer,
        ],
    );
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.parse_stopped, None);
    assert!(report.is_complete(), "{report:?}");
    assert_eq!((report.texts_stored, report.texts_postponed), (2, 7));
    let mut charged = 0;
    for id in ids {
        if app.text(id).await? == Text::NotFetched {
            assert_eq!(app.tries(id, "text").await?, Some((1, Some(START + HOUR))));
            charged += 1;
        }
    }
    assert_eq!(charged, 7);
    Ok(())
}

#[tokio::test]
async fn the_charge_of_a_silence_is_written_at_the_end_of_its_page() -> TestResult {
    let app = App::new().await?;
    let mut pages = HeldPages::start(1)?;
    // The oldest is on the second page, and its page does not come.
    let own = app
        .local(0, "/post", |item| item.url = Some(pages.address.clone()))
        .await?;
    let mut ids = Vec::new();
    for n in 1..=i64::from(PAGE) {
        ids.push(app.on_instapaper(n, |_| {}).await?);
    }
    let timeout = ApiError::Network(RequestFailure::Timeout);
    app.fake
        .script_on(Endpoint::ParseBookmark, [Step::Fail(timeout)]);
    let parse = app.connect().await?;
    let (prefetcher, parse) = (app.prefetcher.clone(), parse.clone());
    let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });
    pages.arrived().await;

    // The first page is done, and the cycle is on the second.
    let mut waiting = Vec::new();
    for id in ids {
        if app.text(id).await? == Text::NotFetched {
            waiting.push(id);
        }
    }
    assert_eq!(waiting.len(), 1);
    let row = app.tries(waiting[0], "text").await?;
    assert_eq!(row, Some((1, Some(START + HOUR))));
    pages.release();
    let report = cycle.await?;
    assert_eq!((report.texts_stored, report.texts_postponed), (19, 2));
    assert_eq!(app.text(own).await?, Text::NotFetched);
    Ok(())
}

#[tokio::test]
async fn a_parse_asked_after_the_page_that_stays_silent_counts_too() -> TestResult {
    let mut app = App::new().await?;
    let down = app.refuse("/post", 500, 3).await;
    let mut ids = Vec::new();
    for n in 1..=3 {
        let address = app.address("/post");
        ids.push(
            app.on_instapaper(n, |item| item.url = Some(address))
                .await?,
        );
    }
    // After three failed tries the page comes first, and the parse after it.
    for id in &ids {
        app.sql({
            let id = *id;
            move |connection| {
                connection.execute(
                    "INSERT INTO fetches (item_id, kind, attempts) VALUES (?1, 'text', 3)",
                    [id],
                )
            }
        })
        .await?;
    }
    let timeout = ApiError::Network(RequestFailure::Timeout);
    app.fake
        .script_on(Endpoint::ParseBookmark, vec![Step::Fail(timeout); AT_ONCE]);
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.parse_stopped, Some(ParseStop::Unreachable));
    assert_eq!(app.parses(), AT_ONCE);
    // The page failed with each of them, and that is theirs.
    assert_eq!(report.texts_postponed, 3);
    for id in ids {
        assert_eq!(
            app.tries(id, "text").await?,
            Some((4, Some(START + 8 * HOUR)))
        );
    }
    down.assert_async().await;
    Ok(())
}

// --- The items that a stop of silences spared ---------------------------------

#[tokio::test]
async fn three_slow_articles_at_the_top_do_not_lock_the_prefetch() -> TestResult {
    let app = App::new().await?;
    let mut ids = Vec::new();
    for n in 1..=60 {
        ids.push(app.on_instapaper(n, |_| {}).await?);
    }
    // The three newest are the ones that Instapaper never parses in time.
    let slow = bookmarks_of(&app, &ids[57..]).await?;
    let api = Picky::new(&app.fake, 3);
    api.fail(&slow, &ApiError::Network(RequestFailure::Timeout));
    app.connect().await?;
    let parse = Parse {
        api: Arc::clone(&api),
        account: ACCOUNT,
    };

    // The first cycle cannot tell them from an Instapaper that is down.
    let report = app.run(Some(&parse)).await;
    assert_eq!(report.parse_stopped, Some(ParseStop::Unreachable));
    assert_eq!(
        (
            report.texts_stored,
            report.texts_postponed,
            report.texts_left
        ),
        (0, 0, 60)
    );
    assert_eq!(api.asked().len(), 3);

    // The ones that came after it are the first to be had, and the three
    // are asked for last.
    let report = app.run(Some(&parse)).await;
    assert_eq!(
        (
            report.texts_stored,
            report.texts_postponed,
            report.texts_left
        ),
        (57, 0, 3)
    );
    assert_eq!(report.parse_stopped, Some(ParseStop::Unreachable));
    let asked = api.asked();
    assert_eq!(asked.len(), 60);
    let mut last: Vec<_> = asked[57..].iter().map(|bookmark| bookmark.0).collect();
    last.sort_unstable();
    assert_eq!(
        last,
        slow.iter().map(|bookmark| bookmark.0).collect::<Vec<_>>()
    );
    for (n, id) in ids.iter().enumerate() {
        let had = matches!(app.text(*id).await?, Text::Ready(_));
        assert_eq!(had, n < 57, "{n}");
        // Nobody was charged: it is Instapaper that looks silent.
        assert_eq!(app.tries(*id, "text").await?, None, "{n}");
    }

    // And so are the next cycles, whose only items they are.
    for cycle in 3..=6 {
        let report = app.run(Some(&parse)).await;
        assert_eq!((report.texts_stored, report.texts_left), (0, 3), "{cycle}");
        assert_eq!(api.asked().len(), 3, "{cycle}");
    }

    // Instapaper parses them at last, and they are items like the others.
    api.heal();
    let report = app.run(Some(&parse)).await;
    assert_eq!(report.texts_stored, 3);
    assert!(report.is_complete(), "{report:?}");
    assert_eq!(app.prefetcher.session.kept_last(), []);
    Ok(())
}

#[tokio::test]
async fn the_third_silence_that_comes_after_a_page_keeps_the_items_held_for_last() -> TestResult {
    let app = App::new().await?;
    let mut pages = HeldPages::start(1)?;
    // Two items that the parse does not answer for, and an older one whose
    // page comes first, and fails: its parse is asked after the page, and is
    // silent too, the third in a row.
    let (a, b) = (
        app.on_instapaper(3, |_| {}).await?,
        app.on_instapaper(2, |_| {}).await?,
    );
    let c = page_first(&app, 1, &pages.address).await?;
    let silent = bookmarks_of(&app, &[a, b, c]).await?;
    let api = Picky::new(&app.fake, 1);
    api.fail(&silent, &ApiError::Network(RequestFailure::Timeout));
    app.connect().await?;
    let parse = Parse {
        api: Arc::clone(&api),
        account: ACCOUNT,
    };
    let (prefetcher, cycle_parse) = (app.prefetcher.clone(), parse.clone());
    let cycle = tokio::spawn(async move { prefetcher.run(Some(cycle_parse)).await });
    pages.arrived().await;
    // The two that were asked are silent, and only then does the page fail.
    while api.count() < 2 {
        tokio::task::yield_now().await;
    }
    pages.release();
    let report = cycle.await?;

    assert_eq!(report.parse_stopped, Some(ParseStop::Unreachable));
    // The page failed with the oldest, and that is its own charge.
    assert_eq!(report.texts_postponed, 1);
    assert_eq!(app.tries(c, "text").await?.map(|(tries, _)| tries), Some(4));
    assert_eq!(app.tries(a, "text").await?, None);
    assert_eq!(app.tries(b, "text").await?, None);
    let mut kept = app.prefetcher.session.kept_last();
    kept.sort_by_key(|id| id.0);
    assert_eq!(kept, [a, b]);
    Ok(())
}

#[tokio::test]
async fn the_items_kept_for_last_are_asked_after_every_page_and_no_item_is_skipped_or_repeated(
) -> TestResult {
    let app = App::new().await?;
    // Three pages: 45 to 26, 25 to 6, and 5 to 1.
    let mut ids = Vec::new();
    for n in 1..=45 {
        ids.push(app.on_instapaper(n, |_| {}).await?);
    }
    let kept = [ids[44], ids[29], ids[14], ids[2]];
    app.prefetcher.session.keep_last(&kept);
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_stored, 45);
    assert!(report.is_complete(), "{report:?}");
    let asked: Vec<_> = app
        .fake
        .calls_to(Endpoint::ParseBookmark)
        .iter()
        .filter_map(|call| match call {
            Call::ParseBookmark(bookmark, _) => Some(bookmark.0),
            _ => None,
        })
        .collect();
    assert_eq!(asked.len(), 45);
    let mut all = asked.clone();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 45, "none twice");
    let mut last = Vec::new();
    for id in kept {
        last.push(app.bookmark(id).await?.0);
    }
    let mut tail = asked[41..].to_vec();
    tail.sort_unstable();
    last.sort_unstable();
    assert_eq!(tail, last);
    assert_eq!(app.prefetcher.session.kept_last(), []);
    Ok(())
}

#[tokio::test]
async fn what_was_spared_the_longest_ago_is_asked_first_of_those_kept_for_last() -> TestResult {
    let app = App::new().await?;
    // A page and one: the last of the order is alone in the last batch.
    let mut ids = Vec::new();
    for n in 1..=21 {
        ids.push(app.on_instapaper(n, |_| {}).await?);
    }
    // The oldest was spared the longest ago, and the newest the last time:
    // the other way round from the list.
    app.prefetcher.session.keep_last(&ids);
    let parse = app.connect().await?;

    assert_eq!(app.run(Some(&parse)).await.texts_stored, 21);

    let asked = app.fake.calls_to(Endpoint::ParseBookmark);
    assert_eq!(asked.len(), 21);
    let Some(Call::ParseBookmark(last, _)) = asked.last() else {
        return Err("no call".into());
    };
    assert_eq!(*last, app.bookmark(ids[20]).await?);
    Ok(())
}

#[tokio::test]
async fn an_item_leaves_the_set_when_it_is_answered_charged_or_gone() -> TestResult {
    let app = App::new().await?;
    let mut ids = Vec::new();
    for n in 1..=5 {
        // The parse of the fourth has no text, and it has no page to try.
        ids.push(
            app.on_instapaper(n, |item| {
                if n == 4 {
                    item.url = None;
                }
            })
            .await?,
        );
    }
    let [stored, failed, gone, unavailable, held] = ids[..] else {
        return Err("five items".into());
    };
    let bookmarks = bookmarks_of(&app, &ids).await?;
    let api = Picky::new(&app.fake, 1);
    api.fail(&bookmarks[1..2], &server_error());
    api.fail(&bookmarks[3..4], &ApiError::ContentUnavailable);
    api.fail(&bookmarks[4..], &ApiError::Network(RequestFailure::Timeout));
    // The one that the library lost is not listed any more.
    app.sql(move |connection| connection.execute("DELETE FROM items WHERE id = ?1", [gone]))
        .await?;
    app.prefetcher
        .session
        .keep_last(&[stored, failed, gone, unavailable, held]);
    app.connect().await?;
    let parse = Parse {
        api,
        account: ACCOUNT,
    };

    let report = app.run(Some(&parse)).await;

    // An answer, a failure of the item, a mark, and a silence that nothing
    // after it says is Instapaper's: charged at the end of the texts.
    assert_eq!(
        (
            report.texts_stored,
            report.texts_postponed,
            report.texts_marked
        ),
        (1, 2, 1)
    );
    assert_eq!(app.prefetcher.session.kept_last(), []);
    Ok(())
}

#[tokio::test]
async fn a_walk_that_was_cut_short_keeps_the_set() -> TestResult {
    let app = App::new().await?;
    // The second page is never read: the first fails.
    let mut ids = Vec::new();
    for n in 1..=i64::from(PAGE) + 5 {
        ids.push(app.on_instapaper(n, |_| {}).await?);
    }
    app.sql(|connection| {
        connection.execute_batch(
            "CREATE TRIGGER no_text BEFORE INSERT ON content
             BEGIN SELECT RAISE(ABORT, 'no text'); END",
        )
    })
    .await?;
    let kept = [ItemId(9_999), ids[1]];
    app.prefetcher.session.keep_last(&kept);
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert!(
        matches!(report.stopped, Some(Stop::Library(_))),
        "{report:?}"
    );
    assert_eq!(app.prefetcher.session.kept_last(), kept);
    Ok(())
}

#[tokio::test]
async fn a_complete_walk_keeps_only_the_items_that_are_still_listed() -> TestResult {
    let app = App::new().await?;
    // One that nobody can fetch yet, which stays in the list; one that waits
    // for tomorrow; and one that the library does not have.
    let stays = app.on_instapaper(1, |item| item.url = None).await?;
    let waits = app.on_instapaper(2, |_| {}).await?;
    app.sql(move |connection| {
        connection.execute(
            "INSERT INTO fetches (item_id, kind, attempts, not_before) VALUES (?1, 'text', 1, ?2)",
            params![waits, START + DAY],
        )
    })
    .await?;
    app.prefetcher
        .session
        .keep_last(&[ItemId(9_999), waits, stays]);

    let report = app.run_alone().await;

    assert_eq!(report.texts_left, 1);
    assert_eq!(app.prefetcher.session.kept_last(), [stays]);
    Ok(())
}

#[tokio::test]
async fn the_pause_of_a_429_and_a_parse_left_alone_keep_the_items_in_the_set() -> TestResult {
    let app = App::new().await?;
    let mut ids = Vec::new();
    for n in 1..=3 {
        ids.push(app.on_instapaper(n, |_| {}).await?);
    }
    app.prefetcher.session.keep_last(&ids);
    app.prefetcher.session.pause(ACCOUNT, at(START + HOUR));
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    // Nobody was asked, and nobody was told anything.
    assert_eq!(app.parses(), 0);
    assert_eq!((report.texts_stored, report.texts_left), (0, 3));
    assert_eq!(app.prefetcher.session.kept_last(), ids);

    // The account is refused: the same.
    app.advance(2 * HOUR);
    app.fake.script_on(
        Endpoint::ParseBookmark,
        [Step::Fail(ApiError::Unauthorized)],
    );
    let report = app.run(Some(&parse)).await;
    assert_eq!(report.parse_stopped, Some(ParseStop::Unauthorized));
    assert_eq!(report.texts_stored, 0);
    assert_eq!(app.prefetcher.session.kept_last(), ids);
    Ok(())
}

#[tokio::test]
async fn with_no_parse_the_items_kept_for_last_come_from_their_pages_and_leave_the_set(
) -> TestResult {
    let mut app = App::new().await?;
    let served = app.serve("/post", page("The desk", ""), 2).await;
    let mut ids = Vec::new();
    for n in 1..=2 {
        let address = app.address("/post");
        ids.push(
            app.on_instapaper(n, |item| item.url = Some(address))
                .await?,
        );
    }
    app.prefetcher.session.keep_last(&ids);

    let report = app.run_alone().await;

    assert_eq!(report.texts_stored, 2);
    assert_eq!(app.prefetcher.session.kept_last(), []);
    served.assert_async().await;
    Ok(())
}

#[test]
fn what_is_kept_for_last_goes_to_the_back_again_when_it_is_spared_again() {
    let session = Session::default();
    let ids: Vec<_> = (1..=4).map(ItemId).collect();
    session.keep_last(&ids[..3]);
    session.keep_last(&[ids[0], ids[3]]);
    assert_eq!(session.kept_last(), [ids[1], ids[2], ids[0], ids[3]]);

    session.forget_last(ids[2]);
    session.forget_last(ItemId(9));
    assert_eq!(session.kept_last(), [ids[1], ids[0], ids[3]]);

    session.prune_last(&HashSet::from([ids[0], ids[1]]));
    assert_eq!(session.kept_last(), [ids[1], ids[0]]);
}

#[tokio::test]
async fn an_item_with_no_page_is_never_marked_for_the_failures_of_the_server() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |item| item.url = None).await?;
    app.fake
        .script_on(Endpoint::ParseBookmark, vec![Step::Fail(server_error()); 5]);
    let parse = app.connect().await?;

    for _ in 0..6 {
        app.run(Some(&parse)).await;
        app.advance(DAY);
    }

    // The sixth try was answered.
    assert_eq!(app.parses(), 6);
    assert!(matches!(app.text(id).await?, Text::Ready(_)));
    Ok(())
}

#[tokio::test]
async fn the_failure_of_one_item_stops_no_other() -> TestResult {
    let app = App::new().await?;
    let mut ids = Vec::new();
    for n in 1..=3 {
        ids.push(app.on_instapaper(n, |_| {}).await?);
    }
    app.fake
        .script_on(Endpoint::ParseBookmark, [Step::Fail(server_error())]);
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!((report.texts_stored, report.texts_postponed), (2, 1));
    assert!(report.is_complete());
    let mut waiting = Vec::new();
    for id in &ids {
        if app.text(*id).await? == Text::NotFetched {
            waiting.push(*id);
        }
    }
    assert_eq!(waiting.len(), 1);
    assert_eq!(
        app.tries(waiting[0], "text").await?,
        Some((1, Some(START + HOUR)))
    );
    // It is tried again in the next cycle that comes after its wait.
    app.advance(HOUR);
    assert_eq!(app.run(Some(&parse)).await.texts_stored, 1);
    Ok(())
}

#[tokio::test]
async fn a_wait_that_a_server_asks_counts_up_to_a_day() -> TestResult {
    for (asked, waited) in [
        (Duration::from_hours(5), 5 * HOUR),
        (Duration::from_hours(240), DAY),
        (Duration::MAX, DAY),
        (Duration::from_secs(60), HOUR),
    ] {
        let app = App::new().await?;
        let id = app.on_instapaper(1, |_| {}).await?;
        app.fake.script_on(
            Endpoint::ParseBookmark,
            [Step::Fail(ApiError::Server {
                status: 503,
                retry_after: Some(asked),
            })],
        );
        let parse = app.connect().await?;

        app.run(Some(&parse)).await;

        assert_eq!(LONGEST_WAIT.as_secs(), DAY);
        let row = app.tries(id, "text").await?;
        assert_eq!(row, Some((1, Some(START + waited))), "{asked:?}");
    }
    Ok(())
}

#[tokio::test]
async fn a_429_is_respected_in_the_cycle_and_in_the_ones_that_follow() -> TestResult {
    let app = App::new().await?;
    let mut ids = Vec::new();
    for n in 1..=5 {
        ids.push(app.on_instapaper(n, |_| {}).await?);
    }
    let limited = ApiError::RateLimited {
        retry_after: Some(Duration::from_secs(600)),
    };
    app.fake
        .script_on(Endpoint::ParseBookmark, [Step::Fail(limited)]);
    // Three calls are in flight, and the first of them is the one refused.
    let mut holds: Vec<_> = (0..AT_ONCE)
        .map(|_| app.fake.hold_next(Endpoint::ParseBookmark))
        .collect();
    let parse = app.connect().await?;
    let prefetcher = app.prefetcher.clone();
    let cycle = tokio::spawn({
        let parse = parse.clone();
        async move { prefetcher.run(Some(parse)).await }
    });
    for hold in &mut holds {
        hold.arrived().await;
    }
    let mut holds = holds.into_iter();
    if let Some(first) = holds.next() {
        first.release();
    }
    // The place it leaves is taken by an item that must not ask.
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    for hold in holds {
        hold.release();
    }
    let report = cycle.await?;

    assert_eq!(app.parses(), AT_ONCE);
    let until = at(START + 600);
    assert_eq!(report.parse_stopped, Some(ParseStop::RateLimited { until }));
    assert!(!report.is_complete());
    assert_eq!((report.texts_stored, report.texts_left), (2, 3));
    // Nobody paid for it.
    for id in &ids {
        assert_eq!(app.tries(*id, "text").await?, None);
    }
    // Still within the wait: not a call.
    app.advance(599);
    let again = app.run(Some(&parse)).await;
    assert_eq!(app.parses(), AT_ONCE);
    assert_eq!(again.parse_stopped, Some(ParseStop::RateLimited { until }));
    // Then the rest comes.
    app.advance(1);
    let last = app.run(Some(&parse)).await;
    assert_eq!(last.texts_stored, 3);
    assert!(last.is_complete(), "{last:?}");
    assert_eq!(app.parses(), AT_ONCE + 3);
    Ok(())
}

#[tokio::test]
async fn a_429_that_asks_for_a_year_is_a_day() -> TestResult {
    let app = App::new().await?;
    app.on_instapaper(1, |_| {}).await?;
    app.fake.script_on(
        Endpoint::ParseBookmark,
        [Step::Fail(ApiError::RateLimited {
            retry_after: Some(Duration::from_hours(8760)),
        })],
    );
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    let until = at(START + DAY);
    assert_eq!(report.parse_stopped, Some(ParseStop::RateLimited { until }));
    Ok(())
}

#[tokio::test]
async fn what_the_account_cannot_do_stops_the_parse_and_charges_no_item() -> TestResult {
    for (error, stop) in [
        (ApiError::Unauthorized, ParseStop::Unauthorized),
        (ApiError::QuotaExhausted, ParseStop::QuotaExhausted),
        (
            ApiError::Network(RequestFailure::Dns),
            ParseStop::Unreachable,
        ),
        (ApiError::NotFound, ParseStop::Refused),
    ] {
        let app = App::new().await?;
        let id = app.on_instapaper(1, |_| {}).await?;
        app.fake
            .script_on(Endpoint::ParseBookmark, [Step::Fail(error.clone())]);
        let parse = app.connect().await?;

        let report = app.run(Some(&parse)).await;

        assert_eq!(report.parse_stopped, Some(stop), "{error:?}");
        assert!(!report.is_complete());
        assert_eq!(app.text(id).await?, Text::NotFetched);
        assert_eq!(app.tries(id, "text").await?, None);
        // The next cycle goes on as if nothing had happened.
        assert_eq!(app.run(Some(&parse)).await.texts_stored, 1);
    }
    Ok(())
}

// --- What changes while the parse is on its way -------------------------------

#[tokio::test]
async fn a_text_that_came_meanwhile_is_not_written_over() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |_| {}).await?;
    let parse = app.connect().await?;
    let held = Held::begin(&app, &parse).await;
    app.library
        .call(move |connection| {
            let mine = Content {
                markdown: "Mine".to_owned(),
                plain_text: "Mine".to_owned(),
                words: None,
                paywalled: false,
                direction: None,
                language: None,
                images: Vec::new(),
                source: ContentSource::Local,
                fetched_at: at(5),
            };
            content::store(connection, id, &mine)
        })
        .await?;

    let report = held.end().await?;

    assert_eq!((report.texts_stored, report.texts_left), (0, 1));
    assert_eq!(app.ready(id).await?.markdown, "Mine");
    Ok(())
}

#[tokio::test]
async fn a_failure_of_the_old_address_is_not_charged_to_the_new_home() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |_| {}).await?;
    app.fake
        .script_on(Endpoint::ParseBookmark, [Step::Fail(server_error())]);
    let parse = app.connect().await?;
    let held = Held::begin(&app, &parse).await;
    app.sql(move |connection| {
        connection.execute(
            "UPDATE items SET url = 'https://example.org/new' WHERE id = ?1",
            [id],
        )
    })
    .await?;

    let report = held.end().await?;

    assert_eq!((report.texts_postponed, report.texts_left), (0, 1));
    assert_eq!(app.tries(id, "text").await?, None);
    Ok(())
}

#[tokio::test]
async fn a_mark_for_the_old_bookmark_is_not_put_on_the_new_one() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |item| item.url = None).await?;
    app.fake.set_parse_unavailable(app.bookmark(id).await?);
    let parse = app.connect().await?;
    let held = Held::begin(&app, &parse).await;
    app.sql(move |connection| {
        connection.execute("UPDATE items SET remote_id = 999 WHERE id = ?1", [id])
    })
    .await?;

    let report = held.end().await?;

    assert_eq!((report.texts_marked, report.texts_left), (0, 1));
    assert_eq!(app.text(id).await?, Text::NotFetched);
    Ok(())
}

#[tokio::test]
async fn an_item_deleted_during_the_download_is_no_failure() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |_| {}).await?;
    let parse = app.connect().await?;
    let held = Held::begin(&app, &parse).await;
    app.library
        .call(move |connection| items::delete(connection, id))
        .await?;

    let report = held.end().await?;

    assert_eq!((report.texts_stored, report.texts_left), (0, 1));
    assert!(report.is_complete(), "{report:?}");
    Ok(())
}

#[tokio::test]
async fn a_text_of_an_account_that_is_gone_is_not_stored() -> TestResult {
    for undo in [
        "UPDATE sync_state SET account_id = 8",
        "DELETE FROM settings WHERE key = 'instapaper.sync'",
    ] {
        let app = App::new().await?;
        let id = app.on_instapaper(1, |_| {}).await?;
        let parse = app.connect().await?;
        let held = Held::begin(&app, &parse).await;
        app.sql(move |connection| connection.execute_batch(undo))
            .await?;

        let report = held.end().await?;

        assert_eq!(app.text(id).await?, Text::NotFetched, "{undo}");
        assert_eq!(report.parse_stopped, Some(ParseStop::AccountChanged));
        assert_eq!(report.texts_left, 1);
    }
    Ok(())
}

#[tokio::test]
async fn a_text_from_the_page_does_not_need_the_account_that_changed_meanwhile() -> TestResult {
    let mut app = App::new().await?;
    app.serve("/post", page("The desk", ""), 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| item.url = Some(address))
        .await?;
    app.fake.set_parse_unavailable(app.bookmark(id).await?);
    let parse = app.connect().await?;
    let held = Held::begin(&app, &parse).await;
    app.sql(|connection| connection.execute("UPDATE sync_state SET account_id = 8", []))
        .await?;

    let report = held.end().await?;

    assert_eq!(app.ready(id).await?.source, ContentSource::Local);
    assert_eq!((report.texts_stored, report.parse_stopped), (1, None));
    Ok(())
}

#[tokio::test]
async fn a_refusal_of_the_account_keeps_the_items_that_wait_from_asking() -> TestResult {
    let app = App::new().await?;
    for n in 1..=5 {
        app.on_instapaper(n, |_| {}).await?;
    }
    app.fake.script_on(
        Endpoint::ParseBookmark,
        [Step::Fail(ApiError::Unauthorized)],
    );
    let mut holds: Vec<_> = (0..AT_ONCE)
        .map(|_| app.fake.hold_next(Endpoint::ParseBookmark))
        .collect();
    let parse = app.connect().await?;
    let prefetcher = app.prefetcher.clone();
    let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });
    for hold in &mut holds {
        hold.arrived().await;
    }
    let mut holds = holds.into_iter();
    if let Some(first) = holds.next() {
        first.release();
    }
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    for hold in holds {
        hold.release();
    }
    let report = cycle.await?;

    assert_eq!(app.parses(), AT_ONCE);
    assert_eq!(report.parse_stopped, Some(ParseStop::Unauthorized));
    assert_eq!((report.texts_stored, report.texts_left), (2, 3));
    Ok(())
}

#[tokio::test]
async fn the_parse_is_not_asked_once_the_switch_is_off() -> TestResult {
    let app = App::new().await?;
    app.on_instapaper(1, |_| {}).await?;
    let parse = app.connect().await?;
    app.sql(|connection| {
        connection.execute("DELETE FROM settings WHERE key = 'instapaper.sync'", [])
    })
    .await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.parse_stopped, Some(ParseStop::AccountChanged));
    assert_eq!(app.calls(), 0);
    Ok(())
}

/// An item on Instapaper whose page is `address` and that has failed three
/// times: the page comes first, and the parse after it if the page fails.
async fn page_first(app: &App, n: i64, address: &str) -> Result<ItemId, Box<dyn Error>> {
    let address = address.to_owned();
    let id = app
        .on_instapaper(n, |item| item.url = Some(address))
        .await?;
    app.sql(move |connection| {
        connection.execute(
            "INSERT INTO fetches (item_id, kind, attempts) VALUES (?1, 'text', 3)",
            [id],
        )
    })
    .await?;
    Ok(id)
}

#[tokio::test]
async fn the_parse_that_comes_after_the_page_is_not_asked_once_the_switch_is_off() -> TestResult {
    for undo in [
        "UPDATE sync_state SET account_id = 8",
        "DELETE FROM settings WHERE key = 'instapaper.sync'",
    ] {
        let app = App::new().await?;
        let mut pages = HeldPages::start(1)?;
        let id = page_first(&app, 1, &pages.address).await?;
        let parse = app.connect().await?;
        let (prefetcher, parse) = (app.prefetcher.clone(), parse.clone());
        let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });
        pages.arrived().await;
        // While the page is on its way.
        app.sql(move |connection| connection.execute_batch(undo))
            .await?;
        pages.release();

        let report = cycle.await?;

        assert_eq!(app.calls(), 0, "{undo}");
        assert_eq!(
            report.parse_stopped,
            Some(ParseStop::AccountChanged),
            "{undo}"
        );
        // The page failed with it, and that is the item's.
        assert_eq!(report.texts_postponed, 1, "{undo}");
        let row = app.tries(id, "text").await?;
        assert_eq!(row, Some((4, Some(START + 8 * HOUR))), "{undo}");
    }
    Ok(())
}

#[tokio::test]
async fn the_parse_that_comes_after_the_page_is_not_asked_once_another_item_was_refused(
) -> TestResult {
    let limited = ApiError::RateLimited {
        retry_after: Some(Duration::from_mins(10)),
    };
    for (error, stop) in [
        (ApiError::Unauthorized, ParseStop::Unauthorized),
        (
            limited,
            ParseStop::RateLimited {
                until: at(START + 600),
            },
        ),
    ] {
        let app = App::new().await?;
        let mut pages = HeldPages::start(1)?;
        // The newest, which the parse refuses, and the older one, whose page
        // is on its way.
        let refused = app.on_instapaper(2, |_| {}).await?;
        let slow = page_first(&app, 1, &pages.address).await?;
        app.fake
            .script_on(Endpoint::ParseBookmark, [Step::Fail(error.clone())]);
        // The refusal is held until the other has gone to its page, or it
        // would have stopped the parse before the other looked.
        let mut refusal = app.fake.hold_next(Endpoint::ParseBookmark);
        let parse = app.connect().await?;
        let (prefetcher, parse) = (app.prefetcher.clone(), parse.clone());
        let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });
        pages.arrived().await;
        refusal.arrived().await;
        refusal.release();
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
        pages.release();

        let report = cycle.await?;

        assert_eq!(app.parses(), 1, "{error:?}");
        assert_eq!(report.parse_stopped, Some(stop), "{error:?}");
        assert_eq!(app.tries(refused, "text").await?, None);
        let row = app.tries(slow, "text").await?;
        assert_eq!(row, Some((4, Some(START + 8 * HOUR))), "{error:?}");
    }
    Ok(())
}

#[tokio::test]
async fn the_parse_that_comes_after_the_page_is_not_asked_once_the_item_changed() -> TestResult {
    for change in [
        "UPDATE items SET url = 'https://example.org/new' WHERE id = ?1",
        "UPDATE items SET remote_id = 999 WHERE id = ?1",
        "INSERT INTO content (item_id, state, markdown, plain_text, source, fetched_at)
         VALUES (?1, 'ready', 'Mine', 'Mine', 'local', 5)",
        "DELETE FROM items WHERE id = ?1",
    ] {
        let app = App::new().await?;
        let mut pages = HeldPages::start(1)?;
        let id = page_first(&app, 1, &pages.address).await?;
        let parse = app.connect().await?;
        let (prefetcher, parse) = (app.prefetcher.clone(), parse.clone());
        let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });
        pages.arrived().await;
        app.sql(move |connection| connection.execute(change, [id]))
            .await?;
        pages.release();

        let report = cycle.await?;

        assert_eq!(app.calls(), 0, "{change}");
        assert_eq!(
            (report.texts_postponed, report.texts_left),
            (0, 1),
            "{change}"
        );
        assert_eq!(report.parse_stopped, None, "{change}");
    }
    Ok(())
}

#[tokio::test]
async fn a_future_dropped_while_the_parse_is_on_its_way_leaves_nothing() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |_| {}).await?;
    let parse = app.connect().await?;
    let held = Held::begin(&app, &parse).await;

    held.cycle.abort();
    let _ = held.cycle.await;
    held.hold.release();

    assert_eq!(app.text(id).await?, Text::NotFetched);
    assert_eq!(app.tries(id, "text").await?, None);
    assert_eq!(app.run(Some(&parse)).await.texts_stored, 1);
    Ok(())
}

// --- Pages of the lists --------------------------------------------------------

#[tokio::test]
async fn a_cycle_goes_to_the_end_of_the_list_past_the_items_that_stay_in_it() -> TestResult {
    let mut app = App::new().await?;
    let pages = app
        .server
        .mock("GET", Matcher::Regex("^/p".to_owned()))
        .with_header("content-type", "text/html")
        .with_body(page("The desk", ""))
        .expect(5)
        .create_async()
        .await;
    // More than two pages of private bookmarks, the newest of all, which stay
    // in the list as long as there is no parse.
    for n in 100..145 {
        app.on_instapaper(n, |item| item.url = None).await?;
    }
    let mut own = Vec::new();
    for n in 1..=5 {
        own.push(app.local(n, &format!("/p{n}"), |_| {}).await?);
    }

    // A cycle that reads the same page again does not end.
    let report = tokio::time::timeout(Duration::from_secs(30), app.run_alone()).await?;

    assert_eq!((report.texts_stored, report.texts_left), (5, 45));
    for id in own {
        assert!(matches!(app.text(id).await?, Text::Ready(_)));
    }
    pages.assert_async().await;
    // The next cycle begins again at the first.
    assert_eq!(app.run_alone().await.texts_left, 45);
    Ok(())
}

#[tokio::test]
async fn an_item_that_got_its_text_while_it_waited_for_its_turn_is_not_asked_for_it() -> TestResult
{
    let app = App::new().await?;
    // The newest come first: the three of them are in flight, the oldest waits.
    let waiting = app.on_instapaper(1, |_| {}).await?;
    for n in (2_i64..).take(AT_ONCE) {
        app.on_instapaper(n, |_| {}).await?;
    }
    let mut holds: Vec<_> = (0..AT_ONCE)
        .map(|_| app.fake.hold_next(Endpoint::ParseBookmark))
        .collect();
    let parse = app.connect().await?;
    let prefetcher = app.prefetcher.clone();
    let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });
    for hold in &mut holds {
        hold.arrived().await;
    }
    app.library
        .call(move |connection| {
            let mine = Content {
                markdown: "Mine".to_owned(),
                plain_text: "Mine".to_owned(),
                words: None,
                paywalled: false,
                direction: None,
                language: None,
                images: Vec::new(),
                source: ContentSource::Local,
                fetched_at: at(5),
            };
            content::store(connection, waiting, &mine)
        })
        .await?;
    for hold in holds {
        hold.release();
    }

    let report = cycle.await?;

    assert_eq!(app.parses(), AT_ONCE, "the parse was asked for the fourth");
    assert_eq!((report.texts_stored, report.texts_left), (3, 1));
    assert_eq!(app.ready(waiting).await?.markdown, "Mine");
    Ok(())
}

#[tokio::test]
async fn a_failure_of_the_library_ends_the_texts_at_the_end_of_the_page() -> TestResult {
    let app = App::new().await?;
    // Two pages: a failure in the first must keep the second from beginning.
    for n in 1..=i64::from(PAGE) + 5 {
        app.on_instapaper(n, |_| {}).await?;
    }
    app.sql(|connection| {
        connection.execute_batch(
            "CREATE TRIGGER no_text BEFORE INSERT ON content
             BEGIN SELECT RAISE(ABORT, 'no text'); END",
        )
    })
    .await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert!(
        matches!(report.stopped, Some(Stop::Library(_))),
        "{report:?}"
    );
    assert_eq!(app.parses(), PAGE as usize);
    Ok(())
}

// --- How many at once ------------------------------------------------------------

#[tokio::test]
async fn no_more_than_three_items_are_in_flight() -> TestResult {
    let app = App::new().await?;
    for n in 1..=7 {
        app.on_instapaper(n, |_| {}).await?;
    }
    let mut holds: Vec<_> = (0..7)
        .map(|_| app.fake.hold_next(Endpoint::ParseBookmark))
        .collect();
    let parse = app.connect().await?;
    let prefetcher = app.prefetcher.clone();
    let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });
    for hold in holds.iter_mut().take(AT_ONCE) {
        hold.arrived().await;
    }
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }

    assert_eq!(app.parses(), AT_ONCE);
    let mut holds = holds.into_iter();
    if let Some(first) = holds.next() {
        first.release();
    }
    while app.parses() == AT_ONCE {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(app.parses(), AT_ONCE + 1);
    for hold in holds {
        hold.release();
    }
    assert_eq!(cycle.await?.texts_stored, 7);
    Ok(())
}

#[tokio::test]
async fn a_cycle_that_is_dropped_does_not_give_the_turn_back_while_the_conversion_runs(
) -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |_| {}).await?;
    // The largest body there is, which takes long to convert.
    let paragraph = "<p>Some words, in a paragraph of the text.</p>";
    let body = paragraph.repeat(MAX_HTML / paragraph.len() - 1);
    app.parses_as(id, parsed(Some(&body))).await?;
    let parse = app.connect().await?;
    let prefetcher = app.prefetcher.clone();
    let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });
    let turns = &app.prefetcher.heavy;
    let begun = async {
        while turns.available_permits() == HEAVY {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), begun).await?;

    cycle.abort();
    assert!(cycle.await.is_err());

    // The thread is still at it, and the turn is its own.
    assert_eq!(turns.available_permits(), HEAVY - 1);
    let ended = async {
        while turns.available_permits() < HEAVY {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), ended).await?;
    Ok(())
}

#[tokio::test]
async fn two_cycles_at_once_charge_a_failure_once() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |_| {}).await?;
    app.fake
        .script_on(Endpoint::ParseBookmark, vec![Step::Fail(server_error()); 2]);
    let parse = app.connect().await?;

    let (first, second) = tokio::join!(app.run(Some(&parse)), app.run(Some(&parse)));

    assert_eq!(app.parses(), 1);
    assert_eq!(first.texts_postponed + second.texts_postponed, 1);
    assert_eq!(app.tries(id, "text").await?, Some((1, Some(START + HOUR))));
    Ok(())
}

/// The clock of `app`, but it panics at its `nth` reading, counted from 0.
fn clock_that_fails_at(app: &App, nth: usize) -> impl Fn() -> Timestamp + Send + Sync + 'static {
    let (reads, clock) = (AtomicUsize::new(0), Arc::clone(&app.clock));
    move || {
        assert_ne!(reads.fetch_add(1, Ordering::Relaxed), nth, "a task fails");
        at(clock.load(Ordering::Relaxed))
    }
}

#[tokio::test]
async fn a_task_of_the_texts_that_panics_is_counted_and_its_item_put_off() -> TestResult {
    let mut app = App::new().await?;
    app.serve("/post", page("The desk", ""), 1).await;
    let id = app.local(1, "/post", |_| {}).await?;
    // An item that a stop spared, whose task fails: it is charged, which
    // puts it among the others.
    app.prefetcher.session.keep_last(&[id]);
    // The clock is read once to list the items, and then by the task of the
    // item, which fails.
    let failing = clock_that_fails_at(&app, 1);
    app.prefetcher = app.prefetcher.clone().with_clock(failing);

    let report = app.run_alone().await;

    assert_eq!(report.tasks_lost, 1);
    assert_eq!(report.stopped, None);
    assert!(!report.is_complete());
    assert_eq!((report.texts_stored, report.texts_postponed), (0, 1));
    assert_eq!(app.prefetcher.session.kept_last(), []);
    assert_eq!(app.text(id).await?, Text::NotFetched);
    // As for any failure: an hour, so the item that repeats does not hold the
    // others.
    assert_eq!(app.tries(id, "text").await?, Some((1, Some(START + HOUR))));
    Ok(())
}

#[tokio::test]
async fn a_task_that_panics_does_not_end_the_cycle_for_the_older_items() -> TestResult {
    let mut app = App::new().await?;
    let pages = app
        .server
        .mock("GET", Matcher::Regex("^/p".to_owned()))
        .with_header("content-type", "text/html")
        .with_body(page("The desk", ""))
        .expect(22 + 1)
        .create_async()
        .await;
    // More than a page: the one that panics is on the first, and the cycle
    // goes on to the second.
    let mut ids = Vec::new();
    for n in 1..=i64::from(PAGE) + 2 {
        ids.push(app.local(n, &format!("/p{n}"), |_| {}).await?);
    }
    let failing = clock_that_fails_at(&app, 1);
    app.prefetcher = app.prefetcher.clone().with_clock(failing);

    let report = app.run_alone().await;

    assert_eq!(report.tasks_lost, 1);
    assert_eq!(report.stopped, None);
    assert!(!report.is_complete());
    assert_eq!((report.texts_stored, report.texts_postponed), (21, 1));
    // The next cycle, after the hour, has the one that was put off.
    app.advance(HOUR);
    let again = app.run_alone().await;
    assert_eq!(again.texts_stored, 1, "{again:?}");
    for id in ids {
        assert!(matches!(app.text(id).await?, Text::Ready(_)));
    }
    // The 22 pages, and the one of the item that panicked asked again.
    pages.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_task_of_the_images_that_panics_is_counted_and_its_item_put_off() -> TestResult {
    let mut app = App::new().await?;
    let picture = app.picture("/desk.png", 1).await;
    let cited = app.address("/desk.png");
    app.serve(
        "/post",
        page("The desk", &format!("<img src=\"{cited}\">")),
        1,
    )
    .await;
    let id = app.local(1, "/post", |_| {}).await?;
    // The text list, the text, the image list, and then the task of the item.
    let failing = clock_that_fails_at(&app, 3);
    app.prefetcher = app.prefetcher.clone().with_clock(failing);

    let report = app.run_alone().await;

    assert_eq!(report.tasks_lost, 1);
    assert_eq!(report.stopped, None);
    assert!(!report.is_complete());
    assert_eq!(report.texts_stored, 1);
    assert_eq!((report.images_done, report.images_postponed), (0, 1));
    // The image came, and the library was told only to wait.
    picture.assert_async().await;
    assert!(app.pending(id).await?.is_some());
    assert_eq!(
        app.tries(id, "images").await?,
        Some((1, Some(START + HOUR)))
    );
    Ok(())
}

#[tokio::test]
async fn a_cycle_goes_to_the_end_of_the_images_past_the_items_that_stay_in_it() -> TestResult {
    let mut app = App::new().await?;
    app.picture("/cover.png", 1).await;
    let cover = app.address("/cover.png");
    for n in 1..=i64::from(PAGE) + 5 {
        let cover = cover.clone();
        app.on_instapaper(n, |item| item.image_url = Some(cover))
            .await?;
    }
    // What is told of an item is not written, as when it changed meanwhile:
    // the item stays in the list.
    app.sql(|connection| {
        connection.execute_batch(
            "CREATE TRIGGER stays BEFORE DELETE ON fetches
             WHEN old.kind = 'images' BEGIN SELECT RAISE(IGNORE); END",
        )
    })
    .await?;
    let parse = app.connect().await?;

    let report = tokio::time::timeout(Duration::from_secs(30), app.run(Some(&parse))).await?;

    assert_eq!(report.images_done, PAGE + 5);
    assert!(report.is_complete(), "{report:?}");
    Ok(())
}

#[tokio::test]
async fn the_longest_wait_of_the_images_of_an_item_is_the_one_it_takes() -> TestResult {
    for order in [["/login.png", "/down.png"], ["/down.png", "/login.png"]] {
        let mut app = App::new().await?;
        app.server
            .mock("GET", "/login.png")
            .with_header("content-type", "text/html")
            .with_body("<p>Log in</p>")
            .create_async()
            .await;
        app.refuse("/down.png", 503, 1).await;
        let html = citing(&app, &order);
        let id = app.on_instapaper(1, |_| {}).await?;
        app.parses_as(id, parsed(Some(&html))).await?;
        let parse = app.connect().await?;

        app.run(Some(&parse)).await;

        // A day for the page that is not an image, and an hour for the other.
        assert_eq!(
            app.tries(id, "images").await?,
            Some((1, Some(START + DAY))),
            "{order:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn opening_stores_no_text_of_an_account_that_went_away_meanwhile() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |item| item.archived = true).await?;
    let parse = app.connect().await?;
    let mut hold = app.fake.hold_next(Endpoint::ParseBookmark);
    let prefetcher = app.prefetcher.clone();
    let opening = tokio::spawn(async move { prefetcher.fetch_text(id, Some(&parse)).await });
    hold.arrived().await;
    app.library
        .call(|connection| INSTAPAPER_SYNC.write(connection, &false))
        .await?;
    hold.release();

    let opened = opening.await?;

    assert_eq!(opened, Ok(Fetched::Stale));
    assert_eq!(app.text(id).await?, Text::NotFetched);
    Ok(())
}

#[tokio::test]
async fn the_conversions_wait_for_their_turn() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |_| {}).await?;
    let parse = app.connect().await?;
    let turns = u32::try_from(HEAVY)?;
    let taken = app
        .prefetcher
        .heavy
        .clone()
        .acquire_many_owned(turns)
        .await?;
    let prefetcher = app.prefetcher.clone();
    let cycle = tokio::spawn(async move { prefetcher.run(Some(parse)).await });

    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(app.text(id).await?, Text::NotFetched);
    assert_eq!(app.parses(), 1);
    drop(taken);

    assert_eq!(cycle.await?.texts_stored, 1);
    assert_eq!(app.prefetcher.heavy.available_permits(), HEAVY);
    Ok(())
}

#[tokio::test]
async fn the_extraction_takes_a_turn_too() -> TestResult {
    let mut app = App::new().await?;
    app.serve("/post", page("The desk", ""), 1).await;
    let id = app.local(1, "/post", |_| {}).await?;
    let turns = u32::try_from(HEAVY)?;
    let taken = app
        .prefetcher
        .heavy
        .clone()
        .acquire_many_owned(turns)
        .await?;
    let prefetcher = app.prefetcher.clone();
    let cycle = tokio::spawn(async move { prefetcher.run(None::<Parse<FakeInstapaper>>).await });

    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(app.text(id).await?, Text::NotFetched);
    drop(taken);

    assert_eq!(cycle.await?.texts_stored, 1);
    assert_eq!(app.prefetcher.heavy.available_permits(), HEAVY);
    Ok(())
}

// --- The images ---------------------------------------------------------------------

#[tokio::test]
async fn the_cover_and_the_images_of_the_text_are_downloaded() -> TestResult {
    let mut app = App::new().await?;
    let mocks = [
        app.picture("/cover.png", 1).await,
        app.picture("/a.png", 1).await,
        app.picture("/b.png", 1).await,
    ];
    let html = citing(&app, &["/a.png", "/b.png"]);
    let cover = app.address("/cover.png");
    let id = app
        .on_instapaper(1, |item| item.image_url = Some(cover))
        .await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    for path in ["/cover.png", "/a.png", "/b.png"] {
        assert!(app.has_image(path).await?, "{path}");
    }
    assert_eq!((report.texts_stored, report.images_done), (1, 1));
    assert!(report.is_complete());
    assert_eq!(app.pending(id).await?, None);
    for mock in mocks {
        mock.assert_async().await;
    }
    Ok(())
}

// --- What arrives, item by item -----------------------------------------------------

#[tokio::test]
async fn each_text_and_each_set_of_images_is_told_as_it_arrives() -> TestResult {
    let mut app = App::new().await?;
    let mocks = [
        app.picture("/a.png", 1).await,
        app.picture("/b.png", 1).await,
    ];
    let (one, two) = (
        app.on_instapaper(1, |_| {}).await?,
        app.on_instapaper(2, |_| {}).await?,
    );
    let html = citing(&app, &["/a.png"]);
    app.parses_as(one, parsed(Some(&html))).await?;
    let html = citing(&app, &["/b.png"]);
    app.parses_as(two, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    let (report, told) = app.run_told(Some(&parse)).await;

    assert_eq!((report.texts_stored, report.images_done), (2, 2));
    // Each item's text comes before its images; the items run together, so
    // the order between them is not fixed.
    for id in [one, two] {
        let of_item: Vec<_> = told.iter().filter(|(item, _)| *item == id).collect();
        assert_eq!(
            of_item,
            [&(id, Arrival::Text), &(id, Arrival::Images)],
            "{id:?}"
        );
    }
    assert_eq!(told.len(), 4);
    for mock in mocks {
        mock.assert_async().await;
    }
    Ok(())
}

#[tokio::test]
async fn a_text_with_no_image_is_told_as_a_text_only() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |_| {}).await?;
    let parse = app.connect().await?;

    let (report, told) = app.run_told(Some(&parse)).await;

    assert_eq!(report.texts_stored, 1);
    assert_eq!(told, [(id, Arrival::Text)]);
    Ok(())
}

#[tokio::test]
async fn a_text_that_arrives_by_the_page_is_told_too() -> TestResult {
    let mut app = App::new().await?;
    app.serve("/page", page("A desk", ""), 1).await;
    let id = app.local(1, "/page", |_| {}).await?;

    let (report, told) = app.run_told(None::<&Parse<FakeInstapaper>>).await;

    assert_eq!(report.texts_stored, 1);
    assert_eq!(told, [(id, Arrival::Text)]);
    Ok(())
}

#[tokio::test]
async fn nothing_is_told_of_what_was_there_already() -> TestResult {
    let mut app = App::new().await?;
    app.picture("/a.png", 1).await;
    let id = app.on_instapaper(1, |_| {}).await?;
    let html = citing(&app, &["/a.png"]);
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;
    let (_, first) = app.run_told(Some(&parse)).await;
    assert_eq!(first, [(id, Arrival::Text), (id, Arrival::Images)]);
    // The text is stored again, so its images are pending again, and every
    // one of them is in the cache.
    app.library
        .call(move |connection| {
            let Text::Ready(text) = content::get(connection, id)? else {
                return Err(LibraryError::NotFound);
            };
            content::store(connection, id, &text)
        })
        .await?;
    assert!(app.pending(id).await?.is_some());

    let (report, told) = app.run_told(Some(&parse)).await;

    assert_eq!(report.images_done, 1);
    assert_eq!(told, [], "the image was in the cache");
    Ok(())
}

#[tokio::test]
async fn an_image_that_is_new_beside_one_that_was_there_is_told() -> TestResult {
    let mut app = App::new().await?;
    app.picture("/a.png", 1).await;
    app.picture("/b.png", 1).await;
    let id = app.on_instapaper(1, |_| {}).await?;
    let html = citing(&app, &["/a.png", "/b.png"]);
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;
    // One of the two came by another way, as a download of the reader's.
    app.cache.download(&app.address("/a.png")).await?;

    let (_, told) = app.run_told(Some(&parse)).await;

    assert_eq!(told, [(id, Arrival::Text), (id, Arrival::Images)]);
    Ok(())
}

#[tokio::test]
async fn an_image_that_failed_is_not_told_but_its_text_is() -> TestResult {
    let mut app = App::new().await?;
    app.refuse("/a.png", 500, 1).await;
    let html = citing(&app, &["/a.png"]);
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    let (report, told) = app.run_told(Some(&parse)).await;

    assert_eq!((report.texts_stored, report.images_postponed), (1, 1));
    assert_eq!(told, [(id, Arrival::Text)]);
    Ok(())
}

#[tokio::test]
async fn the_image_that_came_is_told_though_another_of_the_item_failed() -> TestResult {
    let mut app = App::new().await?;
    app.picture("/a.png", 1).await;
    app.refuse("/b.png", 500, 1).await;
    let html = citing(&app, &["/a.png", "/b.png"]);
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    let (report, told) = app.run_told(Some(&parse)).await;

    assert_eq!(report.images_postponed, 1, "the item waits for the other");
    assert_eq!(told, [(id, Arrival::Text), (id, Arrival::Images)]);
    Ok(())
}

#[tokio::test]
async fn a_text_that_did_not_come_is_not_told() -> TestResult {
    let app = App::new().await?;
    // Neither the parse nor the page answers: the item waits.
    app.on_instapaper(1, |item| item.url = Some(NOBODY.to_owned()))
        .await?;
    app.fake
        .script_on(Endpoint::ParseBookmark, [Step::Fail(server_error())]);
    let parse = app.connect().await?;

    let (report, told) = app.run_told(Some(&parse)).await;

    assert_eq!((report.texts_stored, report.texts_postponed), (0, 1));
    assert_eq!(told, []);
    Ok(())
}

#[tokio::test]
async fn a_cycle_without_a_listener_is_the_same_cycle() -> TestResult {
    let app = App::new().await?;
    app.on_instapaper(1, |_| {}).await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!(report.texts_stored, 1);
    assert!(report.is_complete());
    Ok(())
}

#[tokio::test]
async fn the_text_is_stored_before_the_images_and_stays_when_they_fail() -> TestResult {
    let mut app = App::new().await?;
    app.refuse("/a.png", 500, 1).await;
    let html = citing(&app, &["/a.png"]);
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert!(matches!(app.text(id).await?, Text::Ready(_)));
    assert_eq!((report.texts_stored, report.images_postponed), (1, 1));
    assert_eq!(
        app.tries(id, "images").await?,
        Some((1, Some(START + HOUR)))
    );
    Ok(())
}

#[tokio::test]
async fn an_image_already_on_the_disk_is_asked_for_again_so_the_cleaning_keeps_it() -> TestResult {
    let mut app = App::new().await?;
    let mock = app.picture("/a.png", 1).await;
    let html = citing(&app, &["/a.png"]);
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;
    app.run(Some(&parse)).await;
    // Two hours old: a cleaning would take it, if the cycle did not ask.
    app.age("/a.png").await?;
    // The text is stored again: the images are pending again.
    app.library
        .call(move |connection| {
            let Text::Ready(text) = content::get(connection, id)? else {
                return Err(LibraryError::NotFound);
            };
            content::store(connection, id, &text)
        })
        .await?;

    let report = app.run(Some(&parse)).await;
    app.cache.retain(Vec::new()).await?;

    assert_eq!(report.images_done, 1);
    assert!(app.has_image("/a.png").await?);
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn an_image_that_is_gone_is_given_up_and_the_others_still_come() -> TestResult {
    let mut app = App::new().await?;
    let gone = app.refuse("/gone.png", 404, 1).await;
    let here = app.picture("/here.png", 1).await;
    let html = citing(&app, &["/gone.png", "/here.png"]);
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;
    app.advance(5 * DAY);
    let later = app.run(Some(&parse)).await;

    assert_eq!(report.images_done, 1);
    assert_eq!(later, Report::default());
    assert!(app.has_image("/here.png").await?);
    assert_eq!(app.tries(id, "images").await?, None);
    gone.assert_async().await;
    here.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn an_image_that_may_come_makes_the_item_wait_longer_each_time() -> TestResult {
    let mut app = App::new().await?;
    let down = app.refuse("/down.png", 503, 2).await;
    // The other image of the article is asked for each time, and, being on
    // the disk, makes no request.
    let up = app.picture("/up.png", 1).await;
    let html = citing(&app, &["/up.png", "/down.png"]);
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    app.run(Some(&parse)).await;
    assert_eq!(
        app.tries(id, "images").await?,
        Some((1, Some(START + HOUR)))
    );
    // Not before the wait is over.
    app.advance(HOUR - 1);
    assert_eq!(app.run(Some(&parse)).await, Report::default());
    app.advance(1);
    app.run(Some(&parse)).await;
    assert_eq!(
        app.tries(id, "images").await?,
        Some((2, Some(START + HOUR + 2 * HOUR)))
    );
    down.assert_async().await;
    // It comes back.
    down.remove_async().await;
    let back = app.picture("/down.png", 1).await;
    app.advance(2 * HOUR);
    assert_eq!(app.run(Some(&parse)).await.images_done, 1);

    assert!(app.has_image("/down.png").await?);
    assert_eq!(app.tries(id, "images").await?, None);
    up.assert_async().await;
    back.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn what_is_not_an_image_is_given_up_on_the_seventh_day() -> TestResult {
    let mut app = App::new().await?;
    let login = app
        .server
        .mock("GET", "/a.png")
        .with_header("content-type", "text/html")
        .with_body("<p>Log in</p>")
        .expect(7)
        .create_async()
        .await;
    let html = citing(&app, &["/a.png"]);
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    for tries in 1..=6 {
        app.run(Some(&parse)).await;
        assert_eq!(
            app.tries(id, "images").await?,
            Some((tries, Some(START + DAY * i64::from(tries - 1) + DAY)))
        );
        app.advance(DAY);
    }
    let seventh = app.run(Some(&parse)).await;

    assert_eq!((seventh.images_done, seventh.images_postponed), (1, 0));
    assert_eq!(app.tries(id, "images").await?, None);
    login.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn one_bad_hour_does_not_give_up_an_image() -> TestResult {
    let mut app = App::new().await?;
    let html = citing(&app, &["/a.png"]);
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;
    // Two 503, and then the login page of a hotel.
    let down = app.refuse("/a.png", 503, 2).await;
    app.run(Some(&parse)).await;
    app.advance(HOUR);
    app.run(Some(&parse)).await;
    down.remove_async().await;
    let login = app
        .server
        .mock("GET", "/a.png")
        .with_header("content-type", "text/html")
        .with_body("<p>Log in</p>")
        .expect(1)
        .create_async()
        .await;
    app.advance(2 * HOUR);
    let third = app.run(Some(&parse)).await;
    login.assert_async().await;
    login.remove_async().await;
    assert_eq!((third.images_done, third.images_postponed), (0, 1));

    // At home, where the image is, it comes.
    app.picture("/a.png", 1).await;
    app.advance(DAY);
    assert_eq!(app.run(Some(&parse)).await.images_done, 1);
    assert!(app.has_image("/a.png").await?);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_host_that_does_not_answer_is_asked_once_for_the_images_of_an_item() -> TestResult {
    let app = App::new().await?;
    // A host that takes the connection and says nothing, as a mute one does.
    let mute = TcpListener::bind("127.0.0.1:0").await?;
    let port = mute.local_addr()?.port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&accepted);
    let listening = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = mute.accept().await {
            counted.fetch_add(1, Ordering::Relaxed);
            held.push(socket);
        }
    });
    let mut html = String::from("<p>The walnut desk.</p>");
    for n in 1..=4 {
        write!(html, "<img src=\"http://127.0.0.1:{port}/{n}.png\">")?;
    }
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;
    listening.abort();

    assert_eq!(accepted.load(Ordering::Relaxed), 1, "{report:?}");
    // The item waits, as for any request that failed.
    assert_eq!(report.images_postponed, 1);
    assert_eq!(
        app.tries(id, "images").await?,
        Some((1, Some(START + HOUR)))
    );
    Ok(())
}

#[tokio::test]
async fn the_images_of_another_host_are_fetched_past_one_that_does_not_answer() -> TestResult {
    let mut app = App::new().await?;
    let before = app.picture("/a.png", 1).await;
    let after = app.picture("/b.png", 1).await;
    // Nobody listens at the port 1, which is a host of its own: it is asked
    // once, and the images of the other are not skipped with it.
    let html = format!(
        "<p>The walnut desk.</p><img src=\"{}\"><img src=\"http://127.0.0.1:1/x.png\">\
         <img src=\"http://127.0.0.1:1/y.png\"><img src=\"{}\">",
        app.address("/a.png"),
        app.address("/b.png"),
    );
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    let report = app.run(Some(&parse)).await;

    assert_eq!((report.texts_stored, report.images_postponed), (1, 1));
    assert!(app.has_image("/a.png").await?);
    assert!(app.has_image("/b.png").await?);
    before.assert_async().await;
    after.assert_async().await;
    assert_eq!(
        app.tries(id, "images").await?,
        Some((1, Some(START + HOUR)))
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_slow_image_does_not_hide_the_others_of_its_host_for_ever() -> TestResult {
    let app = App::new().await?;
    // A host that takes each connection and says nothing, and tells what it
    // was asked for.
    let mute = TcpListener::bind("127.0.0.1:0").await?;
    let port = mute.local_addr()?.port();
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let told = Arc::clone(&asked);
    let listening = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = mute.accept().await {
            let mut line = Vec::new();
            while !line.contains(&b'\n') {
                let mut chunk = [0; 512];
                let read = match socket
                    .readable()
                    .await
                    .map(|()| socket.try_read(&mut chunk))
                {
                    Ok(Ok(read)) if read > 0 => read,
                    Ok(Err(error)) if error.kind() == io::ErrorKind::WouldBlock => continue,
                    _ => break,
                };
                line.extend_from_slice(&chunk[..read]);
            }
            let line = String::from_utf8_lossy(&line);
            let path = line
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_owned();
            told.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(path);
            held.push(socket);
        }
    });
    let mut html = String::from("<p>The walnut desk.</p>");
    for n in 1..=5 {
        write!(html, "<img src=\"http://127.0.0.1:{port}/{n}.png\">")?;
    }
    let id = app.on_instapaper(1, |_| {}).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    // Each try asks one, the one it begins with, and the next begins with
    // another: in five tries each of them was asked.
    for n in (1..=5).chain([1]) {
        let before = asked.lock().unwrap_or_else(PoisonError::into_inner).len();
        let report = app.run(Some(&parse)).await;
        assert_eq!(report.images_postponed, 1, "{n}");
        app.advance(DAY);
        let asked = asked.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(asked[before..], [format!("/{n}.png")], "{n}");
    }
    listening.abort();
    Ok(())
}

#[tokio::test]
async fn a_full_disk_stops_the_images_of_the_cycle_and_charges_nobody() -> TestResult {
    let mut app = App::new().await?;
    let pictures = app
        .server
        .mock("GET", Matcher::Regex("^/p".to_owned()))
        .with_header("content-type", "image/png")
        .with_body(PNG)
        .expect_at_most(AT_ONCE)
        .create_async()
        .await;
    let mut ids = Vec::new();
    for n in 1..=8 {
        let cover = app.address(&format!("/p{n}.png"));
        let id = app
            .on_instapaper(n, |item| item.image_url = Some(cover))
            .await?;
        ids.push(id);
    }
    let parse = app.connect().await?;
    // What a full disk does to the cache: it cannot write what it keeps.
    fs::create_dir_all(&app.folder)?;
    fs::write(app.folder.join("partial"), "")?;

    let report = app.run(Some(&parse)).await;

    assert!(matches!(report.stopped, Some(Stop::Cache(_))), "{report:?}");
    assert!(!report.is_complete());
    assert_eq!((report.images_done, report.images_postponed), (0, 0));
    for id in &ids {
        assert_eq!(app.tries(*id, "images").await?, Some((0, None)));
    }
    pictures.assert_async().await;
    // The disk has room again.
    fs::remove_file(app.folder.join("partial"))?;
    let later = app.run(Some(&parse)).await;
    assert_eq!(later.images_done, 8);
    assert!(later.is_complete());
    Ok(())
}

#[tokio::test]
async fn a_cache_folder_that_cannot_be_written_stops_the_images_too() -> TestResult {
    let mut app = App::new().await?;
    let pictures = app.picture("/p1.png", 0).await;
    let cover = app.address("/p1.png");
    let id = app
        .on_instapaper(1, |item| item.image_url = Some(cover))
        .await?;
    let parse = app.connect().await?;
    // The folder is a file.
    fs::write(&app.folder, "")?;

    let report = app.run(Some(&parse)).await;

    assert!(matches!(report.stopped, Some(Stop::Cache(_))), "{report:?}");
    // The text is there all the same.
    assert!(matches!(app.text(id).await?, Text::Ready(_)));
    assert_eq!(report.texts_stored, 1);
    pictures.assert_async().await;
    Ok(())
}

// --- A lost cache ------------------------------------------------------------------------

#[tokio::test]
async fn a_lost_cache_is_downloaded_again_once() -> TestResult {
    let mut app = App::new().await?;
    let mock = app.picture("/p1.png", 2).await;
    let cover = app.address("/p1.png");
    let id = app
        .on_instapaper(1, |item| item.image_url = Some(cover))
        .await?;
    let parse = app.connect().await?;
    app.run(Some(&parse)).await;
    assert!(app.has_image("/p1.png").await?);
    assert_eq!(app.tries(id, "images").await?, None);

    // The user deletes the folder.
    fs::remove_dir_all(&app.folder)?;
    app.new_session()?;
    let report = app.run(Some(&parse)).await;
    assert_eq!(report.images_done, 1);
    assert!(app.has_image("/p1.png").await?);

    // The folder is there with its marker: another session does not ask again.
    app.new_session()?;
    assert_eq!(app.run(Some(&parse)).await, Report::default());
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_cycle_where_every_download_fails_does_not_forget_its_attempts_in_the_next() -> TestResult
{
    let mut app = App::new().await?;
    app.refuse("/p1.png", 500, 2).await;
    let cover = app.address("/p1.png");
    let id = app
        .on_instapaper(1, |item| item.image_url = Some(cover))
        .await?;
    let parse = app.connect().await?;
    // The first session finds no folder: the cache was lost.
    app.run(Some(&parse)).await;
    assert_eq!(
        app.tries(id, "images").await?,
        Some((1, Some(START + HOUR)))
    );

    app.advance(HOUR);
    app.new_session()?;
    app.run(Some(&parse)).await;

    assert_eq!(
        app.tries(id, "images").await?,
        Some((2, Some(START + HOUR + 2 * HOUR)))
    );
    Ok(())
}

#[tokio::test]
async fn the_library_is_told_of_a_lost_cache_before_the_first_image_of_an_open_item() -> TestResult
{
    let mut app = App::new().await?;
    // The cover was downloaded before, and the library knows it.
    let mock = app.picture("/p1.png", 1).await;
    let cover = app.address("/p1.png");
    let id = app
        .on_instapaper(1, |item| item.image_url = Some(cover))
        .await?;
    app.library
        .call(move |connection| {
            let item = images::of_item(connection, id)?.ok_or(LibraryError::NotFound)?;
            images::fetched(connection, &item)
        })
        .await?;
    assert_eq!(app.pending(id).await?, None);

    // A first session, and opening the item is the first thing that asks for
    // an image.
    assert_eq!(app.prefetcher.fetch_images(id).await?, Pictures::Done);

    assert!(app.has_image("/p1.png").await?);
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn a_marker_that_cannot_be_written_does_not_tell_the_library_twice() -> TestResult {
    let dir = tempfile::tempdir()?;
    let folder = dir.path().join("images");
    let mut app = App::in_folder(dir, folder.clone()).await?;
    app.refuse("/p1.png", 500, 1).await;
    let cover = app.address("/p1.png");
    let id = app
        .on_instapaper(1, |item| item.image_url = Some(cover))
        .await?;
    let parse = app.connect().await?;
    // A link to nowhere in the place of the folder: the marker is not there, and
    // nobody can make it. Permissions would not do, as the CI runs as root.
    symlink("nowhere", &folder)?;

    let first = app.run(Some(&parse)).await;
    assert!(matches!(first.stopped, Some(Stop::Cache(_))), "{first:?}");
    // Something is tried and fails meanwhile.
    app.library
        .call(move |connection| {
            let item = images::of_item(connection, id)?.ok_or(LibraryError::NotFound)?;
            images::postpone(connection, &item, at(START + 10))
        })
        .await?;
    fs::remove_file(&folder)?;
    app.advance(10);

    app.run(Some(&parse)).await;

    // The marker is written now, and the attempt of before is not lost.
    assert_eq!(app.tries(id, "images").await?.map(|row| row.0), Some(2));
    Ok(())
}

/// Set in the process that the next test starts, which cannot write a byte.
const NO_ROOM: &str = "LECTERN_TEST_NO_ROOM";

/// The test runs itself again in a process that cannot write one byte to a
/// file, as on a full disk (LIC-009): the marker is where it shows.
#[tokio::test]
async fn a_write_that_fails_for_the_size_of_a_file_stops_the_images() -> TestResult {
    if std::env::var(NO_ROOM).is_ok() {
        let mut app = App::new().await?;
        let picture = app.picture("/a.png", 1).await;
        let cover = app.address("/a.png");
        let id = app
            .on_instapaper(1, |item| item.image_url = Some(cover))
            .await?;
        let parse = app.connect().await?;

        let report = app.run(Some(&parse)).await;
        let opened = app.prefetcher.fetch_images(id).await;

        // The file of the marker is there, empty, and says that the library
        // was told: the image is asked for, and it is its write that fails.
        let full = io::ErrorKind::FileTooLarge;
        assert_eq!(report.stopped, Some(Stop::Cache(full)), "{report:?}");
        assert_eq!(opened, Err(SyncError::Content(ContentError::Io(full))));
        picture.assert_async().await;
        return Ok(());
    }

    let output = Command::new("sh")
        .args(["-c", r#"trap '' XFSZ; ulimit -f 0; exec "$@""#, "sh"])
        .arg(std::env::current_exe()?)
        .args([
            "--exact",
            "sync::prefetch::tests::a_write_that_fails_for_the_size_of_a_file_stops_the_images",
        ])
        .env(NO_ROOM, "1")
        .output()?;

    let shown = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{shown}");
    assert!(shown.contains("1 passed"), "{shown}");
    Ok(())
}

// --- Opening an item -----------------------------------------------------------------------

#[tokio::test]
async fn opening_an_item_fetches_its_text_and_then_its_images() -> TestResult {
    let mut app = App::new().await?;
    let mock = app.picture("/a.png", 1).await;
    let html = citing(&app, &["/a.png"]);
    let id = app.on_instapaper(1, |item| item.archived = true).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;

    let fetched = app.prefetcher.fetch_text(id, Some(&parse)).await?;
    assert_eq!(fetched, Fetched::Stored);
    assert!(!app.has_image("/a.png").await?);
    let pictures = app.prefetcher.fetch_images(id).await?;

    assert_eq!(pictures, Pictures::Done);
    assert!(app.has_image("/a.png").await?);
    // The cycle has nothing to do with it.
    assert_eq!(app.run(Some(&parse)).await, Report::default());
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn opening_tells_when_an_image_waits() -> TestResult {
    let mut app = App::new().await?;
    app.refuse("/a.png", 500, 1).await;
    let html = citing(&app, &["/a.png"]);
    let id = app.on_instapaper(1, |item| item.archived = true).await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;
    app.prefetcher.fetch_text(id, Some(&parse)).await?;

    assert_eq!(app.prefetcher.fetch_images(id).await?, Pictures::Later);

    assert_eq!(
        app.tries(id, "images").await?,
        Some((1, Some(START + HOUR)))
    );
    Ok(())
}

#[tokio::test]
async fn opening_an_item_with_no_images_to_fetch_is_done() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |item| item.archived = true).await?;

    assert_eq!(app.prefetcher.fetch_images(id).await?, Pictures::Done);
    assert_eq!(
        app.prefetcher.fetch_images(ItemId(999)).await?,
        Pictures::Done
    );
    Ok(())
}

#[tokio::test]
async fn opening_a_full_disk_is_an_error() -> TestResult {
    let mut app = App::new().await?;
    app.picture("/a.png", 1).await;
    let cover = app.address("/a.png");
    let id = app
        .on_instapaper(1, |item| {
            item.archived = true;
            item.image_url = Some(cover);
        })
        .await?;
    fs::create_dir_all(&app.folder)?;
    fs::write(app.folder.join("partial"), "")?;

    let opened = app.prefetcher.fetch_images(id).await;

    assert!(matches!(
        opened,
        Err(SyncError::Content(ContentError::Io(_)))
    ));
    assert_eq!(app.tries(id, "images").await?, Some((0, None)));
    Ok(())
}

#[tokio::test]
async fn opening_gives_the_error_and_records_nothing() -> TestResult {
    let mut app = App::new().await?;
    app.refuse("/post", 404, 1).await;
    let gone = app.local(1, "/post", |item| item.archived = true).await?;
    let down = app
        .put(NewItem {
            url: Some(NOBODY.to_owned()),
            archived: true,
            ..NewItem::new(Origin::Url, Residence::Local, at(2))
        })
        .await?;
    let none = None::<&Parse<FakeInstapaper>>;

    let not_found = app.prefetcher.fetch_text(gone, none).await;
    let refused = app.prefetcher.fetch_text(down, none).await;

    assert_eq!(
        not_found,
        Err(SyncError::Content(ContentError::Status(404)))
    );
    assert!(matches!(
        refused,
        Err(SyncError::Content(ContentError::Request(_)))
    ));
    for id in [gone, down] {
        assert_eq!(app.text(id).await?, Text::NotFetched);
        assert_eq!(app.tries(id, "text").await?, None);
    }
    Ok(())
}

#[tokio::test]
async fn opening_an_item_says_what_there_is_to_say() -> TestResult {
    let app = App::new().await?;
    let parse = app.connect().await?;
    let none = None::<&Parse<FakeInstapaper>>;
    let with_text = app.on_instapaper(1, |item| item.archived = true).await?;
    app.library
        .call(move |connection| items::set_liked(connection, with_text, true))
        .await?;
    app.run(Some(&parse)).await;
    let calls = app.parses();
    let private = app
        .on_instapaper(2, |item| {
            item.archived = true;
            item.url = None;
        })
        .await?;
    let nothing = app
        .on_instapaper(3, |item| {
            item.archived = true;
            item.url = None;
        })
        .await?;
    app.fake.set_parse_unavailable(app.bookmark(nothing).await?);

    let had = app.prefetcher.fetch_text(with_text, Some(&parse)).await?;
    assert_eq!(had, Fetched::Had);
    assert_eq!(app.parses(), calls);
    let nowhere = app.prefetcher.fetch_text(private, none).await?;
    assert_eq!(nowhere, Fetched::Nowhere);
    let no_text = app.prefetcher.fetch_text(nothing, Some(&parse)).await?;
    assert_eq!(no_text, Fetched::NoText);
    assert_eq!(app.text(nothing).await?, Text::NotFetched);
    assert_eq!(
        app.prefetcher.fetch_text(ItemId(999), none).await,
        Err(SyncError::Library(LibraryError::NotFound))
    );
    Ok(())
}

#[tokio::test]
async fn opening_asks_again_for_an_item_that_was_marked() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |item| item.url = None).await?;
    app.fake.set_parse_unavailable(app.bookmark(id).await?);
    let parse = app.connect().await?;
    app.run(Some(&parse)).await;
    assert_eq!(app.text(id).await?, Text::Unavailable);
    app.parses_as(id, parsed(Some("<p>Now.</p>"))).await?;

    let fetched = app.prefetcher.fetch_text(id, Some(&parse)).await?;

    assert_eq!(fetched, Fetched::Stored);
    assert_eq!(app.ready(id).await?.markdown, "Now.");
    Ok(())
}

#[tokio::test]
async fn opening_follows_the_pause_of_a_429() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |item| item.archived = true).await?;
    let other = app.on_instapaper(2, |item| item.archived = true).await?;
    app.fake.script_on(
        Endpoint::ParseBookmark,
        [Step::Fail(ApiError::RateLimited {
            retry_after: Some(Duration::from_secs(120)),
        })],
    );
    let parse = app.connect().await?;

    let first = app.prefetcher.fetch_text(id, Some(&parse)).await;
    app.advance(30);
    let second = app.prefetcher.fetch_text(other, Some(&parse)).await;

    assert!(matches!(
        first,
        Err(SyncError::Api(ApiError::RateLimited { .. }))
    ));
    assert_eq!(
        second,
        Err(SyncError::Api(ApiError::RateLimited {
            retry_after: Some(Duration::from_secs(90))
        }))
    );
    assert_eq!(app.parses(), 1);
    app.advance(90);
    assert_eq!(
        app.prefetcher.fetch_text(other, Some(&parse)).await?,
        Fetched::Stored
    );
    Ok(())
}

#[tokio::test]
async fn opening_tries_the_page_when_the_parse_fails_with_the_item() -> TestResult {
    let mut app = App::new().await?;
    let served = app.serve("/post", page("The desk", ""), 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| {
            item.archived = true;
            item.url = Some(address);
        })
        .await?;
    app.fake
        .script_on(Endpoint::ParseBookmark, [Step::Fail(server_error())]);
    let parse = app.connect().await?;

    let opened = app.prefetcher.fetch_text(id, Some(&parse)).await?;

    assert_eq!(opened, Fetched::Stored);
    assert_eq!(app.ready(id).await?.source, ContentSource::Local);
    assert_eq!(app.tries(id, "text").await?, None);
    served.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn opening_gives_the_error_of_the_page_when_the_parse_failed_and_the_page_fails_too(
) -> TestResult {
    let mut app = App::new().await?;
    let gone = app.refuse("/post", 404, 1).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| {
            item.archived = true;
            item.url = Some(address);
        })
        .await?;
    app.fake
        .script_on(Endpoint::ParseBookmark, [Step::Fail(server_error())]);
    let parse = app.connect().await?;

    let opened = app.prefetcher.fetch_text(id, Some(&parse)).await;

    assert_eq!(opened, Err(SyncError::Content(ContentError::Status(404))));
    assert_eq!(app.text(id).await?, Text::NotFetched);
    assert_eq!(app.tries(id, "text").await?, None);
    gone.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn opening_leaves_the_page_alone_when_the_account_is_what_failed() -> TestResult {
    let mut app = App::new().await?;
    let untouched = app.serve("/post", page("The desk", ""), 0).await;
    let address = app.address("/post");
    let id = app
        .on_instapaper(1, |item| {
            item.archived = true;
            item.url = Some(address);
        })
        .await?;
    app.fake.script_on(
        Endpoint::ParseBookmark,
        [Step::Fail(ApiError::Unauthorized)],
    );
    let parse = app.connect().await?;

    let opened = app.prefetcher.fetch_text(id, Some(&parse)).await;

    assert_eq!(opened, Err(SyncError::Api(ApiError::Unauthorized)));
    untouched.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn opening_with_the_account_gone_is_not_connected() -> TestResult {
    let app = App::new().await?;
    let id = app.on_instapaper(1, |item| item.archived = true).await?;
    let parse = app.connect().await?;
    app.sql(|connection| connection.execute("UPDATE sync_state SET account_id = 8", []))
        .await?;

    let opened = app.prefetcher.fetch_text(id, Some(&parse)).await;

    assert_eq!(opened, Err(SyncError::NotConnected));
    assert_eq!(app.calls(), 0);
    Ok(())
}

#[tokio::test]
async fn opening_an_item_that_lost_its_page_has_nowhere_to_go() -> TestResult {
    let mut app = App::new().await?;
    app.serve("/post", page("The desk", ""), 1).await;
    let id = app.local(1, "/post", |item| item.archived = true).await?;
    app.sql(move |connection| {
        connection.execute("UPDATE items SET url = NULL WHERE id = ?1", [id])
    })
    .await?;

    let opened = app
        .prefetcher
        .fetch_text(id, None::<&Parse<FakeInstapaper>>)
        .await;

    assert_eq!(opened, Ok(Fetched::Nowhere));
    Ok(())
}

// --- The cleaning --------------------------------------------------------------------------

#[tokio::test]
async fn the_cleaning_keeps_what_the_library_cites_and_the_marker() -> TestResult {
    let mut app = App::new().await?;
    app.picture("/cover.png", 1).await;
    app.picture("/a.png", 1).await;
    app.picture("/orphan.png", 1).await;
    let html = citing(&app, &["/a.png"]);
    let cover = app.address("/cover.png");
    let id = app
        .on_instapaper(1, |item| item.image_url = Some(cover))
        .await?;
    app.parses_as(id, parsed(Some(&html))).await?;
    let parse = app.connect().await?;
    app.run(Some(&parse)).await;
    app.cache.download(&app.address("/orphan.png")).await?;
    for path in ["/cover.png", "/a.png", "/orphan.png"] {
        app.age(path).await?;
    }

    app.prefetcher.clean_cache().await?;

    assert!(app.has_image("/cover.png").await?);
    assert!(app.has_image("/a.png").await?);
    assert!(!app.has_image("/orphan.png").await?);
    assert!(app.folder.join(".lectern-cache").exists());
    Ok(())
}

#[tokio::test]
async fn a_list_that_cannot_be_read_leaves_the_cache_alone() -> TestResult {
    let mut app = App::new().await?;
    app.picture("/orphan.png", 1).await;
    let id = app.on_instapaper(1, |_| {}).await?;
    let parse = app.connect().await?;
    app.run(Some(&parse)).await;
    app.cache.download(&app.address("/orphan.png")).await?;
    app.age("/orphan.png").await?;
    // A row that is a list, but not of texts.
    app.sql(move |connection| {
        connection.execute("UPDATE content SET images = '[1]' WHERE item_id = ?1", [id])
    })
    .await?;

    let cleaned = app.prefetcher.clean_cache().await;

    assert!(matches!(cleaned, Err(SyncError::Library(_))), "{cleaned:?}");
    assert!(app.has_image("/orphan.png").await?);
    Ok(())
}

// --- What the library says -----------------------------------------------------------------

#[tokio::test]
async fn an_error_in_reading_the_list_is_reported_and_the_cycle_is_not_complete() -> TestResult {
    let app = App::new().await?;
    app.on_instapaper(1, |_| {}).await?;
    let parse = app.connect().await?;
    app.sql(|connection| {
        connection.execute_batch("DROP TRIGGER fetches_after_new_home; DROP TABLE fetches")
    })
    .await?;

    let report = app.run(Some(&parse)).await;

    assert!(
        matches!(report.stopped, Some(Stop::Library(_))),
        "{report:?}"
    );
    assert!(!report.is_complete());
    assert_eq!(app.calls(), 0);
    Ok(())
}

// --- A future that is dropped --------------------------------------------------------------

#[tokio::test]
async fn a_future_dropped_after_the_text_leaves_the_images_for_the_next_cycle() -> TestResult {
    let mut app = App::new().await?;
    // A server that takes the request and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0")?;
    let address = format!("http://{}/a.png", silent.local_addr()?);
    let _keep = std::thread::spawn(move || {
        let mut held = Vec::new();
        while let Ok((stream, _)) = silent.accept() {
            held.push(stream);
        }
    });
    let id = app
        .on_instapaper(1, |item| item.image_url = Some(address))
        .await?;
    let parse = app.connect().await?;
    let (prefetcher, running) = (app.prefetcher.clone(), parse.clone());
    let cycle = tokio::spawn(async move { prefetcher.run(Some(running)).await });
    for _ in 0..300 {
        if matches!(app.text(id).await?, Text::Ready(_)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The request is on its way.
    tokio::time::sleep(Duration::from_millis(200)).await;

    cycle.abort();
    let _ = cycle.await;

    assert!(matches!(app.text(id).await?, Text::Ready(_)));
    assert!(app.pending(id).await?.is_some());
    assert_eq!(app.tries(id, "images").await?, Some((0, None)));
    // The next cycle goes on, with an image that answers.
    app.picture("/a.png", 1).await;
    let cover = app.address("/a.png");
    app.sql(move |connection| {
        connection.execute(
            "UPDATE items SET image_url = ?2 WHERE id = ?1",
            params![id, cover],
        )
    })
    .await?;
    assert_eq!(app.run(Some(&parse)).await.images_done, 1);
    assert!(app.has_image("/a.png").await?);
    Ok(())
}

// --- The first reason stays ------------------------------------------------------------

/// An item that waits for its text, which only its id tells apart.
fn waiting(n: i64) -> Target {
    Target {
        id: ItemId(n),
        residence: Residence::Instapaper,
        remote_id: None,
        url: None,
        attempts: 0,
        replace: false,
    }
}

fn ids(targets: &[Target]) -> Vec<i64> {
    targets.iter().map(|target| target.id.0).collect()
}

#[test]
fn the_third_silence_in_a_row_leaves_the_parse_alone_and_spares_the_items_held() {
    let flags = Flags::default();
    assert_eq!(flags.silent(Some(&waiting(1))), Quiet::Held);
    // The page failed first for this one: it counts, and holds no charge.
    assert_eq!(flags.silent(None), Quiet::Held);
    assert_eq!(flags.parse_stop(), None);

    // The one that was held, and this one: the next cycle asks for them last.
    assert_eq!(
        flags.silent(Some(&waiting(2))),
        Quiet::Spared(vec![ItemId(1), ItemId(2)])
    );

    assert_eq!(flags.parse_stop(), Some(ParseStop::Unreachable));
    // One that was in flight and comes late is spared too.
    assert_eq!(
        flags.silent(Some(&waiting(3))),
        Quiet::Spared(vec![ItemId(3)])
    );
    // One whose page failed first is charged for the page, and kept for
    // nothing.
    assert_eq!(flags.silent(None), Quiet::Spared(vec![]));
    let settled = flags.settled(true);
    assert!(settled.due.is_empty());
    // The one that was held; the others were told when they answered.
    assert_eq!(settled.spared, 1);
    assert_eq!(flags.settled(true).spared, 0);
}

#[test]
fn an_answer_makes_the_charge_of_the_silences_before_it_due() {
    let flags = Flags::default();
    flags.silent(Some(&waiting(1)));
    flags.silent(Some(&waiting(2)));
    // Instapaper may be silent for everybody: not yet.
    assert!(flags.settled(false).due.is_empty());

    flags.heard();

    assert_eq!(ids(&flags.settled(false).due), [1, 2]);
    // The count begins again: two more are no third.
    assert_eq!(flags.silent(Some(&waiting(3))), Quiet::Held);
    assert_eq!(flags.silent(Some(&waiting(4))), Quiet::Held);
    assert_eq!(flags.parse_stop(), None);
    // The end of the texts: nothing more says they were not the items' own.
    assert!(flags.settled(false).due.is_empty());
    assert_eq!(ids(&flags.settled(true).due), [3, 4]);
    // And nothing is charged twice.
    assert!(flags.settled(true).due.is_empty());
}

#[test]
fn a_cycle_keeps_the_first_reason_that_ended_it() {
    let mut report = Report::default();
    report.stop(Stop::Cache(io::ErrorKind::StorageFull));
    report.stop(Stop::Library(LibraryError::NotFound));
    assert_eq!(
        report.stopped,
        Some(Stop::Cache(io::ErrorKind::StorageFull))
    );
}

#[test]
fn the_parse_keeps_the_first_reason_it_was_left_alone() {
    let flags = Flags::default();
    assert_eq!(flags.parse_stop(), None);
    flags.stop_parse(ParseStop::Unauthorized);
    flags.stop_parse(ParseStop::Refused);
    assert_eq!(flags.parse_stop(), Some(ParseStop::Unauthorized));
}

#[test]
fn a_shorter_pause_does_not_replace_a_longer_one() {
    let session = Session::default();
    assert_eq!(session.paused(ACCOUNT, at(0)), None);
    session.pause(ACCOUNT, at(200));
    session.pause(ACCOUNT, at(100));
    assert_eq!(session.paused(ACCOUNT, at(50)), Some(at(200)));
    session.pause(ACCOUNT, at(300));
    assert_eq!(session.paused(ACCOUNT, at(50)), Some(at(300)));
    // A pause that has ended is not one.
    assert_eq!(session.paused(ACCOUNT, at(300)), None);
}

#[test]
fn the_pause_of_a_429_is_the_accounts_own() {
    let (mine, other) = (UserId(1), UserId(2));
    let session = Session::default();
    session.pause(mine, at(200));
    assert_eq!(session.paused(other, at(50)), None);
    // Another account's does not take it away, nor lengthen it.
    session.pause(other, at(500));
    assert_eq!(session.paused(mine, at(50)), Some(at(200)));
    assert_eq!(session.paused(other, at(50)), Some(at(500)));
}

// --- What is said of whom ---------------------------------------------------------------------

#[test]
fn no_address_title_or_text_reaches_the_log() -> TestResult {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (outcome, log) = logged(|| {
        runtime.block_on(async {
            let mut app = App::new().await?;
            app.refuse("/walnut-secret-path", 404, 1).await;
            app.refuse("/picture-secret.png", 500, 1).await;
            let cover = app.address("/picture-secret.png");
            app.local(1, "/walnut-secret-path", |item| {
                item.title = Some("A very private title".to_owned());
            })
            .await?;
            let id = app
                .on_instapaper(2, |item| item.image_url = Some(cover))
                .await?;
            app.parses_as(id, parsed(Some("<p>Private words of the article.</p>")))
                .await?;
            app.on_instapaper(3, |_| {}).await?;
            app.fake
                .script_on(Endpoint::ParseBookmark, [Step::Fail(server_error())]);
            let parse = app.connect().await?;
            let report = app.run(Some(&parse)).await;
            Ok::<_, Box<dyn Error>>((report, app.server.host_with_port()))
        })
    });
    let (report, host) = outcome?;

    assert_eq!(
        report.texts_marked + report.texts_postponed,
        2,
        "{report:?}"
    );
    assert!(!log.is_empty());
    for private in [
        "walnut-secret",
        "picture-secret",
        "private title",
        "Private words",
        "example.org",
        &host,
        "127.0.0.1",
    ] {
        assert!(!log.contains(private), "{private} is in the log:\n{log}");
    }
    Ok(())
}
