// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! One day in the app (TAR-077, part B): a person connects, reads, acts, loses
//! the network, meets another device, changes the account and closes the app,
//! in the whole window, on the real core and the fake Instapaper.
//!
//! After each step the tests look at three things, and name them in the
//! assertion: what is on **screen**, what is in the **library** and what the
//! **server** was told (the record of the fake, which lists each call once, in
//! order). The tour is a few tests that share one world: a library in a file,
//! so that the app can be closed and opened again, an account on the fake
//! server with invented articles, and one clock that the test moves, which both
//! the core and the server read (the hold-back of a deletion is ten seconds of
//! it, and no test waits for them).

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gtk::gdk::{Key, ModifierType};
use lectern_core::facade::row::{Row, TextState};
use lectern_core::facade::state::Network;
use lectern_core::facade::{Core, FacadeError};
use lectern_core::instapaper::fake::{Call, Endpoint, FakeConnector, FakeInstapaper, NewBookmark};
use lectern_core::instapaper::types::{
    ArticleAuthor, ArticleContent, ArticleMetadata, BookmarkId, Category, MoveTarget, ParsedArticle,
};
use lectern_core::instapaper::types::{Progress, UpdateRequest};
use lectern_core::instapaper::BookmarksApi;
use lectern_core::library::connection::Library;
use lectern_core::secrets::MemorySecretStore;
use relm4::gtk::glib;
use relm4::tokio::runtime::{Builder, Runtime};
use relm4::{adw, gtk};

use super::*;
use crate::contract::{ItemId, INBOX};
use crate::sections;
use crate::testing::display::{
    draw_content, press, resize, settle, settle_at_most, start_application, wait_until,
};
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_all_descendants_by_type, find_descendant_by_css_class,
    find_descendant_by_type,
};
use crate::testing::ComponentTester;
use lectern_core::facade::paths::Paths;
use lectern_core::library::types::Residence;

const NONE: ModifierType = ModifierType::empty();
const CTRL: ModifierType = ModifierType::CONTROL_MASK;

/// The articles that wait on the server of the first account.
const RIVER: &str = "The slow river and the patience of water";
const COAST: &str = "Maps of a quiet coast";
const TIDE: &str = "Why the tide returns";
const LIGHTHOUSE: &str = "Letters from a lighthouse";
const LICHENS: &str = "A field guide to lichens";
const BREAD: &str = "Notes on bread, salt and time";
/// What the person's phone saves while the tour goes on.
const MARSH: &str = "Dispatch from the salt marsh";
/// The token of the second account, for the day the person changes it.
const OTHER_TOKEN: &str = "fake-second-account-token-0123456789";

/// The world of the tour: what outlives a window.
struct World {
    fake: FakeInstapaper,
    secrets: Arc<MemorySecretStore>,
    folder: PathBuf,
    runtime: Runtime,
    /// The core that is open now, to close it before the runtime stops.
    core: std::cell::RefCell<Option<AppCore>>,
}

impl World {
    fn new() -> Self {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        // Not by the process id: each sandbox of the SDK counts its own and they
        // all share one `/tmp` (LIC-003), so the tours of two worktrees that run
        // at once would live in one library.
        let folder = gtk::glib::mkdtemp(std::env::temp_dir().join("lectern-tour.XXXXXX"))
            .expect("a temporary folder");
        let fake = FakeInstapaper::new();
        // The clock of the server and of the core is the day's, so that the
        // status says "just now" and not "353 days ago".
        fake.set_now(jiff::Timestamp::now());
        Self {
            fake,
            secrets: Arc::new(MemorySecretStore::default()),
            folder,
            runtime,
            core: std::cell::RefCell::new(None),
        }
    }

    /// The core, opened on the library of the world, as the app opens it.
    fn open_core(&self, network: Network) -> AppCore {
        let handle = self.runtime.handle().clone();
        let file = self.folder.join("library.sqlite");
        let images = self.folder.join("images");
        let (fake, secrets) = (self.fake.clone(), Arc::clone(&self.secrets));
        let clock = {
            let fake = self.fake.clone();
            Arc::new(move || fake.now())
        };
        let core = self.runtime.block_on(async move {
            let library = Library::open(&file).await.expect("the library file");
            Core::<FakeConnector, MemorySecretStore>::from_library(
                library,
                Paths::at(&file, images),
                handle,
                fake.connector(),
                secrets,
                clock,
                network,
            )
            .await
            .expect("a core")
        });
        // The same core is the door of the library and the door of the reader.
        let core = AppCore::from_doors(Arc::new(core.clone()), Arc::new(core));
        *self.core.borrow_mut() = Some(core.clone());
        core
    }

