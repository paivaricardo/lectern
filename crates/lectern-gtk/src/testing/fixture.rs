// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A real core for the tests of the screens: an in-memory library, the fake
//! Instapaper and a keyring in memory, on a runtime of its own that this
//! fixture keeps alive. Nothing here touches the machine's folders, the
//! network, the account or the library in daily use.
//!
//! The GTK thread has no runtime, as in the app: a test asks and listens
//! through the same `AppCore` that a screen holds, and `run` is the only place
//! that blocks.
//!
//! Three libraries: `new` is empty, `with_articles` has plain articles in To
//! Read, and `with_library` has what the screens show: folders on Instapaper
//! and only in Lectern, tags, and an article in each state a row can be in
//! (see [`sample`]).

use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use lectern_core::facade::row::{Row, TextState};
use lectern_core::facade::testing::Testing;
use lectern_core::facade::AppCore;
use lectern_core::instapaper::types::BookmarkId;
use lectern_core::library::connection::Library;
use lectern_core::library::content;
use lectern_core::library::items::{self, NewItem};
use lectern_core::library::types::{
    Content, ContentSource, Folder, ItemId, Origin, Progress, Residence, Tag,
};
use lectern_core::library::{folders, tags, LibraryError};
use relm4::tokio::runtime::{Builder, Runtime};

/// A core, its fake Instapaper and its runtime.
pub struct Fixture {
    /// Drops after the core: the order of the fields is the order of the drops.
    pub testing: Testing,
    /// The articles of the library, newest first, as rows: what a scripted door
    /// serves, since the core's `list` and `rows` are not written yet.
    rows: Vec<Row>,
    folders: Vec<Folder>,
    tags: Vec<Tag>,
    images: PathBuf,
    runtime: Runtime,
}

/// The six fonts that ship, when the checkout has them in `_build/fonts` (ignored
/// by git): the folder `shipped-fonts` beside the images of the core, which is
/// where a core of a test reads them from. With none there, the page of a test
/// is drawn with the font that stands in, and no test needs them to pass.
fn link_the_fonts() {
    let shipped = super::folder().join("shipped-fonts");
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_build/fonts");
    if source.is_dir() && !shipped.exists() {
        // Two fixtures of one process may both try: one wins.
        let _ = std::os::unix::fs::symlink(&source, &shipped);
    }
}

/// What a fixture keeps of the library it filled: the rows that follow from
/// it (newest first), its folders and its tags.
type Filled = (Vec<Row>, Vec<Folder>, Vec<Tag>);

static NUMBER: AtomicU32 = AtomicU32::new(0);

impl Fixture {
    /// A core with an empty library.
    pub fn new() -> Self {
        Self::with_articles(0)
    }

    /// A core whose library holds `count` articles of To Read, saved at second
    /// 1 to `count`: the id of each is the second it was saved at, and the
    /// list shows the highest first.
    pub fn with_articles(count: i64) -> Self {
        Self::filled(async move |library| {
            let mut rows = Vec::new();
            for second in 1..=count {
                let id = library
                    .call(move |connection| {
                        let saved = jiff::Timestamp::from_second(second).expect("a time");
                        let mut new = NewItem::new(Origin::Url, Residence::Local, saved);
                        new.url = Some(format!("https://example.org/{second}"));
                        new.title = Some(format!("Article {second}"));
                        Ok(items::upsert(connection, &new)?.0)
                    })
                    .await?;
                rows.push(row_of(library, id).await?);
            }
            rows.reverse();
            Ok((rows, Vec::new(), Vec::new()))
        })
    }

    /// A core whose library has what the screens show: two folders (one on
    /// Instapaper, one only in Lectern), tags, and one article in each state a
    /// row can be in. [`sample`] names what is in it. The core's own queries
    /// (`sidebar`, `folders`, `tags`, `move_choices`) read it, and the scripted
    /// door serves the rows and the lists that follow from it.
    pub fn with_library() -> Self {
        Self::filled(sample::fill)
    }

    /// A core whose library is that of the approved mockup, for the pictures of
    /// the whole window: see [`mockup`].
    pub fn with_mockup_library() -> Self {
        Self::filled(mockup::fill)
    }