    /// Closes the core that is open, as the app does when its last window goes.
    fn close_core(&self) {
        if let Some(core) = self.core.borrow_mut().take() {
            let _ = self.runtime.block_on(core.close());
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.close_core();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// The parse of an invented article: a body of `paragraphs` paragraphs.
fn parse_of(title: &str, paragraphs: usize) -> ParsedArticle {
    let words = "Some invented words. ".repeat(12);
    let body = (0..paragraphs).fold(String::new(), |mut body, n| {
        let _ = write!(body, "<p>Paragraph {n}. {words}</p>");
        body
    });
    ParsedArticle {
        metadata: ArticleMetadata {
            title: Some(title.to_owned()),
            author: Some(ArticleAuthor {
                name: "An Invented Author".to_owned(),
                url: None,
            }),
            pubtime: None,
            thumbnail: None,
            description: None,
            private_source: None,
            category: Category::default(),
        },
        content: ArticleContent {
            body: Some(body),
            images: Vec::new(),
            words: Some(u64::try_from(paragraphs * 36).expect("a small number")),
            paywalled: false,
            direction: Some("ltr".to_owned()),
        },
    }
}

/// What the first account holds: four articles in the Inbox (one a favorite,
/// one with a tag), one in the Archive and one in the folder Work. Each is
/// saved a second after the one before, so that the order is known.
fn seed(fake: &FakeInstapaper) -> Vec<BookmarkId> {
    fake.add_folder("Work");
    let articles = [
        NewBookmark::url("https://river.example.org/patience").title(RIVER),
        NewBookmark::url("https://coast.example.org/maps")
            .title(COAST)
            .liked(),
        NewBookmark::url("https://lichens.example.org/guide")
            .title(LICHENS)
            .archived(),
        NewBookmark::url("https://bread.example.org/notes")
            .title(BREAD)
            .in_folder("Work"),
        NewBookmark::url("https://tide.example.org/returns")
            .title(TIDE)
            .tagged("nature"),
        NewBookmark::url("https://lighthouse.example.org/letters").title(LIGHTHOUSE),
    ];
    let mut ids = Vec::new();
    for article in articles {
        fake.advance(Duration::from_secs(1));
        ids.push(fake.add_bookmark(article));
    }
    for (id, title) in ids
        .iter()
        .zip([RIVER, COAST, LICHENS, BREAD, TIDE, LIGHTHOUSE])
    {
        fake.set_parse(*id, parse_of(title, 160));
    }
    fake.advance(Duration::from_secs(1));
    ids
}

/// One call of the record, in a few plain words; what is not one of the
/// changes keeps its debug form.
fn plain(call: &Call) -> String {
    match call {
        Call::MoveBookmark(id, MoveTarget::Archive) => format!("archive {}", id.0),
        Call::MoveBookmark(id, MoveTarget::Home) => format!("inbox {}", id.0),
        Call::MoveBookmark(id, MoveTarget::Folder(folder)) => {
            format!("folder {} {}", id.0, folder.0)
        }
        Call::LikeBookmark(id) => format!("like {}", id.0),
        Call::UnlikeBookmark(id) => format!("unlike {}", id.0),
        Call::DeleteBookmark(id) => format!("delete {}", id.0),
        Call::SaveBookmark(request) => {
            format!("save {}", request.url.as_deref().unwrap_or("(no address)"))
        }
        Call::UpdateBookmark(id, request) if request.progress.is_some() => {
            let percentage = request.progress.map_or(0.0, |progress| progress.percentage);
            format!("progress {} {:.0}%", id.0, percentage * 100.0)
        }
        Call::Me => "me".to_owned(),
        Call::ListFolders => "folders".to_owned(),
        Call::ListTags => "tags".to_owned(),
        Call::SyncBookmarks(_) => "pull".to_owned(),
        Call::ParseBookmark(id, _) => format!("parse {}", id.0),
        Call::TagBookmark(id, request) => format!(
            "tags {} +{} -{}",
            id.0,
            request.add_tags.len(),
            request.remove_tags.len()
        ),
        other => format!("{other:?}"),
    }
}

/// What a cycle asks to read: the account, the lists, the pull and the texts.
/// The rest of what the server was told is a change.
fn changes(told: &[String]) -> Vec<&String> {
    told.iter()
        .filter(|call| {
            !(["me", "folders", "tags", "pull"].contains(&call.as_str())
                || call.starts_with("parse "))
        })
        .collect()
}

/// What a cycle with nothing to send reads.
fn the_pull() -> Vec<String> {
    shelf(&["folders", "tags", "pull"])
}

/// What the server hears when the person asks for a sync with one change
/// waiting: the change, and then the pull.
fn sent(changes: &[&str]) -> Vec<String> {
    changes
        .iter()
        .map(|change| (*change).to_owned())
        .chain(the_pull())
        .collect()
}

/// What the library holds, shelf by shelf.
#[derive(Debug, Default, PartialEq)]
struct Shelves {
    inbox: Vec<String>,
    favorites: Vec<String>,
    archive: Vec<String>,
    work: Vec<String>,
}

fn shelf(titles: &[&str]) -> Vec<String> {
    titles.iter().map(|title| (*title).to_owned()).collect()
}

/// The window and its world.
struct Tour {
    shell: ComponentTester<Window>,
    window: adw::ApplicationWindow,
    core: AppCore,
    /// Drops after the window: the order of the fields is the order of the drops.
    world: World,
    /// How many calls of the record were looked at already.
    looked: std::cell::Cell<usize>,
    /// Where the window keeps the area, the section and the size.
    settings: gtk::gio::Settings,
}

impl Tour {
    /// The window of a person who has never connected: no account, the
    /// network there, a server with articles waiting.
    fn new() -> Self {
        let world = World::new();
        seed(&world.fake);
        Self::on(
            world,
            super::restore::tests::settings_in_memory(),
            Network::Online,
        )
    }

    /// The window of a world, opened where `settings` say the person was.
    fn on(world: World, settings: gtk::gio::Settings, network: Network) -> Self {
        let core = world.open_core(network);
        let shell = open_window(&core, &settings);
        let window = shell.widget().clone();
        resize(&window, 1400, 900);
        let tour = Self {
            shell,
            window,
            core,
            world,
            looked: std::cell::Cell::new(0),
            settings,
        };
        tour.shell.process_events();
        tour
    }

    fn wait(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        wait_until(what, || {
            self.shell.process_events();
            condition(self)
        });
    }

    // --- The screen -----------------------------------------------------------

    fn list(&self) -> adw::ToolbarView {
        self.shell.model().list.widget().clone()
    }

    /// The titles of the rows on screen, in order.
    fn titles(&self) -> Vec<String> {
        find_all_descendants_by_css_class(&self.list(), "list-title")
            .into_iter()
            .filter(WidgetExt::is_mapped)
            .filter_map(|title| title.downcast::<gtk::Label>().ok())
            .map(|title| title.label().to_string())
            .collect()
    }

    /// What the sidebar says: the names and the counts, in order.
    fn sidebar(&self) -> Vec<String> {
        let sections = self.shell.model().sections.widget().clone();
        find_all_descendants_by_type::<gtk::Label>(&sections)
            .into_iter()
            .filter(WidgetExt::is_mapped)
            .map(|label| label.text().to_string())
            .collect()
    }

    /// The lines of the status at the foot of the sidebar.
    fn status_lines(&self) -> Vec<String> {
        let sections = self.shell.model().sections.widget().clone();
        let Some(bar) = find_descendant_by_css_class(&sections, "status-bar") else {
            return Vec::new();
        };
        find_all_descendants_by_type::<gtk::Label>(&bar)
            .into_iter()
            .filter(WidgetExt::is_mapped)
            .map(|label| label.text().to_string())
            .filter(|text| !text.is_empty())
            .collect()
    }

    /// The article that the window says is open.
    fn open(&self) -> Option<ItemId> {
        self.shell.model().item.map(|item| item.id)
    }

    fn toast(&self) -> Option<String> {
        self.shell
            .model()
            .showing
            .as_ref()
            .map(|showing| showing.said.clone())
    }

    // --- The library ----------------------------------------------------------

    fn row(&self, item: ItemId) -> Result<Row, FacadeError> {
        now(self.core.item(item))
    }

    /// The article with this title, wherever it is.
    fn find(&self, title: &str) -> Option<Row> {
        [INBOX, View::Liked, View::Archive]
            .into_iter()
            .chain(self.folders().into_iter().map(View::Folder))
            .flat_map(|view| {
                now(self.core.list(view, None, 100)).map_or_else(|_| Vec::new(), |page| page.rows)
            })
            .find(|row| row.item.title.as_deref() == Some(title))
    }

    fn folders(&self) -> Vec<crate::contract::FolderId> {
        now(self.core.folders())
            .unwrap_or_default()
            .into_iter()
            .map(|folder| folder.id)
            .collect()
    }

    fn id(&self, title: &str) -> ItemId {
        self.find(title)
            .unwrap_or_else(|| panic!("{title:?} is not in the library"))
            .item
            .id
    }

    /// What each shelf of the library holds, by title, newest first.
    fn shelves(&self) -> Shelves {
        let work = now(self.core.folders())
            .unwrap_or_default()
            .into_iter()
            .find(|folder| folder.title == "Work")
            .map(|folder| View::Folder(folder.id));
        Shelves {
            inbox: self.titles_of(INBOX),
            favorites: self.titles_of(View::Liked),
            archive: self.titles_of(View::Archive),
            work: work.map_or_else(Vec::new, |view| self.titles_of(view)),
        }
    }

    /// The names and counts of the sidebar, down to its Folders heading.
    fn counts_on_screen(&self) -> Vec<String> {
        let sidebar = self.sidebar();
        let end = sidebar
            .iter()
            .position(|text| text == "Folders")
            .unwrap_or(sidebar.len());
        sidebar[..end].to_vec()
    }

    fn titles_of(&self, view: View) -> Vec<String> {
        now(self.core.list(view, None, 100))
            .expect("the list")
            .rows
            .into_iter()
            .map(|row| crate::core::words::title_of(&row.item))
            .collect()
    }

    // --- The server -----------------------------------------------------------

    /// Everything the server was told since the last look, as plain words, and
    /// the look moves on.
    fn told(&self) -> Vec<String> {
        let calls = self.world.fake.calls();
        let new = calls[self.looked.get().min(calls.len())..].to_vec();
        self.looked.set(calls.len());
        new.iter().map(plain).collect()
    }

    fn pulls(&self) -> usize {
        self.world
            .fake
            .calls()
            .iter()
            .filter(|call| matches!(call, Call::SyncBookmarks(_)))
            .count()
    }

    // --- What the person does -------------------------------------------------

    /// The person closes the window, the app ends, and the app is opened again
    /// on the same library, where the window kept the person.
    fn close_and_open(self) -> Self {
        let Self {
            shell,
            window,
            core,
            world,
            settings,
            looked,
        } = self;
        let network = core.status().network;
        window.close();
        shell.process_events();
        drop(shell);
        drop(window);
        drop(core);
        world.close_core();
        let tour = Self::on(world, settings, network);
        tour.looked.set(looked.get());
        tour
    }

    /// The window of a person who connected and whose first sync is done.
    fn connected() -> Self {
        let tour = Self::new();
        tour.network(true);
        tour.connect(FakeInstapaper::TOKEN);
        tour.wait("the first sync", |it| it.titles().len() == 4 && it.synced());
        tour.close_preferences();
        tour.wait("the downloads", |it| it.parses() >= 4);
        tour.wait("the cycle to end", Tour::idle);
        settle();
        tour
    }

    fn idle(&self) -> bool {
        matches!(
            self.core.status().activity,
            lectern_core::facade::state::Activity::Idle
        )
    }

    fn synced(&self) -> bool {
        self.status_lines().first().map(String::as_str) == Some("Synced with Instapaper")
    }

    /// How many texts the server was asked for.
    fn parses(&self) -> usize {
        self.world
            .fake
            .calls()
            .iter()
            .filter(|call| matches!(call, Call::ParseBookmark(..)))
            .count()
    }

    /// Ctrl+R, and the wait for the cycle that it starts to end.
    fn sync_now(&self) {
        let before = self.pulls();
        press(Key::r, CTRL);
        self.wait("a pull", |it| it.pulls() > before);
        self.wait("the cycle to end", Self::idle);
        settle();
    }

    /// The network goes or comes, as the system's monitor says it to the banner
    /// of the list, which tells the core.
    fn network(&self, available: bool) {
        gtk::gio::NetworkMonitor::default().emit_by_name::<()>("network-changed", &[&available]);
        let wanted = if available {
            Network::Online
        } else {
            Network::Offline
        };
        self.wait("the core to know", |it| it.core.status().network == wanted);
    }

    /// Preferences, the token pasted, Connect: the person's first sync.
    fn connect(&self, token: &str) {
        self.shell.send_input(Msg::Action(Id::Preferences));
        let dialog = self.shell.model().preferences.widget().clone();
        self.wait("the dialog", |_| dialog.is_mapped());
        let field: adw::PasswordEntryRow =
            find_descendant_by_type(&dialog).expect("the field of the token");
        field.set_text(token);
        Self::calm();
        let connect = find_all_descendants_by_type::<adw::ButtonRow>(&dialog)
            .into_iter()
            .find(|row| row.title().starts_with("Connect"))
            .expect("Connect");
        connect.emit_by_name::<()>("activated", &[]);
    }

    /// The person chooses an article, and its text is on the page.
    fn select(&self, title: &str) {
        let item = self.id(title);
        self.shell.model().list.emit(list::Input::Focus);
        self.shell.model().list.emit(list::Input::Select(item));
        self.wait("the article on the page", |it| {
            it.open() == Some(item)
                && it.shell.model().reader.model().shown() == Some(item)
                && it.drawn()
        });
        Self::calm();
    }

    /// Ctrl+R, and the wait for the cycle to end, for a cycle that may make no
    /// pull (a server that said to wait).
    fn sync_now_asked(&self) {
        let before = self.world.fake.calls().len();
        press(Key::r, CTRL);
        self.wait("the server to be asked", |it| {
            it.world.fake.calls().len() > before
        });
        self.wait("the cycle to end", Self::idle);
        settle();
    }

    /// The loop is quiet, or as quiet as it gets while a spinner turns.
    fn calm() {
        settle_at_most(Duration::from_secs(1));
    }

    /// The text of the article is laid out, so that the page has somewhere to go.
    fn drawn(&self) -> bool {
        self.shell.model().reader.model().place().is_some()
    }

    /// The person reads down to `fraction` of the article and stops.
    fn read_to(&self, fraction: f64) {
        let model = self.shell.model();
        let message = model.reader.model().reads_to(fraction);
        model.reader.emit(message);
        drop(model);
        Self::calm();
    }

    /// The person touches the article: the page says it moved after a gesture.
    fn touch_the_page(&self) {
        let at = self.shell.model().reader.model().place().unwrap_or(0.0);
        let model = self.shell.model();
        let message = model.reader.model().reads_to(at);
        model.reader.emit(message);
        drop(model);
        self.wait("the touch", |it| it.shell.model().reader.model().touched());
    }

    /// The place that the library keeps for the article.
    fn place_of(&self, item: ItemId) -> Option<f64> {
        self.row(item)
            .ok()
            .and_then(|row| row.item.progress)
            .map(|progress| progress.percentage)
    }

    /// A key, and the wait for the toast that it must bring.
    fn key_toast(&self, key: Key, state: ModifierType, toast: &str) {
        press(key, state);
        self.wait(toast, |it| it.toast().as_deref() == Some(toast));
    }

    /// Types text key by key into what has the keyboard.
    fn type_text(text: &str) {
        for character in text.chars() {
            crate::testing::display::type_char(character);
        }
        settle();
    }

    /// More Actions, then Move to Folder…, then the folder: by the keyboard.
    fn move_to_folder(&self, title: &str) {
        let more = find_all_descendants_by_type::<gtk::MenuButton>(&self.window)
            .into_iter()
            .find(|button| button.icon_name().as_deref() == Some("view-more-symbolic"))
            .expect("More Actions");
        more.popup();
        let menu = more.popover().expect("the menu");
        self.wait("the menu", |_| menu.is_mapped());
        let line = find_all_descendants_by_type::<gtk::Label>(&menu)
            .into_iter()
            .find(|label| label.text() == "Move to Folder…")
            .expect("the line")
            .ancestor(glib::Type::from_name("GtkModelButton").expect("the buttons of a menu"))
            .expect("its button");
        assert!(line.grab_focus());
        press(Key::Return, NONE);
        let reader = self.shell.model().reader.widget().clone();
        let folders = || {
            find_all_descendants_by_type::<gtk::ListBox>(&reader)
                .into_iter()
                .find(|list| {
                    list.is_mapped() && list.ancestor(gtk::Popover::static_type()).is_some()
                })
        };
        self.wait("the folders", |_| folders().is_some());
        settle();
        let row = find_all_descendants_by_type::<gtk::ListBoxRow>(&folders().expect("the folders"))
            .into_iter()
            .find(|row| {
                find_all_descendants_by_type::<gtk::Label>(row)
                    .iter()
                    .any(|label| label.text() == title)
            })
            .expect("the line of the folder");
        assert!(row.grab_focus());
        press(Key::Return, NONE);
        settle();
    }

    /// How the article stands in the library and on the server, as one line:
    /// where it is, whether it is a favorite and its tags. The two lines of an
    /// article that both sides agree on are the same.
    fn stands(&self, title: &str) -> (String, String) {
        let row = self.find(title).expect("the article");
        let place = if row.item.archived {
            "archive".to_owned()
        } else {
            row.folder.clone().unwrap_or_else(|| "inbox".to_owned())
        };
        let mut tags: Vec<_> = row.tags.iter().map(|tag| tag.name.clone()).collect();
        tags.sort();
        let library = format!("{place}, liked {}, tags {tags:?}", row.item.liked);

        let bookmark = self
            .world
            .fake
            .bookmark(row.item.remote_id.expect("a bookmark"))
            .expect("the server has it");
        let place = if bookmark.archived {
            "archive".to_owned()
        } else {
            bookmark
                .folder_id
                .and_then(|id| {
                    self.world
                        .fake
                        .folders()
                        .into_iter()
                        .find(|folder| folder.id == id)
                })
                .map_or_else(|| "inbox".to_owned(), |folder| folder.title)
        };
        let mut tags: Vec<_> = bookmark.tags.iter().map(|tag| tag.name.clone()).collect();
        tags.sort();
        let server = format!("{place}, liked {}, tags {tags:?}", bookmark.liked);
        (library, server)
    }

    /// What is on screen is what is wanted, within three seconds: the counts of
    /// the sidebar are read again at most once a second while a pull brings
    /// many articles.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the callers write the wanted list where it is called"
    )]
    fn eventually(
        &self,
        step: &str,
        on_screen: impl Fn(&Self) -> Vec<String>,
        wanted: Vec<String>,
    ) {
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while on_screen(self) != wanted && std::time::Instant::now() < end {
            crate::testing::display::run_for(Duration::from_millis(50));
        }
        assert_eq!(on_screen(self), wanted, "{step}");
    }

    /// What another device of the same account does to the server, without
    /// leaving a trace in the record.
    fn on_another_device<T>(&self, change: impl AsyncFnOnce(&FakeInstapaper) -> T) -> T {
        let other = self.world.fake.other_app();
        self.world
            .runtime
            .block_on(async move { change(&other).await })
    }

    /// Closes the dialog of Preferences.
    fn close_preferences(&self) {
        let dialog = self.shell.model().preferences.widget().clone();
        dialog.close();
        self.wait("the dialog to close", |_| !dialog.is_mapped());
        settle();
    }
}

/// The window, open and mapped, with the state of the window in memory.
fn open_window(core: &AppCore, settings: &gtk::gio::Settings) -> ComponentTester<Window> {
    start_application();
    let restored = super::restore::Restore::load(settings);
    let shell = ComponentTester::<Window>::launch_keeping(
        Init {
            area: restored.area,
            view: restored.view,
            core: core.clone(),
            settings: Some(settings.clone()),
        },
        (),
    );
    let window = shell.widget().clone();
    draw_content(&window, false);
    window.present();
    wait_until("the window", || window.is_mapped());
    shell
}

/// Waits for an answer of the core away from the loop of the window.
fn now<T>(answer: impl std::future::Future<Output = T>) -> T {
    relm4::tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime")
        .block_on(answer)
}

// --- The tour -------------------------------------------------------------------

/// The articles of the first sync, newest first, as the Inbox shows them.
fn inbox_after_the_first_sync() -> Vec<String> {
    shelf(&[LIGHTHOUSE, TIDE, COAST, RIVER])
}

fn counts(inbox: &str, favorites: &str, archive: &str, work: &str) -> Vec<String> {
    shelf(&[
        "Inbox",
        inbox,
        "Favorites",
        favorites,
        "Archive",
        archive,
        "Work",
        work,
        "nature",
        "1",
    ])
}

#[gtk::test]
fn the_first_sync_fills_the_library_and_a_read_that_stops_keeps_its_place() {
    let tour = Tour::new();
    tour.network(true);

    // 1. No account: nothing on screen, in the library or on the server.
    assert_eq!(
        tour.status_lines(),
        ["Not connected to Instapaper", "To Read stays in Lectern"],
        "1: on screen"
    );
    assert!(tour.titles().is_empty(), "1: on screen");
    assert_eq!(tour.shelves(), Shelves::default(), "1: in the library");
    assert!(
        tour.world.fake.calls().is_empty(),
        "1: the server heard nothing"
    );

    // 2. A token in Preferences, and Connect.
    tour.connect(FakeInstapaper::TOKEN);
    tour.wait("the first sync", |it| it.titles().len() == 4 && it.synced());
    tour.close_preferences();
    tour.wait("the texts", |it| it.parses() >= 4);
    tour.wait("the cycle to end", Tour::idle);
    settle();
    assert_eq!(tour.titles(), inbox_after_the_first_sync(), "2: on screen");
    tour.eventually(
        "2: on screen",
        Tour::counts_on_screen,
        counts("4", "1", "1", "1"),
    );
    assert_eq!(
        tour.status_lines(),
        ["Synced with Instapaper", "Just now"],
        "2: on screen"
    );
    assert_eq!(
        tour.shelves(),
        Shelves {
            inbox: inbox_after_the_first_sync(),
            favorites: shelf(&[COAST]),
            archive: shelf(&[LICHENS]),
            work: shelf(&[BREAD]),
        },
        "2: in the library"
    );
    let remote = |title: &str| {
        let row = tour.find(title).expect("an article of the first sync");
        assert_eq!(row.item.residence, Residence::Instapaper, "{title}");
        row.item.remote_id.expect("its bookmark").0
    };
    let inbox_ids: Vec<i64> = inbox_after_the_first_sync()
        .iter()
        .map(|title| remote(title))
        .collect();
    let told = tour.told();
    assert_eq!(
        told[..4],
        ["me", "folders", "tags", "pull"],
        "2: the server, once each"
    );
    let mut texts: Vec<_> = told[4..].to_vec();
    texts.sort();
    texts.dedup();
    assert_eq!(
        texts.len(),
        told.len() - 4,
        "2: no text asked for twice: {told:?}"
    );
    for id in &inbox_ids {
        assert!(
            texts.contains(&format!("parse {id}")),
            "2: the text of {id}"
        );
    }
    assert_eq!(
        changes(&told),
        Vec::<&String>::new(),
        "2: a first sync only reads"
    );

    // 3. Read an article down to its 40% and leave it for another.
    let (river, lighthouse) = (tour.id(RIVER), tour.id(LIGHTHOUSE));
    tour.select(RIVER);
    assert!(
        tour.shell
            .model()
            .reader
            .model()
            .place()
            .is_some_and(|place| place < 0.001),
        "3: from the start"
    );
    tour.read_to(0.4);
    tour.select(LIGHTHOUSE);
    tour.wait("the place to be kept", |it| {
        it.place_of(river).is_some_and(|place| near(place, 0.4))
    });
    assert_eq!(tour.open(), Some(lighthouse), "3: on screen");
    assert!(
        tour.shell
            .model()
            .reader
            .model()
            .place()
            .is_some_and(|place| place < 0.001),
        "3: the other article opens at its own start"
    );
    tour.sync_now();
    assert_eq!(
        tour.told(),
        [
            format!("progress {} 40%", remote(RIVER)),
            "folders".into(),
            "tags".into(),
            "pull".into()
        ],
        "3: the server heard the place once, and then only the pull"
    );
    tour.select(RIVER);
    let place = tour.shell.model().reader.model().place().expect("a place");
    assert!(near(place, 0.4), "3: it resumes where it stopped: {place}");

    // 4. Search: the results are on screen, and the server hears nothing.
    press(Key::f, CTRL);
    settle();
    Tour::type_text("tide");
    tour.wait("the result", |it| it.titles() == shelf(&[TIDE]));
    assert!(
        tour.world.fake.calls().len() == tour.looked.get(),
        "4: the search never leaves the machine"
    );
    press(Key::Escape, NONE);
    press(Key::Escape, NONE);
    tour.wait("the section again", |it| {
        it.titles() == inbox_after_the_first_sync()
    });
    assert!(
        tour.world.fake.calls().len() == tour.looked.get(),
        "4: nor does closing it"
    );
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.02
}

/// The id that the server gave the article.
fn remote(tour: &Tour, title: &str) -> i64 {
    tour.find(title)
        .unwrap_or_else(|| panic!("{title:?} is not in the library"))
        .item
        .remote_id
        .expect("an article of Instapaper")
        .0
}

#[gtk::test]
fn archive_and_favorite_each_go_once_and_each_undo_goes_once() {
    let tour = Tour::connected();
    tour.told();
    let (tide, river) = (tour.id(TIDE), tour.id(RIVER));
    let (tide_bookmark, river_bookmark) = (remote(&tour, TIDE), remote(&tour, RIVER));

    // Archive: the article leaves the Inbox, the next one opens, the toast
    // offers Undo, and the server hears it when the sync is asked for.
    tour.select(TIDE);
    tour.key_toast(Key::a, NONE, "Article archived");
    assert_eq!(
        tour.titles(),
        shelf(&[LIGHTHOUSE, COAST, RIVER]),
        "archive: on screen"
    );
    tour.eventually(
        "archive: on screen",
        Tour::counts_on_screen,
        counts("3", "1", "2", "1"),
    );
    assert!(
        tour.row(tide).expect("still there").item.archived,
        "archive: in the library"
    );
    assert_eq!(
        tour.told(),
        Vec::<String>::new(),
        "archive: nothing leaves before the sync"
    );
    tour.sync_now();
    assert_eq!(
        tour.told(),
        sent(&[&format!("archive {tide_bookmark}")]),
        "archive: the server"
    );

    // Undo: it comes back to the Inbox where it was, and goes back once.
    press(Key::z, CTRL);
    tour.wait("the article back", |it| it.titles().len() == 4);
    assert_eq!(
        tour.titles(),
        shelf(&[LIGHTHOUSE, TIDE, COAST, RIVER]),
        "undo archive: on screen"
    );
    assert_eq!(tour.toast(), None, "undo archive: the toast is gone");
    assert!(
        !tour.row(tide).expect("there").item.archived,
        "undo archive: in the library"
    );
    tour.sync_now();
    assert_eq!(
        tour.told(),
        sent(&[&format!("inbox {tide_bookmark}")]),
        "undo archive: the server"
    );

    // Favorite, with its Undo before the sync: the two cancel, and the server
    // hears nothing of either.
    tour.select(RIVER);
    press(Key::l, NONE);
    tour.wait("favorite", |it| {
        it.row(river).is_ok_and(|row| row.item.liked)
    });
    tour.eventually(
        "favorite: on screen",
        Tour::counts_on_screen,
        counts("4", "2", "1", "1"),
    );
    press(Key::z, CTRL);
    tour.wait("not a favorite", |it| {
        it.row(river).is_ok_and(|row| !row.item.liked)
    });
    tour.eventually(
        "undo favorite: on screen",
        Tour::counts_on_screen,
        counts("4", "1", "1", "1"),
    );
    tour.sync_now();
    assert_eq!(
        tour.told(),
        the_pull(),
        "favorite and undo: the server heard no change"
    );

    // Favorite, synced, and then undone.
    press(Key::l, NONE);
    tour.wait("favorite", |it| {
        it.row(river).is_ok_and(|row| row.item.liked)
    });
    tour.sync_now();
    assert_eq!(
        tour.told(),
        sent(&[&format!("like {river_bookmark}")]),
        "favorite: the server"
    );
    press(Key::z, CTRL);
    tour.wait("not a favorite", |it| {
        it.row(river).is_ok_and(|row| !row.item.liked)
    });
    tour.sync_now();
    assert_eq!(
        tour.told(),
        sent(&[&format!("unlike {river_bookmark}")]),
        "undo favorite: the server"
    );
}

#[gtk::test]
fn a_tag_and_a_move_each_go_once_and_each_undo_goes_once() {
    let tour = Tour::connected();
    tour.told();
    let river = tour.id(RIVER);
    let river_bookmark = remote(&tour, RIVER);
    tour.select(RIVER);

    // A tag: it is on the article and in the sidebar, then it is not.
    press(Key::t, NONE);
    crate::testing::display::run_for(Duration::from_millis(300));
    Tour::type_text("rivers");
    press(Key::Return, NONE);
    tour.wait("the tag", |it| {
        it.row(river).is_ok_and(|row| row.tags.len() == 1)
    });
    press(Key::Escape, NONE);
    settle();
    tour.wait("tag: on screen", |it| {
        it.counts_on_screen().iter().any(|text| text == "rivers")
    });
    tour.sync_now();
    assert_eq!(
        tour.told(),
        sent(&[&format!("tags {river_bookmark} +1 -0")]),
        "tag: the server"
    );
    press(Key::z, CTRL);
    tour.wait("no tag", |it| {
        it.row(river).is_ok_and(|row| row.tags.is_empty())
    });
    tour.sync_now();
    assert_eq!(
        tour.told(),
        sent(&[&format!("tags {river_bookmark} +0 -1")]),
        "undo tag: the server"
    );
    assert!(
        !tour.sidebar().iter().any(|text| text == "rivers"),
        "undo tag: on screen"
    );

    // Move to a folder, and back.
    tour.move_to_folder("Work");
    tour.wait("in the folder", |it| {
        it.row(river).is_ok_and(|row| row.folder.is_some())
    });
    assert_eq!(
        tour.toast().as_deref(),
        Some("Article moved to Work"),
        "move: on screen"
    );
    assert_eq!(
        tour.shelves().work,
        shelf(&[BREAD, RIVER]),
        "move: in the library"
    );
    tour.sync_now();
    let work = now(tour.core.folders()).expect("folders")[0].id.0;
    assert_eq!(
        tour.told(),
        sent(&[&format!("folder {river_bookmark} {work}")]),
        "move: the server"
    );
    press(Key::z, CTRL);
    tour.wait("in the Inbox", |it| {
        it.row(river).is_ok_and(|row| row.folder.is_none())
    });
    assert_eq!(
        tour.shelves().inbox,
        shelf(&[LIGHTHOUSE, TIDE, COAST, RIVER]),
        "undo move: in the library"
    );
    tour.sync_now();
    assert_eq!(
        tour.told(),
        sent(&[&format!("inbox {river_bookmark}")]),
        "undo move: the server"
    );
}

#[gtk::test]
fn a_deletion_is_held_back_and_its_undo_after_it_was_sent_saves_the_article_again() {
    let tour = Tour::connected();
    tour.told();
    let river = tour.id(RIVER);
    let river_bookmark = remote(&tour, RIVER);

    // Delete: the article is gone from the screen and the library, and the
    // server hears nothing, for the undo has ten seconds.
    tour.select(RIVER);
    tour.key_toast(Key::Delete, NONE, "Article deleted");
    assert_eq!(
        tour.titles(),
        shelf(&[LIGHTHOUSE, TIDE, COAST]),
        "delete: on screen"
    );
    tour.eventually(
        "delete: on screen",
        Tour::counts_on_screen,
        counts("3", "1", "1", "1"),
    );
    assert!(tour.row(river).is_err(), "delete: in the library");
    tour.sync_now();
    assert_eq!(
        tour.told(),
        the_pull(),
        "delete: held back, the server heard nothing"
    );

    // Undo within the ten seconds: it is back, and the server never knew.
    press(Key::z, CTRL);
    tour.wait("the article back", |it| it.row(river).is_ok());
    assert_eq!(
        tour.titles(),
        inbox_after_the_first_sync(),
        "undo delete: on screen"
    );
    assert_eq!(
        tour.shelves().inbox,
        inbox_after_the_first_sync(),
        "undo delete: in the library"
    );
    tour.sync_now();
    assert_eq!(
        tour.told(),
        the_pull(),
        "undo delete: nothing was sent, nothing to take back"
    );

    // Delete, and the ten seconds pass: the server hears it once.
    tour.select(RIVER);
    tour.key_toast(Key::Delete, NONE, "Article deleted");
    tour.world.fake.advance(Duration::from_secs(11));
    tour.sync_now();
    assert_eq!(
        tour.told(),
        sent(&[&format!("delete {river_bookmark}")]),
        "delete after the hold-back: the server, once"
    );
    assert_eq!(
        tour.world.fake.bookmark(BookmarkId(river_bookmark)),
        None,
        "the server lost it"
    );

    // Undo after the server heard it: the article is back with the id it had,
    // the toast says it was saved again, and the server hears one save.
    press(Key::z, CTRL);
    tour.wait("the article back", |it| it.row(river).is_ok());
    assert_eq!(
        tour.toast().as_deref(),
        Some("Article saved again on Instapaper, without its highlights"),
        "undo after the send: on screen"
    );
    assert_eq!(
        tour.shelves().inbox.len(),
        4,
        "undo after the send: in the library"
    );
    tour.sync_now();
    assert_eq!(
        tour.told(),
        sent(&["save https://river.example.org/patience"]),
        "undo after the send: the server, one save"
    );
    assert_eq!(
        tour.shelves().inbox.len(),
        4,
        "undo after the send: still one article, not two"
    );
    assert_eq!(
        tour.titles().iter().filter(|title| *title == RIVER).count(),
        1,
        "on screen too"
    );
}

#[gtk::test]
fn an_address_is_saved_and_goes_once_and_the_network_that_leaves_holds_each_change_for_its_return()
{
    let tour = Tour::connected();
    tour.told();

    // Save an address: it is at the top at once, it is not on the server yet,
    // and after the hold-back the server hears one save.
    press(Key::n, CTRL);
    crate::testing::display::run_for(Duration::from_millis(300));
    Tour::type_text("https://example.org/a-new-one");
    press(Key::Return, NONE);
    tour.wait("the toast", |it| {
        it.toast().as_deref() == Some("Article saved")
    });
    assert_eq!(tour.titles().len(), 5, "save: on screen");
    assert_eq!(
        tour.titles()[0],
        "example.org/a-new-one",
        "save: on screen by its address, until its title comes"
    );
    assert_eq!(tour.shelves().inbox.len(), 5, "save: in the library");
    assert_eq!(tour.told(), Vec::<String>::new(), "save: held back");
    tour.world.fake.advance(Duration::from_secs(11));
    tour.sync_now();
    let told = tour.told();
    assert_eq!(
        told.iter()
            .filter(|call| *call == "save https://example.org/a-new-one")
            .count(),
        1,
        "save: the server, once: {told:?}"
    );
    assert_eq!(changes(&told).len(), 1, "save: and nothing else: {told:?}");
    assert_eq!(
        tour.shelves().inbox.len(),
        5,
        "save: still one article, not two"
    );
    tour.told();

    // The network goes, three times. Each time the person acts, the screen and
    // the library follow, the server hears nothing, and when the network
    // comes back it hears the change once.
    let tide = tour.id(TIDE);
    let tide_bookmark = remote(&tour, TIDE);
    tour.select(TIDE);
    for (round, expected) in [(0, "like"), (1, "unlike"), (2, "like")] {
        tour.network(false);
        if round == 0 {
            tour.wait("the banner", |it| {
                find_all_descendants_by_type::<adw::Banner>(&it.window)
                    .iter()
                    .any(|banner| {
                        banner.is_revealed()
                            && banner.title() == "You’re offline. Changes sync when you reconnect."
                    })
            });
        }
        press(Key::l, NONE);
        tour.wait("the flip", |it| {
            it.row(tide)
                .is_ok_and(|row| row.item.liked == (round % 2 == 0))
        });
        tour.eventually(
            &format!("offline {round}: on screen"),
            |it| vec![it.counts_on_screen().swap_remove(3)],
            shelf(&[if round % 2 == 0 { "2" } else { "1" }]),
        );
        assert_eq!(
            tour.core.status().waiting,
            1,
            "offline {round}: one change waits"
        );
        assert_eq!(
            tour.told(),
            Vec::<String>::new(),
            "offline {round}: the server heard nothing"
        );
        tour.network(true);
        tour.wait("the change to go", |it| {
            it.core.status().waiting == 0 && it.idle()
        });
        assert_eq!(
            tour.told(),
            sent(&[&format!("{expected} {tide_bookmark}")]),
            "back {round}: the server, once"
        );
    }
}

/// The reader's lines of text, to find a band or a button by what it says.
fn reader_says(tour: &Tour, text: &str) -> bool {
    let reader = tour.shell.model().reader.widget().clone();
    find_all_descendants_by_type::<gtk::Label>(&reader)
        .iter()
        .any(|label| label.is_mapped() && label.text() == text)
}

#[gtk::test]
fn another_device_changes_the_same_things_and_nothing_goes_back_to_it() {
    let tour = Tour::connected();
    tour.told();
    let (river, coast, lighthouse, tide) = (
        remote(&tour, RIVER),
        remote(&tour, COAST),
        remote(&tour, LIGHTHOUSE),
        remote(&tour, TIDE),
    );
    tour.select(TIDE);

    // On the phone: a favorite, an archived article, a deleted one, a place
    // further on in the article that is open here, and a new article.
    let further = Progress {
        percentage: 0.8,
        timestamp: tour.world.fake.now(),
    };
    tour.world.fake.advance(Duration::from_secs(5));
    let new = tour
        .world
        .fake
        .add_bookmark(NewBookmark::url("https://marsh.example.org/dispatch").title(MARSH));
    tour.world.fake.set_parse(new, parse_of(MARSH, 40));
    tour.on_another_device(async |phone| {
        phone.like_bookmark(BookmarkId(river)).await.expect("liked");
        phone
            .move_bookmark(BookmarkId(coast), MoveTarget::Archive)
            .await
            .expect("archived");
        phone
            .delete_bookmark(BookmarkId(lighthouse))
            .await
            .expect("deleted");
        let request = UpdateRequest {
            progress: Some(further),
            ..UpdateRequest::default()
        };
        phone
            .update_bookmark(BookmarkId(tide), &request)
            .await
            .expect("a place");
    });
    assert_eq!(
        tour.told(),
        Vec::<String>::new(),
        "the phone leaves no trace here"
    );
    tour.sync_now();

    assert_eq!(tour.titles(), shelf(&[MARSH, TIDE, RIVER]), "on screen");
    tour.eventually(
        "on screen",
        Tour::counts_on_screen,
        counts("3", "2", "2", "1"),
    );
    assert_eq!(
        tour.shelves(),
        Shelves {
            inbox: shelf(&[MARSH, TIDE, RIVER]),
            favorites: shelf(&[COAST, RIVER]),
            archive: shelf(&[LICHENS, COAST]),
            work: shelf(&[BREAD]),
        },
        "in the library"
    );
    // The page that is open moved by itself to where the phone had read to.
    tour.wait("the page to move", |it| {
        it.shell
            .model()
            .reader
            .model()
            .place()
            .is_some_and(|place| near(place, 0.8))
    });
    assert!(
        !reader_says(&tour, "You read further on another device."),
        "no band: the page moved"
    );
    // What the server was told: the pull and the text of the new article, and
    // not one change: nothing goes back to the device that made them.
    let told = tour.told();
    assert_eq!(told[..3], the_pull(), "the server: one pull: {told:?}");
    assert_eq!(
        told[3..],
        [format!("parse {}", new.0)],
        "the server: the new text, once: {told:?}"
    );
}

#[gtk::test]
fn two_devices_that_change_the_same_article_end_with_the_same_article() {
    let tour = Tour::connected();
    tour.told();
    let tide = remote(&tour, TIDE);
    tour.select(TIDE);

    // Here, with no network: a favorite and a move to Work. On the phone, at
    // the same time: the Archive, and a tag.
    tour.network(false);
    press(Key::l, NONE);
    tour.wait("a favorite", |it| it.core.status().waiting == 1);
    tour.move_to_folder("Work");
    tour.wait("two changes wait", |it| it.core.status().waiting == 2);
    tour.on_another_device(async |phone| {
        phone
            .move_bookmark(BookmarkId(tide), MoveTarget::Archive)
            .await
            .expect("archived");
        let request = lectern_core::instapaper::types::TagsRequest {
            add_tags: vec![lectern_core::instapaper::types::TagRef::Name(
                "sea".to_owned(),
            )],
            remove_tags: Vec::new(),
        };
        phone
            .tag_bookmark(BookmarkId(tide), &request)
            .await
            .expect("a tag");
    });
    assert_eq!(
        tour.told(),
        Vec::<String>::new(),
        "offline: the server was told nothing"
    );
    tour.network(true);
    tour.wait("the changes to go", |it| {
        it.core.status().waiting == 0 && it.idle()
    });
    settle();

    let told = tour.told();
    assert_eq!(
        told,
        sent(&[
            &format!("like {tide}"),
            &format!("folder {tide} {}", work_id(&tour))
        ]),
        "the server: each change once, then the pull"
    );
    let (library, server) = tour.stands(TIDE);
    assert_eq!(library, server, "the library and the server agree");
    assert_eq!(
        library, "Work, liked true, tags [\"nature\", \"sea\"]",
        "both devices' changes are in it"
    );
    assert_eq!(
        tour.titles(),
        shelf(&[LIGHTHOUSE, COAST, RIVER]),
        "on screen"
    );
    tour.eventually(
        "on screen",
        Tour::counts_on_screen,
        shelf(&[
            "Inbox",
            "3",
            "Favorites",
            "2",
            "Archive",
            "1",
            "Work",
            "2",
            "nature",
            "1",
            "sea",
            "1",
        ]),
    );
}

/// The id of the folder Work.
fn work_id(tour: &Tour) -> i64 {
    now(tour.core.folders())
        .expect("folders")
        .into_iter()
        .find(|folder| folder.title == "Work")
        .expect("Work")
        .id
        .0
}

#[gtk::test]
fn a_page_that_the_person_touched_is_not_moved_by_the_other_device_and_a_band_offers_the_place() {
    let tour = Tour::connected();
    tour.told();
    let tide = remote(&tour, TIDE);
    tour.select(TIDE);
    tour.touch_the_page();
    tour.read_to(0.3);
    tour.wait("the place to be kept", |it| {
        it.place_of(it.id(TIDE))
            .is_some_and(|place| near(place, 0.3))
    });
    tour.sync_now();
    tour.told();
    tour.world.fake.advance(Duration::from_secs(5));
    let further = Progress {
        percentage: 0.8,
        timestamp: tour.world.fake.now(),
    };
    tour.on_another_device(async |phone| {
        let request = UpdateRequest {
            progress: Some(further),
            ..UpdateRequest::default()
        };
        phone
            .update_bookmark(BookmarkId(tide), &request)
            .await
            .expect("a place");
    });
    tour.sync_now();
    tour.wait("the band", |it| {
        reader_says(it, "You read further on another device.")
    });

    // On screen: the page stayed where the person was, with the band. In the
    // library: the place of the phone. On the server: only the pull.
    let place = tour.shell.model().reader.model().place().expect("a place");
    assert!(near(place, 0.3), "the page stays: {place}");
    assert!(
        near(tour.place_of(tour.id(TIDE)).expect("a place"), 0.8),
        "in the library"
    );
    assert_eq!(tour.told(), the_pull(), "the server: only the pull");

    // Go There: the page goes to the place of the phone, and the band leaves.
    let reader = tour.shell.model().reader.widget().clone();
    let go = find_all_descendants_by_type::<gtk::Button>(&reader)
        .into_iter()
        .find(|button| button.label().as_deref() == Some("Go There"))
        .expect("Go There");
    go.emit_clicked();
    tour.wait("the page to go", |it| {
        it.shell
            .model()
            .reader
            .model()
            .place()
            .is_some_and(|place| near(place, 0.8))
    });
    tour.wait("the band to leave", |it| {
        !reader_says(it, "You read further on another device.")
    });
}

fn texts_on_page(tour: &Tour) -> Vec<String> {
    let reader = tour.shell.model().reader.widget().clone();
    find_all_descendants_by_type::<gtk::Label>(&reader)
        .into_iter()
        .filter(WidgetExt::is_mapped)
        .map(|l| l.text().to_string())
        .filter(|t| !t.starts_with("Paragraph"))
        .collect()
}

#[gtk::test]
fn the_text_and_the_title_of_the_article_that_is_open_follow_the_sync_and_keep_the_place() {
    let tour = Tour::connected();
    tour.told();

    // Open offline an article whose text was never downloaded: the page says
    // so. The network comes back, and the text arrives on the open page by
    // itself, from one request.
    let lichens = tour.id(LICHENS);
    tour.network(false);
    tour.shell.send_input(Msg::GoTo {
        view: View::Archive,
        item: lichens,
    });
    tour.wait("the page", |it| it.open() == Some(lichens));
    tour.wait("the page to say it", |it| {
        texts_on_page(it).contains(&"Not Downloaded Yet".to_owned())
    });
    assert_eq!(
        tour.told(),
        Vec::<String>::new(),
        "offline: the server heard nothing"
    );
    tour.network(true);
    tour.wait("the text on the page", Tour::drawn);
    assert!(
        !texts_on_page(&tour).contains(&"Not Downloaded Yet".to_owned()),
        "online: on screen"
    );
    assert!(
        matches!(
            tour.row(lichens).expect("there").text,
            TextState::Ready { .. }
        ),
        "online: in the library"
    );
    tour.wait("the cycle to end", Tour::idle);
    let told = tour.told();
    assert_eq!(
        told.iter()
            .filter(|call| call.starts_with("parse "))
            .count(),
        1,
        "online: the text was asked for once: {told:?}"
    );
    assert_eq!(changes(&told), Vec::<&String>::new(), "online: no change");

    // The person reads on, and the phone renames the article: the title
    // changes on the page and in the list, and the place is not lost.
    tour.read_to(0.5);
    tour.wait("the place to be kept", |it| {
        it.place_of(lichens).is_some_and(|place| near(place, 0.5))
    });
    tour.sync_now();
    tour.told();
    let bookmark = remote(&tour, LICHENS);
    tour.on_another_device(async |phone| {
        let request = UpdateRequest {
            title: Some("A field guide to lichens, second edition".to_owned()),
            ..UpdateRequest::default()
        };
        phone
            .update_bookmark(BookmarkId(bookmark), &request)
            .await
            .expect("a title");
    });
    tour.sync_now();
    tour.wait("the new title on the page", |it| {
        texts_on_page(it).contains(&"A field guide to lichens, second edition".to_owned())
    });
    assert_eq!(
        tour.row(lichens).expect("there").item.title.as_deref(),
        Some("A field guide to lichens, second edition"),
        "in the library"
    );
    let place = tour.shell.model().reader.model().place().expect("a place");
    assert!(near(place, 0.5), "the place is not lost: {place}");
    assert_eq!(tour.told(), the_pull(), "the server: only the pull");
}

#[gtk::test]
fn closing_with_changes_that_wait_and_opening_again_leaves_everything_where_it_was_and_sends_each_once(
) {
    let tour = Tour::connected();
    tour.told();
    let (tide, river, lighthouse) = (tour.id(TIDE), tour.id(RIVER), tour.id(LIGHTHOUSE));
    let (river_bookmark, lighthouse_bookmark) = (remote(&tour, RIVER), remote(&tour, LIGHTHOUSE));

    // Read the tide down to 60%, with the network gone, then favorite one
    // article, delete another, and go to the Archive: the app is closed there.
    tour.network(false);
    tour.select(TIDE);
    tour.read_to(0.6);
    tour.select(RIVER);
    press(Key::l, NONE);
    tour.wait("a favorite", |it| {
        it.row(river).is_ok_and(|row| row.item.liked)
    });
    tour.select(LIGHTHOUSE);
    tour.key_toast(Key::Delete, NONE, "Article deleted");
    tour.shell
        .model()
        .sections
        .emit(sections::Input::Select(View::Archive));
    tour.wait("the Archive", |it| it.titles() == shelf(&[LICHENS]));
    tour.wait("the place to be kept", |it| {
        it.place_of(tide).is_some_and(|place| near(place, 0.6))
    });
    assert_eq!(
        tour.told(),
        Vec::<String>::new(),
        "before the close: the server heard nothing"
    );

    // The app closes, and nobody undid the deletion.
    let tour = tour.close_and_open();

    // Where it was: the Archive on screen, the library whole, the place kept.
    assert_eq!(
        tour.shell.model().view,
        View::Archive,
        "after the open: on screen"
    );
    tour.wait("the Archive again", |it| it.titles() == shelf(&[LICHENS]));
    assert_eq!(
        tour.shelves(),
        Shelves {
            inbox: shelf(&[TIDE, COAST, RIVER]),
            favorites: shelf(&[COAST, RIVER]),
            archive: shelf(&[LICHENS]),
            work: shelf(&[BREAD]),
        },
        "after the open: in the library"
    );
    assert!(
        tour.row(lighthouse).is_err(),
        "after the open: the deletion stays"
    );
    assert!(
        near(tour.place_of(tide).expect("a place"), 0.6),
        "after the open: the place"
    );
    assert_eq!(
        tour.told(),
        Vec::<String>::new(),
        "after the open, offline: nothing yet"
    );

    // The network is there, the ten seconds of the deletion are over: each
    // change goes once.
    tour.world.fake.advance(Duration::from_secs(11));
    tour.network(true);
    tour.wait("the changes to go", |it| {
        it.core.status().waiting == 0 && it.idle()
    });
    settle();
    let told = tour.told();
    let mut sent: Vec<_> = changes(&told).into_iter().cloned().collect();
    sent.sort();
    let mut wanted = vec![
        format!("like {river_bookmark}"),
        format!("delete {lighthouse_bookmark}"),
        format!("progress {} 60%", remote(&tour, TIDE)),
    ];
    wanted.sort();
    assert_eq!(
        sent, wanted,
        "after the open: the server, each once: {told:?}"
    );
}

/// The alert that is open over the window, if one is.
fn the_alert() -> Option<adw::AlertDialog> {
    gtk::Window::list_toplevels()
        .into_iter()
        .flat_map(|window| find_all_descendants_by_type::<adw::AlertDialog>(&window))
        .next()
}

const OTHER: &str = "A different account's article";

#[gtk::test]
fn the_account_changes_and_the_old_one_is_left_as_it_was_on_the_server() {
    use lectern_core::instapaper::types::{User, UserId};
    use lectern_core::secrets::Secret;

    let tour = Tour::connected();
    tour.told();
    let second = tour.world.fake.add_account(
        User {
            id: UserId(2),
            username: "second@example.com".to_owned(),
            premium: false,
        },
        Secret::new(OTHER_TOKEN),
    );
    let other =
        second.add_bookmark(NewBookmark::url("https://second.example.org/one").title(OTHER));
    second.set_parse(other, parse_of(OTHER, 40));
    let before = tour.world.fake.bookmarks().len();

    // Disconnect: the articles stay, as local copies, and the toast offers Undo.
    tour.shell.send_input(Msg::Action(Id::Preferences));
    let dialog = tour.shell.model().preferences.widget().clone();
    tour.wait("the dialog", |_| dialog.is_mapped());
    let row = |title: &str| {
        find_all_descendants_by_type::<adw::ButtonRow>(&dialog)
            .into_iter()
            .find(|row| row.title() == title)
            .unwrap_or_else(|| panic!("no {title:?}"))
    };
    row("Disconnect").emit_by_name::<()>("activated", &[]);
    tour.wait("the toast", |it| {
        it.toast().as_deref() == Some("Instapaper disconnected")
    });
    assert_eq!(
        tour.status_lines(),
        ["Not connected to Instapaper", "To Read stays in Lectern"],
        "disconnect: on screen"
    );
    assert_eq!(
        tour.titles(),
        inbox_after_the_first_sync(),
        "disconnect: the articles stay"
    );
    assert_eq!(
        tour.shelves().inbox,
        inbox_after_the_first_sync(),
        "disconnect: in the library"
    );
    assert_eq!(
        changes(&tour.told()),
        Vec::<&String>::new(),
        "disconnect: the server was sent nothing new"
    );

    // The token of the other account: the app asks before it takes the first
    // account's articles away, and Remove and Connect does.
    let field: adw::PasswordEntryRow = find_descendant_by_type(&dialog).expect("the token field");
    field.set_text(OTHER_TOKEN);
    settle();
    row("Connect").emit_by_name::<()>("activated", &[]);
    tour.wait("the question", |_| the_alert().is_some());
    let alert = the_alert().expect("the question");
    assert_eq!(
        alert.heading().as_deref(),
        Some("Connect a Different Account?"),
        "asking: on screen"
    );
    assert!(
        alert.body().contains("The 6 articles from reader@example.com will be removed from Lectern. They stay on Instapaper."),
        "asking: on screen: {}",
        alert.body()
    );
    assert_eq!(
        tour.shelves().inbox,
        inbox_after_the_first_sync(),
        "asking: nothing was removed yet"
    );
    alert.emit_by_name::<()>("response", &[&"replace"]);
    tour.wait("the new account", |it| {
        it.titles() == shelf(&[OTHER]) && it.synced()
    });
    tour.close_preferences();
    tour.wait("the cycle to end", Tour::idle);
    settle();

    assert_eq!(tour.titles(), shelf(&[OTHER]), "replaced: on screen");
    // The lists hear of a cycle at most twice a second, so the count may come
    // after the rows and the state of the sync.
    tour.eventually(
        "replaced: on screen",
        |it| it.counts_on_screen().into_iter().take(4).collect(),
        shelf(&["Inbox", "1", "Favorites", "Archive"]),
    );
    assert_eq!(
        tour.shelves(),
        Shelves {
            inbox: shelf(&[OTHER]),
            ..Shelves::default()
        },
        "replaced: in the library"
    );
    let told = tour.told();
    assert_eq!(
        told[..5],
        ["me", "me", "folders", "tags", "pull"],
        "replaced: the server: {told:?}"
    );
    assert_eq!(
        changes(&told),
        Vec::<&String>::new(),
        "replaced: only reads"
    );
    assert_eq!(
        tour.world.fake.bookmarks().len(),
        before,
        "the first account was not touched"
    );
    assert!(
        tour.world.fake.deleted_ids().is_empty(),
        "nothing was deleted over there"
    );
}

impl Tour {
    /// The switch "Sync To Read with Instapaper", in Preferences, put on or off.
    fn switch_sync(&self, on: bool) {
        self.shell.send_input(Msg::Action(Id::Preferences));
        let dialog = self.shell.model().preferences.widget().clone();
        self.wait("the dialog", |_| dialog.is_mapped());
        let switch: adw::SwitchRow = find_descendant_by_type(&dialog).expect("the switch");
        switch.set_active(on);
        self.wait("the core to follow", |it| {
            matches!(
                it.core.status().account,
                lectern_core::facade::state::Account::Connected { sync, .. } if sync == on
            )
        });
        if !on {
            self.close_preferences();
        }
    }
}

#[gtk::test]
fn with_the_switch_off_the_whole_day_leaves_nothing_on_the_server_not_even_after_closing_and_opening(
) {
    let tour = Tour::connected();
    tour.told();
    let (river, tide) = (tour.id(RIVER), tour.id(TIDE));

    tour.switch_sync(false);
    assert_eq!(
        tour.status_lines(),
        ["Not syncing with Instapaper", "To Read stays in Lectern"],
        "off: on screen"
    );
    tour.wait("the cycle to end", Tour::idle);
    let mark = tour.world.fake.calls().len();

    // The whole of the day, with the switch off.
    tour.select(RIVER);
    press(Key::l, NONE);
    tour.wait("a favorite", |it| {
        it.row(river).is_ok_and(|row| row.item.liked)
    });
    tour.key_toast(Key::a, NONE, "Article archived");
    tour.select(TIDE);
    tour.move_to_folder("Work");
    tour.wait("in the folder", |it| {
        it.row(tide).is_ok_and(|row| row.folder.is_some())
    });
    press(Key::f, CTRL);
    settle();
    Tour::type_text("lighthouse");
    tour.wait("the result", |it| it.titles() == shelf(&[LIGHTHOUSE]));
    press(Key::Escape, NONE);
    press(Key::Escape, NONE);
    press(Key::n, CTRL);
    crate::testing::display::run_for(Duration::from_millis(300));
    Tour::type_text("https://example.org/only-here");
    press(Key::Return, NONE);
    tour.wait("the toast", |it| {
        it.toast().as_deref() == Some("Article saved in Lectern")
    });
    tour.key_toast(Key::Delete, NONE, "Article deleted");
    tour.world.fake.advance(Duration::from_secs(60));

    // On screen and in the library the day is there; the server heard nothing.
    assert!(
        tour.row(river).expect("there").item.archived,
        "off: in the library"
    );
    assert!(
        tour.row(tide).expect("there").folder.is_some(),
        "off: in the library"
    );
    assert_eq!(
        tour.titles().len(),
        2,
        "off: on screen: {:?}",
        tour.titles()
    );
    assert_eq!(
        tour.world.fake.calls().len(),
        mark,
        "off: the server heard nothing: {:?}",
        tour.told()
    );

    // Close and open, with the network there: the same.
    let tour = tour.close_and_open();
    tour.network(true);
    settle();
    tour.world.fake.advance(Duration::from_secs(60));
    press(Key::r, CTRL);
    settle();
    assert_eq!(
        tour.world.fake.calls().len(),
        mark,
        "off, after the open: nothing: {:?}",
        tour.told()
    );
    assert!(
        tour.row(river).expect("there").item.archived,
        "off, after the open: in the library"
    );
}

#[gtk::test]
fn what_was_done_with_the_switch_off_goes_once_when_it_is_turned_on_and_the_local_article_stays() {
    let tour = Tour::connected();
    let (river, tide) = (tour.id(RIVER), tour.id(TIDE));
    let (river_bookmark, tide_bookmark) = (remote(&tour, RIVER), remote(&tour, TIDE));
    tour.switch_sync(false);
    tour.wait("the cycle to end", Tour::idle);
    tour.told();

    tour.select(RIVER);
    press(Key::l, NONE);
    tour.wait("a favorite", |it| {
        it.row(river).is_ok_and(|row| row.item.liked)
    });
    tour.key_toast(Key::a, NONE, "Article archived");
    tour.select(TIDE);
    tour.move_to_folder("Work");
    tour.wait("in the folder", |it| {
        it.row(tide).is_ok_and(|row| row.folder.is_some())
    });
    press(Key::n, CTRL);
    crate::testing::display::run_for(Duration::from_millis(300));
    Tour::type_text("https://example.org/only-here");
    press(Key::Return, NONE);
    tour.wait("the toast", |it| {
        it.toast().as_deref() == Some("Article saved in Lectern")
    });
    assert_eq!(
        tour.core.status().waiting,
        3,
        "off: what waits, in the library"
    );
    assert_eq!(
        tour.told(),
        Vec::<String>::new(),
        "off: the server heard nothing"
    );

    // On again: the question about the article that is only here. Keep it.
    tour.switch_sync(true);
    tour.wait("the question", |_| the_alert().is_some());
    let alert = the_alert().expect("the question");
    assert!(
        alert
            .body()
            .starts_with("1 article that you saved is only in Lectern."),
        "on: on screen: {}",
        alert.body()
    );
    alert.emit_by_name::<()>("response", &[&"keep"]);
    tour.close_preferences();
    tour.wait("the changes to go", |it| {
        it.core.status().waiting == 0 && it.idle()
    });
    let told = tour.told();
    let mut sent: Vec<_> = changes(&told).into_iter().cloned().collect();
    sent.sort();
    let work = work_id(&tour);
    let mut wanted = vec![
        format!("like {river_bookmark}"),
        format!("archive {river_bookmark}"),
        format!("folder {tide_bookmark} {work}"),
    ];
    wanted.sort();
    assert_eq!(
        sent, wanted,
        "on: the server, each once, and not the local article: {told:?}"
    );
    assert!(
        tour.titles()
            .iter()
            .any(|title| title == "example.org/only-here"),
        "on: the local article is still on screen"
    );
}

// --- Trying to break it ---------------------------------------------------------

#[gtk::test]
fn acting_while_the_pull_is_on_its_way_keeps_the_action_on_screen_and_sends_it_once() {
    let tour = Tour::connected();
    tour.told();
    let (river, tide) = (tour.id(RIVER), tour.id(TIDE));
    let (river_bookmark, tide_bookmark) = (remote(&tour, RIVER), remote(&tour, TIDE));

    // The pull is on its way: the server answered, the app has not heard.
    let mut held = tour.world.fake.hold_next(Endpoint::SyncBookmarks);
    press(Key::r, CTRL);
    tour.world.runtime.block_on(async { held.arrived().await });
    tour.wait("the cycle to run", |it| !it.idle());
    assert_eq!(
        tour.status_lines()[0],
        "Syncing with Instapaper…",
        "while it runs: on screen"
    );

    // The person archives one article and favorites another in the meantime.
    tour.select(RIVER);
    tour.key_toast(Key::a, NONE, "Article archived");
    tour.select(TIDE);
    press(Key::l, NONE);
    tour.wait("a favorite", |it| {
        it.row(tide).is_ok_and(|row| row.item.liked)
    });
    assert!(
        tour.row(river).expect("there").item.archived,
        "while it runs: in the library"
    );

    // The old answer arrives: it does not undo what the person did.
    held.release();
    tour.wait("the cycle to end", Tour::idle);
    tour.wait("the changes to go", |it| it.core.status().waiting == 0);
    tour.wait("the cycle to end", Tour::idle);
    settle();
    assert!(
        tour.row(river).expect("there").item.archived,
        "after: in the library"
    );
    assert!(
        tour.row(tide).expect("there").item.liked,
        "after: in the library"
    );
    assert_eq!(
        tour.shelves().inbox,
        shelf(&[LIGHTHOUSE, TIDE, COAST]),
        "after: in the library"
    );
    assert_eq!(
        tour.titles(),
        shelf(&[LIGHTHOUSE, TIDE, COAST]),
        "after: on screen"
    );
    assert_eq!(
        tour.status_lines()[0],
        "Synced with Instapaper",
        "after: on screen"
    );
    let told = tour.told();
    let mut sent: Vec<_> = changes(&told).into_iter().cloned().collect();
    sent.sort();
    let mut wanted = vec![
        format!("archive {river_bookmark}"),
        format!("like {tide_bookmark}"),
    ];
    wanted.sort();
    assert_eq!(sent, wanted, "after: the server, each once: {told:?}");
    assert_eq!(
        (tour.stands(RIVER).0, tour.stands(RIVER).1),
        (
            "archive, liked false, tags []".to_owned(),
            "archive, liked false, tags []".to_owned()
        ),
        "after: both sides agree"
    );
}

#[gtk::test]
fn the_sync_takes_away_the_article_that_is_open_and_the_next_key_does_not_act_on_a_ghost() {
    let tour = Tour::connected();
    tour.told();
    let tide = tour.id(TIDE);
    let tide_bookmark = remote(&tour, TIDE);
    tour.select(TIDE);

    tour.on_another_device(async |phone| {
        phone
            .delete_bookmark(BookmarkId(tide_bookmark))
            .await
            .expect("deleted");
    });
    tour.sync_now();
    tour.wait("the article to leave", |it| it.row(tide).is_err());
    settle();

    // On screen: the page holds another article, one that is in the list, and
    // not the one that is gone. In the library: it is gone. On the server: the
    // pull, and nothing sent.
    let open = tour.open().expect("another article is open");
    assert_ne!(open, tide, "on screen: not the ghost");
    assert_eq!(
        tour.shell.model().reader.model().shown(),
        Some(open),
        "on screen: the page too"
    );
    assert!(tour.row(open).is_ok(), "on screen: it is a real article");
    assert_eq!(
        tour.titles(),
        shelf(&[LIGHTHOUSE, COAST, RIVER]),
        "on screen"
    );
    assert_eq!(tour.told(), the_pull(), "the server: only the pull");

    // The next key acts on what is on the page, and not on the one that left.
    press(Key::a, NONE);
    tour.wait("the other article archived", |it| {
        it.row(open).is_ok_and(|row| row.item.archived)
    });
    assert!(tour.row(tide).is_err(), "the ghost did not come back");
}

#[gtk::test]
fn a_change_for_an_article_that_the_other_device_deleted_is_refused_once_and_the_library_follows() {
    let tour = Tour::connected();
    tour.told();
    let tide = tour.id(TIDE);
    let tide_bookmark = remote(&tour, TIDE);
    tour.select(TIDE);
    tour.network(false);
    tour.key_toast(Key::a, NONE, "Article archived");
    tour.on_another_device(async |phone| {
        phone
            .delete_bookmark(BookmarkId(tide_bookmark))
            .await
            .expect("deleted");
    });
    tour.network(true);
    tour.wait("the cycle", |it| it.core.status().waiting == 0 && it.idle());
    crate::testing::display::run_for(Duration::from_millis(800));
    assert!(tour.row(tide).is_err(), "in the library: it is gone");
    assert_eq!(
        tour.titles(),
        shelf(&[LIGHTHOUSE, COAST, RIVER]),
        "on screen"
    );
    assert_eq!(
        tour.titles_of(View::Archive),
        shelf(&[LICHENS]),
        "in the library"
    );
    assert_eq!(
        tour.told(),
        sent(&[&format!("archive {tide_bookmark}")]),
        "the server: the refused change once, not again"
    );
    assert_eq!(tour.core.status().waiting, 0, "nothing waits for ever");
}

#[gtk::test]
fn a_token_that_stops_in_the_middle_of_a_sync_is_said_once_nothing_is_lost_and_nothing_is_sent_twice(
) {
    use lectern_core::secrets::Secret;
    let tour = Tour::connected();
    tour.told();
    let river = tour.id(RIVER);
    let river_bookmark = remote(&tour, RIVER);
    tour.select(RIVER);
    tour.key_toast(Key::a, NONE, "Article archived");

    // The change goes, and then the server stops accepting the token.
    tour.world
        .fake
        .before_next(Endpoint::SyncBookmarks, |server| {
            server.revoke_token(&Secret::new(FakeInstapaper::TOKEN));
        });
    press(Key::r, CTRL);
    tour.wait("the token to be refused", |it| {
        it.status_lines().first().map(String::as_str) == Some("Instapaper needs a new token")
    });
    tour.wait("the cycle to end", Tour::idle);
    assert_eq!(
        tour.status_lines(),
        ["Instapaper needs a new token", "Nothing waits to be sent"],
        "on screen"
    );
    assert!(
        tour.row(river).expect("there").item.archived,
        "in the library"
    );
    let told = tour.told();
    assert_eq!(
        told.iter()
            .filter(|call| *call == &format!("archive {river_bookmark}"))
            .count(),
        1,
        "the server: the change once: {told:?}"
    );

    // Asking again does not knock on a door that was closed.
    press(Key::r, CTRL);
    crate::testing::display::run_for(Duration::from_millis(800));
    assert_eq!(
        tour.told(),
        Vec::<String>::new(),
        "asking again: the server heard nothing"
    );

    // A new token in Preferences: connected again, and nothing goes twice.
    tour.world
        .fake
        .accept_token(Secret::new("a-new-fake-token-0123456789"));
    tour.connect("a-new-fake-token-0123456789");
    tour.wait("synced again", |it| it.synced() && it.idle());
    tour.close_preferences();
    let told = tour.told();
    assert_eq!(told[..1], ["me"], "reconnected: the server: {told:?}");
    assert_eq!(
        changes(&told),
        Vec::<&String>::new(),
        "reconnected: no change again: {told:?}"
    );
    assert!(
        tour.row(river).expect("there").item.archived,
        "reconnected: in the library"
    );
}

#[gtk::test]
fn a_server_that_fails_with_500_and_then_says_429_is_asked_once_each_time_and_loses_nothing() {
    use lectern_core::instapaper::ApiError;
    let tour = Tour::connected();
    tour.told();
    let river = tour.id(RIVER);
    let river_bookmark = remote(&tour, RIVER);
    tour.select(RIVER);
    tour.key_toast(Key::a, NONE, "Article archived");

    // 500 on the change: it stays in the library and in the queue, the server
    // is asked once, and the pull goes on.
    tour.world.fake.fail_next_on(
        Endpoint::MoveBookmark,
        ApiError::Server {
            status: 500,
            retry_after: None,
        },
    );
    tour.sync_now();
    assert_eq!(
        tour.told(),
        sent(&[&format!("archive {river_bookmark}")]),
        "500: the server, once"
    );
    assert!(
        tour.row(river).expect("there").item.archived,
        "500: in the library"
    );
    assert_eq!(tour.core.status().waiting, 1, "500: the change waits");
    assert_eq!(
        tour.titles(),
        shelf(&[LIGHTHOUSE, TIDE, COAST]),
        "500: on screen"
    );

    // 429 on the pull, which asks to wait two minutes: the toast says it, and
    // the next ask, inside the two minutes, does not reach the server.
    tour.world.fake.fail_next_on(
        Endpoint::SyncBookmarks,
        ApiError::RateLimited {
            retry_after: Some(Duration::from_secs(120)),
        },
    );
    tour.sync_now_asked();
    assert_eq!(
        tour.toast().as_deref(),
        Some("Instapaper asked Lectern to slow down. Try again in a few minutes."),
        "429: on screen"
    );
    let told = tour.told();
    assert_eq!(
        told.iter().filter(|call| *call == "pull").count(),
        1,
        "429: one pull: {told:?}"
    );
    press(Key::r, CTRL);
    crate::testing::display::run_for(Duration::from_millis(800));
    assert_eq!(
        tour.told(),
        Vec::<String>::new(),
        "429: asked again inside the wait, the server heard nothing"
    );

    // The wait is over: the change goes, once, and the pull works.
    tour.world.fake.advance(Duration::from_secs(180));
    tour.sync_now();
    let told = tour.told();
    assert_eq!(
        told.iter()
            .filter(|call| *call == &format!("archive {river_bookmark}"))
            .count(),
        1,
        "after the wait: the change goes once: {told:?}"
    );
    assert_eq!(
        tour.core.status().waiting,
        0,
        "after the wait: nothing waits"
    );
    assert_eq!(
        tour.stands(RIVER).0,
        tour.stands(RIVER).1,
        "after the wait: both sides agree"
    );
}

#[gtk::test]
fn closing_in_the_middle_of_a_sync_ends_in_time_and_opening_again_sends_nothing_twice() {
    let tour = Tour::connected();
    tour.told();
    let river = tour.id(RIVER);
    let river_bookmark = remote(&tour, RIVER);
    tour.select(RIVER);
    tour.key_toast(Key::a, NONE, "Article archived");

    // The change went, and the pull is on its way when the person closes.
    let mut held = tour.world.fake.hold_next(Endpoint::SyncBookmarks);
    press(Key::r, CTRL);
    tour.world.runtime.block_on(async { held.arrived().await });
    assert_eq!(
        tour.told(),
        ["archive {}", "folders", "tags", "pull"]
            .map(|call| call.replace("{}", &river_bookmark.to_string())),
        "before the close: the server"
    );
    let closing = std::time::Instant::now();
    let tour = tour.close_and_open();
    let took = closing.elapsed();
    drop(held);
    eprintln!("close and open took {took:?}");
    assert!(
        took < Duration::from_secs(5),
        "the app ends in time: {took:?}"
    );

    // Opened again, online: the pull comes, and the change is not sent again.
    tour.network(true);
    tour.wait("a pull", |it| it.synced() && it.idle());
    settle();
    let told = tour.told();
    assert_eq!(
        changes(&told),
        Vec::<&String>::new(),
        "after the open: nothing sent again: {told:?}"
    );
    assert!(
        tour.row(river).expect("there").item.archived,
        "after the open: in the library"
    );
    assert_eq!(
        tour.shelves().inbox,
        shelf(&[LIGHTHOUSE, TIDE, COAST]),
        "after the open: in the library"
    );
    assert_eq!(
        tour.titles().len(),
        3,
        "after the open: on screen: {:?}",
        tour.titles()
    );
}

#[gtk::test]
fn a_network_that_goes_and_comes_back_three_times_in_the_middle_of_a_sync_ends_in_one_clean_state()
{
    let tour = Tour::connected();
    tour.told();
    let river = tour.id(RIVER);
    let river_bookmark = remote(&tour, RIVER);
    tour.select(RIVER);
    tour.key_toast(Key::a, NONE, "Article archived");

    let mut held = tour.world.fake.hold_next(Endpoint::SyncBookmarks);
    press(Key::r, CTRL);
    tour.world.runtime.block_on(async { held.arrived().await });
    for _ in 0..3 {
        tour.network(false);
        tour.network(true);
    }
    held.release();
    tour.wait("the cycle to end", |it| {
        it.idle() && it.core.status().waiting == 0
    });
    tour.wait("synced", Tour::synced);
    // What the screen says follows what the core says, a moment after: it is
    // waited for, and a screen that stays on Syncing is the one that never
    // gets there.
    tour.wait("the screen to say it synced", |it| {
        it.status_lines()[0] == "Synced with Instapaper"
    });
    settle();

    assert_eq!(
        tour.status_lines()[0],
        "Synced with Instapaper",
        "on screen: not stuck on Syncing"
    );
    assert!(
        tour.row(river).expect("there").item.archived,
        "in the library"
    );
    let told = tour.told();
    assert_eq!(
        told.iter()
            .filter(|call| *call == &format!("archive {river_bookmark}"))
            .count(),
        1,
        "the server: the change once: {told:?}"
    );
    assert_eq!(
        told.iter()
            .filter(|call| call.starts_with("archive "))
            .count(),
        1,
        "{told:?}"
    );
}

mod orders;
mod sizes;