    fn filled(fill: impl AsyncFnOnce(&Library) -> Result<Filled, LibraryError>) -> Self {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        let images =
            super::folder().join(format!("images-{}", NUMBER.fetch_add(1, Ordering::Relaxed)));
        link_the_fonts();
        let handle = runtime.handle().clone();
        let folder = images.clone();
        let (testing, (rows, folders, tags)) = runtime.block_on(async move {
            let library = Library::open_in_memory().await.expect("a library");
            let filled = fill(&library).await.expect("the library");
            let testing = AppCore::for_testing(library, handle, folder)
                .await
                .expect("a core");
            (testing, filled)
        });
        Self {
            testing,
            rows,
            folders,
            tags,
            images,
            runtime,
        }
    }

    /// The core, as a screen holds it.
    pub fn core(&self) -> AppCore {
        self.testing.core.clone()
    }

    /// The core behind a [`ScriptedDoor`](super::scripted::ScriptedDoor), and
    /// the script that drives it.
    pub fn scripted(&self) -> (AppCore, std::sync::Arc<super::scripted::Script>) {
        let (core, script) =
            super::scripted::ScriptedDoor::in_front_of(self.core(), self.runtime.handle());
        *script
            .world
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = self.rows();
        (core, script)
    }

    /// Waits for `future` on the fixture's runtime: for a test that wants an
    /// answer and is not a screen.
    pub fn run<T>(&self, future: impl Future<Output = T>) -> T {
        self.runtime.block_on(future)
    }

    /// The rows of the library, newest first.
    pub fn rows(&self) -> Vec<Row> {
        self.rows.clone()
    }

    /// The row of the article with this title.
    pub fn row(&self, title: &str) -> Row {
        self.rows
            .iter()
            .find(|row| row.item.title.as_deref() == Some(title))
            .unwrap_or_else(|| panic!("no article titled {title:?} in the library"))
            .clone()
    }

    /// The folder with this title.
    pub fn folder(&self, title: &str) -> Folder {
        self.folders
            .iter()
            .find(|folder| folder.title == title)
            .unwrap_or_else(|| panic!("no folder titled {title:?} in the library"))
            .clone()
    }

    /// The tag with this name.
    pub fn tag(&self, name: &str) -> Tag {
        self.tags
            .iter()
            .find(|tag| tag.name == name)
            .unwrap_or_else(|| panic!("no tag named {name:?} in the library"))
            .clone()
    }
}

pub mod mockup;

/// The row of an article, as the core would give it: its tags, the state of
/// its text and the title of its folder.
async fn row_of(library: &Library, id: ItemId) -> Result<Row, LibraryError> {
    library
        .call(move |connection| {
            let item = items::get(connection, id)?;
            let folder = match item.folder_id {
                Some(folder) => Some(folders::get(connection, folder)?.title),
                None => None,
            };
            Ok(Row {
                tags: tags::of_item(connection, id)?,
                text: TextState::from(&content::get(connection, id)?),
                folder,
                item,
            })
        })
        .await
}

/// The library of [`Fixture::with_library`].
///
/// The articles are invented, and some titles are as awkward as a title can be
/// (long, with `&` and `<`), so that a screen's test sees them wrapped, cut and
/// escaped. Each is in a state a row can be in, and its constant says which.
/// They were saved at second 1 to 9, in the order of the constants, so the list
/// shows the last first.
pub mod sample {
    use super::{
        content, folders, items, row_of, tags, BookmarkId, Content, ContentSource, Filled, Library,
        LibraryError, NewItem, Origin, Progress, Residence,
    };

    /// To Read, from Instapaper, with a tag, not started: "6 min".
    pub const PLAIN: &str = "The slow river: notes on patience & craft";
    /// To Read, a favorite, with two tags, on the way: 40% read.
    pub const FAVORITE_ON_THE_WAY: &str = "Why <angle brackets> still matter in markup";
    /// The Archive, finished, with a title that does not fit on a line.
    pub const FINISHED_LONG_TITLE: &str = "A very long title about the history of the lighthouse keepers of the northern coasts, their routines, their instruments and the storms that shaped a quiet profession for three hundred years";
    /// In the folder on Instapaper, not started.
    pub const IN_THE_WORK_FOLDER: &str = "Field notes from a slow train";
    /// Only in Lectern, in the folder that is only in Lectern, with a tag.
    pub const ONLY_HERE_IN_A_FOLDER: &str = "Draft: ideas for the garden";
    /// The Archive, from Instapaper, whose text was never downloaded.
    pub const NOT_DOWNLOADED: &str = "Saved for the flight";
    /// To Read, whose text Instapaper could not parse.
    pub const NO_TEXT_TO_SHOW: &str = "A page with nothing to read";
    /// The Archive and Favorites at once, only in Lectern, with a tag.
    pub const ARCHIVED_FAVORITE_ONLY_HERE: &str = "Tom & Jerry's guide to R&D budgets";
    /// To Read, a document with no URL, only in Lectern.
    pub const DOCUMENT: &str = "Notes.md";

    /// The folder that lives on Instapaper.
    pub const WORK: &str = "Work";
    /// The folder that lives only in Lectern.
    pub const KEPT_HERE: &str = "Kept here";

    /// A tag with articles.
    pub const ESSAYS: &str = "essays";
    /// A tag with one article.
    pub const WEB: &str = "web";
    /// A tag of an article that lives only in Lectern.
    pub const GARDEN: &str = "garden";
    /// A tag with no article: it is in the list of all tags and not in the
    /// sidebar.
    pub const UNUSED: &str = "unused";

    struct Article {
        title: &'static str,
        author: Option<&'static str>,
        url: Option<&'static str>,
        on_instapaper: bool,
        liked: bool,
        archived: bool,
        folder: Option<&'static str>,
        tags: &'static [&'static str],
        text: Text,
        /// The place and what was seen, from 0.0 to 1.0.
        read: Option<(f64, f64)>,
    }

    enum Text {
        Ready(u32),
        Unavailable,
        NotFetched,
    }

    const ARTICLES: [Article; 9] = [
        Article {
            title: PLAIN,
            author: Some("Ana Souza & Sons"),
            url: Some("https://slowriver.example.org/patience"),
            on_instapaper: true,
            liked: false,
            archived: false,
            folder: None,
            tags: &[ESSAYS],
            text: Text::Ready(1_450),
            read: None,
        },
        Article {
            title: FAVORITE_ON_THE_WAY,
            author: Some("Bruno <bruno@example.org>"),
            url: Some("https://markup.example.org/angle-brackets"),
            on_instapaper: true,
            liked: true,
            archived: false,
            folder: None,
            tags: &[WEB, ESSAYS],
            text: Text::Ready(820),
            read: Some((0.4, 0.45)),
        },
        Article {
            title: FINISHED_LONG_TITLE,
            author: None,
            url: Some("https://lighthouses.example.net/keepers"),
            on_instapaper: true,
            liked: false,
            archived: true,
            folder: None,
            tags: &[],
            text: Text::Ready(3_900),
            read: Some((1.0, 1.0)),
        },
        Article {
            title: IN_THE_WORK_FOLDER,
            author: Some("Carla Prado"),
            url: Some("https://trains.example.org/field-notes"),
            on_instapaper: true,
            liked: false,
            archived: false,
            folder: Some(WORK),
            tags: &[],
            text: Text::Ready(2_100),
            read: None,
        },
        Article {
            title: ONLY_HERE_IN_A_FOLDER,
            author: None,
            url: Some("https://garden.example.org/ideas"),
            on_instapaper: false,
            liked: false,
            archived: false,
            folder: Some(KEPT_HERE),
            tags: &[GARDEN],
            text: Text::Ready(300),
            read: None,
        },
        Article {
            title: NOT_DOWNLOADED,
            author: Some("Davi Lima"),
            url: Some("https://flights.example.org/packing"),
            on_instapaper: true,
            liked: false,
            archived: true,
            folder: None,
            tags: &[],
            text: Text::NotFetched,
            read: None,
        },
        Article {
            title: NO_TEXT_TO_SHOW,
            author: None,
            url: Some("https://blank.example.org/"),
            on_instapaper: true,
            liked: false,
            archived: false,
            folder: None,
            tags: &[],
            text: Text::Unavailable,
            read: None,
        },
        Article {
            title: ARCHIVED_FAVORITE_ONLY_HERE,
            author: Some("Elisa & Co"),
            url: Some("https://budgets.example.org/r-and-d"),
            on_instapaper: false,
            liked: true,
            archived: true,
            folder: None,
            tags: &[ESSAYS],
            text: Text::Ready(5_200),
            read: Some((0.2, 0.2)),
        },
        Article {
            title: DOCUMENT,
            author: None,
            url: None,
            on_instapaper: false,
            liked: false,
            archived: false,
            folder: None,
            tags: &[],
            text: Text::Ready(120),
            read: None,
        },
    ];

    /// Fills the library, and gives back what a fixture keeps of it.
    pub(super) async fn fill(library: &Library) -> Result<Filled, LibraryError> {
        let (work, kept_here, tag_list) = library
            .call(|connection| {
                let work = folders::create(connection, WORK, Residence::Instapaper)?;
                let kept_here = folders::create(connection, KEPT_HERE, Residence::Local)?;
                let mut tag_list = Vec::new();
                for name in [ESSAYS, WEB, GARDEN, UNUSED] {
                    let id = tags::create(connection, name)?;
                    tag_list.push(tags::get(connection, id)?);
                }
                Ok((work, kept_here, tag_list))
            })
            .await?;

        let mut rows = Vec::new();
        for (index, article) in ARTICLES.iter().enumerate() {
            let second = i64::try_from(index).expect("a small number") + 1;
            let (work_id, kept_id) = (work.id, kept_here.id);
            let tag_ids: Vec<_> = article
                .tags
                .iter()
                .map(|name| {
                    tag_list
                        .iter()
                        .find(|tag| tag.name == *name)
                        .expect("a tag that was made")
                        .id
                })
                .collect();
            let id = library
                .call(move |connection| {
                    let saved = jiff::Timestamp::from_second(second).expect("a time");
                    let residence = if article.on_instapaper {
                        Residence::Instapaper
                    } else {
                        Residence::Local
                    };
                    let origin = match (article.on_instapaper, article.url) {
                        (true, _) => Origin::Instapaper,
                        (false, Some(_)) => Origin::Url,
                        (false, None) => Origin::Document,
                    };
                    let mut new = NewItem::new(origin, residence, saved);
                    new.remote_id = article.on_instapaper.then_some(BookmarkId(1_000 + second));
                    new.url = article.url.map(str::to_owned);
                    new.title = Some(article.title.to_owned());
                    new.author = article.author.map(str::to_owned);
                    let (id, _) = items::upsert(connection, &new)?;

                    items::set_liked(connection, id, article.liked)?;
                    if article.archived {
                        items::set_archived(connection, id, true)?;
                    }
                    match article.folder {
                        Some(WORK) => {
                            items::set_folder(connection, id, Some(work_id))?;
                        }
                        Some(_) => {
                            items::set_folder(connection, id, Some(kept_id))?;
                        }
                        None => {}
                    }
                    for tag in tag_ids {
                        tags::add_to_item(connection, id, tag)?;
                    }
                    match article.text {
                        Text::Ready(words) => {
                            content::store(connection, id, &text_of(article, words))?;
                        }
                        Text::Unavailable => content::mark_unavailable(
                            connection,
                            id,
                            ContentSource::Instapaper,
                            saved,
                        )?,
                        Text::NotFetched => {}
                    }
                    if let Some((place, seen)) = article.read {
                        let progress = Progress {
                            percentage: place,
                            timestamp: saved,
                        };
                        items::set_progress(connection, id, progress)?;
                        items::set_seen(connection, id, seen)?;
                    }
                    Ok(id)
                })
                .await?;
            rows.push(row_of(library, id).await?);
        }
        rows.reverse();
        Ok((rows, vec![work, kept_here], tag_list))
    }

    fn text_of(article: &Article, words: u32) -> Content {
        let text = format!("# {}\n\nThe text of an invented article.", article.title);
        Content {
            plain_text: text.clone(),
            markdown: text,
            words: Some(words),
            paywalled: false,
            direction: None,
            language: Some("en".to_owned()),
            images: Vec::new(),
            source: ContentSource::Instapaper,
            fetched_at: jiff::Timestamp::from_second(1).expect("a time"),
        }
    }
}

impl Default for Fixture {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // The core closes before the runtime stops, as the app does.
        let _ = self.runtime.block_on(self.testing.core.close());
        let _ = std::fs::remove_dir_all(&self.images);
    }
}

/// What the screens said through their toasts channel, for a test to read.
#[derive(Clone, Default)]
pub struct Notices(std::rc::Rc<std::cell::RefCell<Vec<crate::contract::Notice>>>);

impl Notices {
    /// A `Toasts` for the `Init` of a screen, and the collector that keeps what
    /// it was told.
    pub fn collect() -> (crate::contract::Toasts, Self) {
        let (toasts, receiver) = crate::contract::Toasts::channel();
        let collected = Self::default();
        let sink = collected.clone();
        relm4::spawn_local(async move {
            while let Some(notice) = receiver.recv().await {
                sink.0.borrow_mut().push(notice);
            }
        });
        (toasts, collected)
    }

    /// Everything said so far, in order.
    pub fn all(&self) -> Vec<crate::contract::Notice> {
        self.0.borrow().clone()
    }

    /// Runs the main loop until `count` notices were said.
    pub fn wait_for(&self, count: usize) {
        super::display::wait_until("a toast", || self.0.borrow().len() >= count);
    }
}
