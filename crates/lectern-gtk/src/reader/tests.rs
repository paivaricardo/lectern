// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tests of the page of the article: its header, the head of the article,
//! the states with no text, the opening that waits, the progress that is
//! written and the place that comes back, and what another device does.
//!
//! The pure rules have tests of their own, with no display, in `place`,
//! `phone` and `line`. These are the glue: what the widgets show and what the
//! core is told. The whole path (open, read, close, open again) is proved
//! against the real core, on a library in memory.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use lectern_core::facade::events::Articles;
use lectern_core::facade::input::Document;
use lectern_core::facade::state::Status;
use lectern_core::library::types::ContentSource;
use relm4::gtk::{self, gio};

use super::*;
use crate::contract::Notice;
use crate::testing::display::{run_for, start_application, wait_for_frames, wait_until};
use crate::testing::fixture::{sample, Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::{
    find_all_descendants_by_type, find_descendant_by_css_class,
};
use crate::testing::ComponentTester;
use crate::webview::testing::{Asked, Front};
use crate::webview::view::Init as ViewInit;

// --- The bench ----------------------------------------------------------------

/// A text of many paragraphs, which scrolls in any window of the tests.
pub(super) fn long_markdown() -> String {
    (0..160)
        .map(|n| format!("Paragraph {n}. {}", "Some words of the text. ".repeat(12)))
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[expect(
    clippy::unnecessary_box_returns,
    reason = "the text goes in a box in `ArticleText::Ready`, and the tests give it that way"
)]
pub(super) fn text_of(markdown: &str, words: Option<u32>) -> Box<Text> {
    Box::new(Text {
        markdown: markdown.to_owned(),
        plain_text: String::new(),
        words,
        paywalled: false,
        direction: None,
        language: None,
        images: Vec::new(),
        source: ContentSource::Local,
        fetched_at: jiff::Timestamp::from_second(1).expect("a time"),
    })
}

pub(super) fn open_item(row: &Row) -> OpenItem {
    OpenItem {
        id: row.item.id,
        archived: row.item.archived,
        liked: row.item.liked,
    }
}

/// The reader in a window of its own, on a scripted door.
pub(super) struct Bench {
    pub(super) tester: ComponentTester<Reader>,
    pub(super) window: gtk::Window,
    pub(super) script: Arc<Script>,
    pub(super) notices: Notices,
    pub(super) fixture: Fixture,
    /// The articles that the page asked of the core.
    pub(super) asked: Asked,
}

impl Bench {
    /// The reader on the library of `fixture`, behind a script that answers a
    /// long text for every article (the way the window's own tests do).
    pub(super) fn new(fixture: Fixture) -> Self {
        let (core, script) = fixture.scripted();
        script
            .on
            .text
            .answer_with(|_| Ok(ArticleText::Ready(text_of(&long_markdown(), Some(2_380)))));
        Self::over(fixture, core, script)
    }

    /// The reader on the real core of `fixture`: the library in memory and the
    /// fake Instapaper, with nothing scripted.
    pub(super) fn over_real(fixture: Fixture) -> Self {
        // The reader asks the real core itself: a scripted door in front would
        // serve the rows of a world that was fixed when it was made, and the
        // article of the test is not in it. The script is there for the type.
        let (_, script) = fixture.scripted();
        let core = fixture.core();
        Self::over(fixture, core, script)
    }

    pub(super) fn over(
        fixture: Fixture,
        core: lectern_core::facade::AppCore,
        script: Arc<Script>,
    ) -> Self {
        let (view, asked) = Self::view_init(&core);
        Self::over_view(fixture, core, script, view, asked)
    }

    /// The same, with the view that the test made.
    pub(super) fn over_view(
        fixture: Fixture,
        core: lectern_core::facade::AppCore,
        script: Arc<Script>,
        view: ViewInit,
        asked: Asked,
    ) -> Self {
        start_application();
        let (toasts, notices) = Notices::collect();
        let view = Some(view);
        let tester = ComponentTester::<Reader>::launch(Init {
            area: Area::ToRead,
            services: Services { core, toasts },
            view,
        });
        let window = gtk::Window::builder()
            .default_width(760)
            .default_height(600)
            .build();
        window.set_child(Some(tester.widget()));
        window.present();
        let bench = Self {
            tester,
            window,
            script,
            notices,
            fixture,
            asked,
        };
        bench.settle();
        bench
    }

    /// The view of the tests: the door of the core as its resolver, and a filter
    /// folder of its own.
    pub(super) fn view_init(core: &lectern_core::facade::AppCore) -> (ViewInit, Asked) {
        static VIEWS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let folder = crate::testing::folder().join(format!(
            "filter-{}",
            VIEWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let asked = Asked::default();
        (
            ViewInit::new(Arc::new(Front::new(core, Arc::clone(&asked))), folder),
            asked,
        )
    }

    pub(super) fn settle(&self) {
        self.tester.process_events();
        wait_for_frames(&self.window, 2);
    }

    pub(super) fn open_nothing(&self) {
        self.tester.send_input(Input::Open(None));
        self.tester.process_events();
    }

    pub(super) fn open(&self, item: OpenItem) {
        self.tester.send_input(Input::Open(Some(item)));
        self.tester.process_events();
    }

    /// Runs until the page has said where it is: the article is open in it.
    pub(super) fn wait_for_the_article(&self) {
        wait_until("the article to be drawn", || {
            self.tester.process_events();
            matches!(self.tester.model().content, Content::Article(_))
                && self.tester.model().place().is_some()
        });
        wait_for_frames(&self.window, 2);
    }

    pub(super) fn wait_for(&self, what: &str, mut condition: impl FnMut(&Reader) -> bool) {
        wait_until(what, || {
            self.tester.process_events();
            condition(&self.tester.model())
        });
    }

    /// The name of the page of the states that is chosen; it shows when the
    /// stack does.
    pub(super) fn page(&self) -> String {
        find_descendant_by_css_class(self.tester.widget(), "reader-states")
            .expect("the page of the states")
            .widget_name()
            .to_string()
    }

    /// Whether the pages of the states are on screen (the article is not).
    pub(super) fn states_show(&self) -> bool {
        find_descendant_by_css_class(self.tester.widget(), "reader-states")
            .is_some_and(|stack| stack.is_visible())
    }

    pub(super) fn button(&self, label: &str) -> Option<gtk::Button> {
        find_all_descendants_by_type::<gtk::Button>(self.tester.widget())
            .into_iter()
            .find(|button| button.label().as_deref() == Some(label))
    }

    pub(super) fn texts(&self) -> Vec<String> {
        find_all_descendants_by_type::<gtk::Label>(self.tester.widget())
            .iter()
            .map(|label| label.text().to_string())
            .collect()
    }

    pub(super) fn header_title(&self) -> (String, String) {
        let title = find_all_descendants_by_type::<adw::WindowTitle>(self.tester.widget())
            .into_iter()
            .next()
            .expect("the title of the header");
        (title.title().to_string(), title.subtitle().to_string())
    }

    pub(super) fn outputs(&self) -> Vec<Output> {
        self.tester.process_events();
        let mut out = Vec::new();
        while let Some(output) = self.tester.try_recv_output() {
            out.push(output);
        }
        out
    }

    /// The core changed this article (the phone read, a tag was added).
    pub(super) fn changed(&self, item: ItemId) {
        self.tester
            .send_input(Input::Core(Event::Articles(Articles::Changed {
                items: vec![item],
            })));
        self.tester.process_events();
    }

    pub(super) fn banner(&self) -> gtk::Revealer {
        find_all_descendants_by_type::<gtk::Revealer>(self.tester.widget())
            .into_iter()
            .find(|revealer| {
                revealer
                    .child()
                    .is_some_and(|child| child.has_css_class("reader-banner"))
            })
            .expect("the band")
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

// --- The page with nothing open --------------------------------------------------

#[gtk::test]
fn when_the_list_is_empty_too_the_quiet_page_says_no_more() {
    let bench = Bench::new(Fixture::with_library());

    bench.tester.send_input(Input::ListEmpty(true));
    bench.settle();

    assert!(bench.texts().contains(&"No Article Open".to_owned()));
    assert!(!bench
        .texts()
        .contains(&"Choose an article from the list to start reading.".to_owned()));
}

// --- Opening ------------------------------------------------------------------

#[gtk::test]
fn the_answer_for_an_article_that_is_no_longer_open_is_dropped() {
    WAIT.set(Duration::from_millis(30));
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    let gate = bench.script.on.text.hold();

    bench.open(open_item(&first));
    bench.wait_for("the first to ask", |_| gate.arrived() == 1);
    bench.open(open_item(&second));
    bench.wait_for("the second to ask", |_| gate.arrived() == 2);
    // The second answers first, with a text of its own; the first comes late,
    // with another one, and must not take its place.
    assert!(gate.answer(ArticleText::Unavailable));
    assert!(gate.answer(ArticleText::Ready(text_of(&long_markdown(), None))));
    // The gate answers the oldest first: the first article's text is the
    // Unavailable one, which arrives for an article that is not open.
    run_for(Duration::from_millis(200));
    bench.settle();

    assert_eq!(bench.header_title().0, sample::FAVORITE_ON_THE_WAY);
    assert!(matches!(bench.tester.model().content, Content::Article(_)));
    assert!(!bench.states_show());
}

#[gtk::test]
fn an_archived_article_that_is_not_here_says_so_and_is_no_error() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::NOT_DOWNLOADED);
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::NotDownloaded);

    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| {
        reader.content == Content::NotDownloaded
    });
    bench.settle();

    assert_eq!(bench.page(), "not-downloaded");
    assert!(bench.texts().contains(&"Not Downloaded Yet".to_owned()));
    // The site stands where the time would, as the design draws it.
    assert_eq!(
        bench.header_title(),
        (
            sample::NOT_DOWNLOADED.to_owned(),
            "flights.example.org".to_owned()
        )
    );
    assert_eq!(bench.notices.all(), [], "it is not an error");
    // The page of the view that stopped has its own button, and it is hidden.
    for label in ["Download Again", "Try Again", "Open in Browser"] {
        assert!(
            bench.button(label).is_none_or(|button| !button.is_mapped()),
            "{label}: there is nothing to press, only to wait for"
        );
    }
}

#[gtk::test]
fn when_the_network_comes_back_the_text_is_asked_again_by_itself() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::NOT_DOWNLOADED);
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::NotDownloaded);
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| {
        reader.content == Content::NotDownloaded
    });
    let asked = bench.script.on.text.times();

    // Offline, and then online again.
    let mut status = Status::nothing();
    status.network = Network::Offline;
    bench
        .tester
        .send_input(Input::Core(Event::Status(status.clone())));
    status.network = Network::Online;
    bench.tester.send_input(Input::Core(Event::Status(status)));
    // The text that the script answers is not in the real library behind it, so
    // the page itself is not made here: the ask is what this proves.
    bench.wait_for("the text to be asked again", |_| {
        bench.script.on.text.times() == asked + 1
    });
}

#[gtk::test]
fn a_page_that_has_no_text_gives_the_way_to_the_original() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::NO_TEXT_TO_SHOW);
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::Unavailable);

    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| reader.content == Content::Unavailable);
    bench.settle();

    assert_eq!(bench.page(), "unavailable");
    let open = bench.button("Open in Browser").expect("the button");
    // The same action as More Actions: done in one place.
    assert_eq!(
        open.action_name().as_deref(),
        Some(Id::OpenInBrowser.detailed_name().as_str())
    );
}

#[gtk::test]
fn a_damaged_text_is_fetched_again_with_a_button_and_the_page_follows() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::Damaged);
    bench.script.on.download_again.answer(());
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| reader.content == Content::Damaged);
    bench.settle();
    assert_eq!(bench.page(), "damaged");

    bench
        .button("Download Again")
        .expect("the button")
        .emit_clicked();
    bench.wait_for_the_article();

    assert_eq!(bench.script.on.download_again.asked(), [row.item.id]);
    assert_eq!(bench.script.on.text.times(), 2, "and then the text again");
}

#[gtk::test]
fn a_download_that_fails_tells_why_in_a_toast_and_the_page_stays() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::Damaged);
    bench.script.on.download_again.fail(FacadeError::Offline);
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| reader.content == Content::Damaged);
    bench.settle();

    bench
        .button("Download Again")
        .expect("the button")
        .emit_clicked();
    bench.notices.wait_for(1);

    assert_eq!(
        bench.notices.all(),
        [Notice::plain(words::sentence(&FacadeError::Offline))]
    );
    bench.wait_for("the page", |reader| reader.content == Content::Damaged);
}

#[gtk::test]
fn a_text_that_could_not_be_read_says_why_in_the_words_of_the_core() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let error = FacadeError::Content(lectern_core::content::ContentError::NoArticle);
    bench.script.on.text.fail(error.clone());

    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| {
        matches!(reader.content, Content::Failed(_))
    });
    bench.settle();

    assert_eq!(bench.page(), "failed");
    assert!(bench.texts().contains(&words::sentence(&error)));
    // Try Again asks again, and this time it works.
    bench
        .button("Try Again")
        .expect("the button")
        .emit_clicked();
    bench.wait_for_the_article();
    assert_eq!(bench.script.on.text.times(), 2);
}

#[gtk::test]
fn an_article_deleted_elsewhere_sends_the_page_back_to_nothing_open() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    let _ = bench.outputs();

    bench
        .tester
        .send_input(Input::Core(Event::Articles(Articles::Removed {
            items: vec![row.item.id],
        })));
    bench.settle();

    assert_eq!(bench.tester.model().content, Content::Nothing);
    assert_eq!(bench.page(), "nothing");
    assert_eq!(bench.header_title(), ("Lectern".to_owned(), String::new()));
    assert!(bench
        .outputs()
        .iter()
        .any(|output| matches!(output, Output::Titled(title) if title.is_empty())));
}

// --- The head of the article ------------------------------------------------------

// --- The progress ---------------------------------------------------------------------

#[gtk::test]
fn the_head_alone_on_screen_is_the_start_of_the_text_and_says_nothing_until_the_person_moves() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    bench.tester.send_input(Input::Open(None));
    bench.settle();

    // Opening is not reading (reader.md, "Progress"): nothing was written.
    assert_eq!(bench.script.on.record_progress.times(), 0);
}

// --- What another device does -----------------------------------------------------

/// An article open at its start, with the person not yet having touched it.
fn opened() -> (Bench, Row) {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    (bench, row)
}

// --- A narrow window -------------------------------------------------------------

#[gtk::test]
fn when_narrow_the_item_actions_are_in_a_bar_at_the_bottom_and_more_actions_stays() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    let (actions, more) = {
        let model = bench.tester.model();
        (model.actions.widget().clone(), model.more.widget().clone())
    };
    let header_of = |widget: &gtk::Widget| {
        widget
            .ancestor(adw::HeaderBar::static_type())
            .expect("a header")
    };
    let wide_header = header_of(actions.upcast_ref());
    assert!(!wide_header.has_css_class("reader-bottom"));

    bench.tester.send_input(Input::Layout(Layout::Pages));
    bench.settle();

    let narrow_header = header_of(actions.upcast_ref());
    assert!(
        narrow_header.has_css_class("reader-bottom"),
        "at the bottom"
    );
    assert!(
        !header_of(more.upcast_ref()).has_css_class("reader-bottom"),
        "More Actions stays at the top"
    );
    let toolbar = bench.tester.widget().clone();
    assert!(toolbar.reveals_bottom_bars());

    bench.tester.send_input(Input::Layout(Layout::Split));
    bench.settle();
    assert!(!header_of(actions.upcast_ref()).has_css_class("reader-bottom"));
    assert!(!toolbar.reveals_bottom_bars());
}

#[gtk::test]
fn with_nothing_open_there_is_no_bottom_bar_even_when_narrow() {
    let bench = Bench::new(Fixture::with_library());
    bench.tester.send_input(Input::Layout(Layout::Pages));
    bench.settle();

    assert!(!bench.tester.widget().reveals_bottom_bars());
}

#[gtk::test]
fn reading_settings_find_in_article_and_annotations_do_not_show() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();

    // The buttons of the stages that come later are not there, not even
    // insensitive: Stage 4 and Stage 6 add them.
    for icon in [
        "edit-find-symbolic",
        "sidebar-show-right-symbolic",
        "font-select-symbolic",
    ] {
        assert!(
            find_all_descendants_by_type::<gtk::Button>(bench.tester.widget())
                .iter()
                .all(|button| button.icon_name().as_deref() != Some(icon)),
            "{icon}"
        );
    }
}

// --- The whole path, on the real core ------------------------------------------------

pub(super) fn open_id(item: ItemId) -> OpenItem {
    OpenItem {
        id: item,
        archived: false,
        liked: false,
    }
}

fn stored(bench: &Bench, item: ItemId) -> Row {
    let core = bench.fixture.core();
    bench.fixture.run(core.item(item)).expect("the article")
}

// --- With the list beside it --------------------------------------------------------

// --- The keeper of the keyboard, on its own ------------------------------------------

// --- The pieces of the head, one by one ------------------------------------------------

// --- More of the opening ------------------------------------------------------------------

/// The icon of the button that has `action`, as the header shows it now.
fn icon_of(bench: &Bench, action: &str) -> Option<String> {
    find_all_descendants_by_type::<gtk::Button>(bench.tester.widget())
        .into_iter()
        .find(|button| button.action_name().as_deref() == Some(action))
        .and_then(|button| button.icon_name())
        .map(|name| name.to_string())
}

#[gtk::test]
fn an_update_changes_the_buttons_of_the_article_it_is_for_and_of_no_other() {
    let fixture = Fixture::with_library();
    let (row, other) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    let action = Id::Archive.detailed_name();
    let open_icon = Id::Archive.icon(false).map(str::to_owned);
    let archived_icon = Id::Archive.icon(true).map(str::to_owned);
    assert_ne!(open_icon, archived_icon);
    assert_eq!(icon_of(&bench, &action), open_icon);

    // Another article was archived: not this one's buttons.
    let mut elsewhere = open_item(&other);
    elsewhere.archived = true;
    bench.tester.send_input(Input::Update(elsewhere));
    bench.settle();
    assert_eq!(icon_of(&bench, &action), open_icon);
    assert_eq!(bench.tester.model().item, Some(open_item(&row)));

    // This one was.
    let mut here = open_item(&row);
    here.archived = true;
    bench.tester.send_input(Input::Update(here));
    bench.settle();
    assert_eq!(icon_of(&bench, &action), archived_icon);
}

#[gtk::test]
fn the_row_that_an_older_opening_asked_for_does_not_end_the_newer_one() {
    WAIT.set(Duration::from_secs(30));
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    let rows = bench.script.on.item.hold();

    // Each opening asks twice: the page, and the buttons (for the address).
    bench.open(open_item(&first));
    bench.wait_for("the first to ask", |_| rows.arrived() == 2);
    bench.open(open_item(&second));
    bench.wait_for("the second to ask", |_| rows.arrived() == 4);
    // The row of the first comes now, late, and the text of the second is here.
    assert!(rows.answer(first.clone()));
    assert!(rows.answer(first.clone()));
    run_for(Duration::from_millis(100));
    bench.tester.process_events();
    assert_eq!(bench.tester.model().content, Content::Nothing, "not yet");
    assert!(rows.answer(second.clone()));
    assert!(rows.answer(second.clone()));
    bench.wait_for_the_article();

    assert_eq!(bench.header_title().0, sample::FAVORITE_ON_THE_WAY);
}

#[gtk::test]
fn the_page_that_could_not_read_the_text_still_names_the_article() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.script.on.text.fail(FacadeError::Content(
        lectern_core::content::ContentError::NoArticle,
    ));

    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| {
        matches!(reader.content, Content::Failed(_))
    });
    bench.settle();

    assert_eq!(bench.header_title().0, sample::PLAIN);
}

// --- Found by the window ---------------------------------------------------------------------

#[gtk::test]
fn an_article_that_is_not_in_the_library_gets_the_quiet_page_and_no_error() {
    let bench = Bench::new(Fixture::with_library());
    let missing = OpenItem {
        id: ItemId(99_999),
        archived: false,
        liked: false,
    };
    // The door answers from its world: this one is not there.
    bench
        .script
        .on
        .item
        .fail(FacadeError::Library(LibraryError::NotFound));

    bench.open(missing);
    bench.wait_for("the answer", |reader| reader.opening.is_none());
    bench.settle();

    assert_eq!(bench.tester.model().content, Content::Nothing);
    assert_eq!(bench.page(), "nothing");
    assert_eq!(bench.notices.all(), []);
}

#[gtk::test]
fn what_happens_to_another_article_is_not_news_for_this_one() {
    let fixture = Fixture::with_library();
    let (row, other) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    let asked = bench.script.on.item.times();

    bench.changed(other.item.id);
    bench.settle();
    assert_eq!(
        bench.script.on.item.times(),
        asked,
        "no new ask for this one"
    );

    bench
        .tester
        .send_input(Input::Core(Event::Articles(Articles::Removed {
            items: vec![other.item.id],
        })));
    bench.settle();
    assert!(matches!(bench.tester.model().content, Content::Article(_)));
    assert_eq!(bench.tester.model().item, Some(open_item(&row)));
}

fn network(bench: &Bench, now: Network) {
    let mut status = Status::nothing();
    status.network = now;
    bench.tester.send_input(Input::Core(Event::Status(status)));
    bench.settle();
}

#[gtk::test]
fn the_network_coming_back_does_not_touch_an_article_that_is_on_screen() {
    let (bench, _row) = opened();
    network(&bench, Network::Offline);
    let asked = bench.script.on.text.times();

    network(&bench, Network::Online);

    assert_eq!(bench.script.on.text.times(), asked);
    assert!(matches!(bench.tester.model().content, Content::Article(_)));
}

#[gtk::test]
fn an_article_not_downloaded_asks_again_only_when_the_network_comes_back() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::NOT_DOWNLOADED);
    let bench = Bench::new(fixture);
    network(&bench, Network::Offline);
    bench.script.on.text.answer(ArticleText::NotDownloaded);
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| {
        reader.content == Content::NotDownloaded
    });
    bench.script.on.text.answer(ArticleText::NotDownloaded);
    let asked = bench.script.on.text.times();

    // Online is said again, and again: it was not away.
    network(&bench, Network::Online);
    bench.wait_for("the first of the two asks", |_| {
        bench.script.on.text.times() == asked + 1
    });
    bench.script.on.text.answer(ArticleText::NotDownloaded);
    bench.wait_for("the page", |reader| {
        reader.content == Content::NotDownloaded
    });
    network(&bench, Network::Online);
    run_for(Duration::from_millis(100));
    bench.tester.process_events();

    assert_eq!(
        bench.script.on.text.times(),
        asked + 1,
        "once, on the way back"
    );
}

#[gtk::test]
fn a_text_that_came_for_another_article_does_not_reopen_this_one() {
    let fixture = Fixture::with_library();
    let (row, other) = (
        fixture.row(sample::NOT_DOWNLOADED),
        fixture.row(sample::PLAIN),
    );
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::NotDownloaded);
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| {
        reader.content == Content::NotDownloaded
    });
    let asked = bench.script.on.text.times();

    bench.tester.send_input(Input::Core(Event::Downloaded {
        item: other.item.id,
        came: Came::Text,
    }));
    run_for(Duration::from_millis(100));
    bench.tester.process_events();
    assert_eq!(bench.script.on.text.times(), asked);

    // And the text of this one does.
    bench.tester.send_input(Input::Core(Event::Downloaded {
        item: row.item.id,
        came: Came::Text,
    }));
    bench.wait_for("the text to be asked again", |_| {
        bench.script.on.text.times() == asked + 1
    });
}

#[gtk::test]
fn the_row_of_a_change_is_not_asked_while_the_opening_has_one_coming() {
    WAIT.set(Duration::from_secs(30));
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let rows = bench.script.on.item.hold();

    bench.open(open_item(&row));
    // The page asks, and the buttons ask for the address.
    bench.wait_for("the ask", |_| rows.arrived() == 2);
    bench.changed(row.item.id);
    bench.settle();

    assert_eq!(rows.arrived(), 2, "the opening's row is as new as that");
}

#[gtk::test]
fn the_answer_of_an_older_refresh_does_not_replace_a_newer_one() {
    let (bench, row) = opened();
    let rows = bench.script.on.item.hold();
    bench.changed(row.item.id);
    bench.wait_for("the first refresh", |_| rows.arrived() == 1);
    bench.changed(row.item.id);
    bench.wait_for("the second refresh", |_| rows.arrived() == 2);

    // The older answers, with a title that the newer one will not have.
    let mut stale = row.clone();
    stale.item.title = Some("Stale title".to_owned());
    let _ = rows.answer(stale);
    run_for(Duration::from_millis(100));
    bench.tester.process_events();

    assert_eq!(bench.header_title().0, sample::PLAIN);
}

// --- What a change of the row does, and the keeper once more ------------------------------------

/// What the world says of the article now: a title, and whatever `change` does.
fn change_the_world(bench: &Bench, item: ItemId, change: impl FnOnce(&mut Row)) {
    let mut world = bench.script.world.lock().expect("a lock");
    change(
        world
            .iter_mut()
            .find(|row| row.item.id == item)
            .expect("the article"),
    );
}

#[gtk::test]
fn an_article_that_is_gone_from_the_library_when_its_row_is_asked_again_goes_from_the_page() {
    let (bench, row) = opened();
    bench
        .script
        .on
        .item
        .fail(FacadeError::Library(LibraryError::NotFound));

    bench.changed(row.item.id);
    bench.wait_for("the page to go", |reader| reader.item.is_none());

    assert_eq!(bench.tester.model().content, Content::Nothing);
}

#[gtk::test]
fn an_article_with_a_blank_title_is_called_by_its_address_in_the_header_too() {
    let (bench, row) = opened();
    let address = row.item.url.clone().expect("an address");
    let called = address.trim_start_matches("https://").to_owned();
    assert!(!called.is_empty() && !called.contains("://"), "{called}");
    change_the_world(&bench, row.item.id, |row| {
        row.item.title = Some("   ".to_owned());
    });
    bench.changed(row.item.id);
    bench.wait_for("the address", |_| bench.header_title().0 == called);
}

#[gtk::test]
fn download_again_says_that_it_downloads_while_it_waits() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::Damaged);
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| reader.content == Content::Damaged);
    bench.settle();
    let gate = bench.script.on.download_again.hold();

    bench
        .button("Download Again")
        .expect("the button")
        .emit_clicked();
    bench.wait_for("the wait", |_| gate.arrived() == 1);

    assert_eq!(bench.tester.model().content, Content::Downloading);
}

// --- The place and the name are of the article that is open --------------------------------

/// Two articles, with the first one open and its text on screen.
fn two() -> (Bench, Row, Row) {
    let fixture = Fixture::with_library();
    let first = fixture.row(sample::PLAIN);
    let second = fixture.row(sample::FAVORITE_ON_THE_WAY);
    let bench = Bench::new(fixture);
    bench.open(open_item(&first));
    bench.wait_for_the_article();
    (bench, first, second)
}

#[gtk::test]
fn the_page_that_waits_has_the_name_of_the_article_it_waits_for() {
    WAIT.set(Duration::from_millis(30));
    let fixture = Fixture::with_library();
    let first = fixture.row(sample::PLAIN);
    let second = fixture.row(sample::FAVORITE_ON_THE_WAY);
    let bench = Bench::new(fixture);
    let _gate = bench.script.on.text.hold();
    bench.open(open_item(&first));
    bench.wait_for("the first to wait", |_| {
        bench.header_title().0 == sample::PLAIN
    });

    bench.open(open_item(&second));
    bench.wait_for("the second to wait", |_| {
        bench.header_title().0 == sample::FAVORITE_ON_THE_WAY
    });

    assert_eq!(bench.tester.model().content, Content::Downloading);
}

// --- Every answer says which article it is about ------------------------------------

#[gtk::test]
fn a_late_failure_of_a_download_does_not_damage_the_page_that_is_open_by_now() {
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::Damaged);
    let gate = bench.script.on.download_again.hold();
    bench.open(open_item(&first));
    bench.wait_for("the page", |reader| reader.content == Content::Damaged);
    bench.settle();
    bench
        .button("Download Again")
        .expect("the button")
        .emit_clicked();
    bench.wait_for("the download", |_| gate.arrived() == 1);

    // The person goes to another article and comes back to this one, whose text
    // is there by now.
    bench
        .script
        .on
        .text
        .answer_with(|_| Ok(ArticleText::Ready(text_of(&long_markdown(), Some(2_380)))));
    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    bench.open(open_item(&first));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    bench.wait_for_the_article();

    assert!(gate.fail(FacadeError::Offline));
    run_for(Duration::from_millis(100));
    bench.settle();

    assert!(matches!(bench.tester.model().content, Content::Article(_)));
    assert_eq!(bench.notices.all(), [], "nobody waits for that answer");
}

#[gtk::test]
fn a_text_that_arrives_while_the_one_asked_for_is_on_its_way_is_asked_again() {
    WAIT.set(Duration::from_secs(30));
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let gate = bench.script.on.text.hold();
    bench.open(open_item(&row));
    bench.wait_for("the ask", |_| gate.arrived() == 1);

    bench.tester.send_input(Input::Core(Event::Downloaded {
        item: row.item.id,
        came: Came::Text,
    }));
    bench.wait_for("the second ask", |_| gate.arrived() == 2);
    // The first answer was true before the download, and is for the old ask.
    assert!(gate.answer(ArticleText::NotDownloaded));
    assert!(gate.answer(ArticleText::Ready(text_of(&long_markdown(), None))));
    bench.wait_for_the_article();

    assert!(matches!(bench.tester.model().content, Content::Article(_)));
}

// --- What the screen reader is told ----------------------------------------------------

/// From now on the announcement that is due is kept, and does not come by
/// itself: the test lets it come, when it has put the articles and the keyboard
/// where the rule is to be seen. A test that waited for the 250 ms of the
/// rule would pass or fail by the speed of the machine, and the second article
/// that it counts on to be gone may stay on screen longer than that.
fn hold_the_titles() {
    DUE.with_borrow_mut(|held| *held = Some(Vec::new()));
}

/// How many announcements are kept and not yet let come.
fn titles_due() -> usize {
    DUE.with_borrow(|held| held.as_ref().map_or(0, Vec::len))
}

/// Lets every announcement that is kept come, in the order in which they were
/// asked, as when their time is up together, and waits until the page has
/// heard all of them.
fn let_the_titles_come(page: &Bench) {
    let due = DUE.with_borrow_mut(|held| held.as_mut().map_or_default(std::mem::take));
    for announcement in due {
        announcement();
    }
    page.settle();
}

fn said_titles() -> Vec<String> {
    crate::status::announce::said()
        .into_iter()
        .map(|(words, _)| words)
        .collect()
}

#[gtk::test]
fn with_the_keyboard_in_the_header_the_title_is_not_said() {
    hold_the_titles();
    let (bench, _, second) = two();
    // The announcement of the first article, which opened with the keyboard in
    // its page, is not what the test is about.
    let_the_titles_come(&bench);
    let before = said_titles().len();
    // The keyboard is on a button of the header, outside the text.
    let button = find_all_descendants_by_type::<gtk::Button>(bench.tester.widget())
        .into_iter()
        .find(|button| button.is_sensitive() && button.is_mapped() && button.is_focusable())
        .expect("a button");
    assert!(button.grab_focus());

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    assert_eq!(
        titles_due(),
        0,
        "with the keyboard in the header nothing is due"
    );
    let_the_titles_come(&bench);

    assert_eq!(said_titles()[before..], Vec::<String>::new());
}

/// Puts the keyboard in the page of the article that is open.
fn keyboard_in_the_page(bench: &Bench) {
    bench.tester.model().view_handle().focus();
    wait_until("the keyboard in the page", || {
        bench.tester.process_events();
        gtk::prelude::GtkWindowExt::focus(&bench.window)
            .is_some_and(|focus| focus.is::<webkit6::WebView>())
    });
}

#[gtk::test]
fn j_and_k_in_the_article_say_the_title_of_the_new_one_once() {
    hold_the_titles();
    let (bench, _, second) = two();
    keyboard_in_the_page(&bench);
    let_the_titles_come(&bench);
    let before = said_titles().len();

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    assert!(titles_due() > 0, "a title is due");
    let_the_titles_come(&bench);

    assert_eq!(said_titles()[before..], [sample::FAVORITE_ON_THE_WAY]);
}

#[gtk::test]
fn an_article_that_passes_by_is_not_said() {
    hold_the_titles();
    let (bench, first, second) = two();
    keyboard_in_the_page(&bench);
    let_the_titles_come(&bench);
    let before = said_titles().len();

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    bench.open(open_item(&first));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    assert_eq!(titles_due(), 2, "the title of each is due");
    let_the_titles_come(&bench);

    assert_eq!(said_titles()[before..], [sample::PLAIN]);
}

/// The wait of the title is the rule that the other tests hold in their hand
/// (they let the title come by themselves, not by the clock), so these two see
/// it: what the page asks of the clock, and the clock itself.
#[gtk::test]
fn the_title_is_asked_to_wait_before_it_is_said() {
    hold_the_titles();
    let (bench, _, second) = two();
    keyboard_in_the_page(&bench);
    ANNOUNCED_AFTER.set(None);

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));

    assert_eq!(ANNOUNCED_AFTER.get(), Some(ANNOUNCE_AFTER), "asked to wait");
    assert!(
        ANNOUNCE_AFTER >= Duration::from_millis(300),
        "a title said at once would be said over the one that a person was reading: {ANNOUNCE_AFTER:?}"
    );
}

#[gtk::test]
fn the_title_is_said_when_its_time_is_up_and_not_before() {
    // Nothing is held: the clock of the page runs. A slow machine says it
    // later, and never earlier, so the test waits for the title and then looks
    // at how long it took.
    let (bench, _, second) = two();
    keyboard_in_the_page(&bench);
    let before = said_titles().len();

    let asked = std::time::Instant::now();
    bench.open(open_item(&second));
    wait_until("the title to be said", || {
        bench.tester.process_events();
        said_titles()[before..].contains(&sample::FAVORITE_ON_THE_WAY.to_owned())
    });

    assert!(
        asked.elapsed() >= ANNOUNCE_AFTER,
        "said after {:?}, before its time ({ANNOUNCE_AFTER:?})",
        asked.elapsed()
    );
}

// --- The end of a text --------------------------------------------------------------------

// --- More of the answers that come back, each for its own article ---------------------

#[gtk::test]
fn the_answer_of_a_download_for_another_article_changes_nothing() {
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::Damaged);
    let gate = bench.script.on.download_again.hold();
    bench.open(open_item(&first));
    bench.wait_for("the page", |reader| reader.content == Content::Damaged);
    bench.settle();
    bench
        .button("Download Again")
        .expect("the button")
        .emit_clicked();
    bench.wait_for("the download", |_| gate.arrived() == 1);

    bench
        .tester
        .send_input(Input::Redownloaded(second.item.id, Ok(())));
    run_for(Duration::from_millis(100));
    bench.settle();

    assert_eq!(bench.script.on.text.times(), 1, "no text was asked again");
    assert_eq!(bench.tester.model().content, Content::Downloading);
}

#[gtk::test]
fn the_network_that_comes_back_while_the_text_is_asked_asks_it_again() {
    WAIT.set(Duration::from_secs(30));
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let gate = bench.script.on.text.hold();
    network(&bench, Network::Offline);
    bench.open(open_item(&row));
    bench.wait_for("the ask", |_| gate.arrived() == 1);

    network(&bench, Network::Online);

    bench.wait_for("the second ask", |_| gate.arrived() == 2);
}

// --- What the screen reader is told, in the order of the keys ------------------------

// --- The keyboard, beside the list ----------------------------------------------------

/// The real list and this page in one window, as the shell will have them: what
/// the list selects is opened here, as the window does.
struct Beside {
    list: ComponentTester<crate::list::List>,
    page: Bench,
}

impl Beside {
    fn new() -> Self {
        let fixture = Fixture::with_library();
        let (core, script) = fixture.scripted();
        let (toasts, notices) = Notices::collect();
        start_application();
        let list = ComponentTester::<crate::list::List>::launch(crate::list::Init {
            view: crate::contract::INBOX,
            area: Area::ToRead,
            services: Services {
                core: core.clone(),
                toasts: toasts.clone(),
            },
        });
        let view = Some(Bench::view_init(&core).0);
        let tester = ComponentTester::<Reader>::launch(Init {
            area: Area::ToRead,
            services: Services { core, toasts },
            view,
        });
        let window = gtk::Window::builder()
            .default_width(1200)
            .default_height(700)
            .build();
        let panes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        panes.append(list.widget());
        tester.widget().set_hexpand(true);
        panes.append(tester.widget());
        window.set_child(Some(&panes));
        window.present();
        let page = Bench {
            tester,
            window,
            script,
            notices,
            fixture,
            asked: Asked::default(),
        };
        wait_until("the window", || page.window.is_mapped());
        Self { list, page }
    }

    /// What the list said goes to the page, as the window passes it on.
    fn carry(&self) {
        self.list.process_events();
        while let Some(output) = self.list.try_recv_output() {
            match output {
                crate::list::Output::Selected(item) => {
                    self.page.tester.send_input(Input::Open(item));
                }
                crate::list::Output::Updated(item) => {
                    self.page.tester.send_input(Input::Update(item));
                }
                _ => {}
            }
        }
        self.page.tester.process_events();
    }

    fn wait_for(&self, what: &str, mut condition: impl FnMut(&Reader) -> bool) {
        wait_until(what, || {
            self.carry();
            condition(&self.page.tester.model())
        });
    }

    /// J, once the list has its rows: the first article is chosen.
    fn choose_the_first(&self) {
        wait_until("the first article to be chosen", || {
            if self.list.model().selected().is_none() {
                self.list.send_input(crate::list::Input::Action(
                    crate::actions::catalog::Id::NextItem,
                ));
            }
            self.carry();
            self.list.model().selected().is_some()
        });
    }

    /// Whether the keyboard is in the page and not in the list.
    fn keyboard_in_the_page(&self) -> bool {
        GtkWindowExt::focus(&self.page.window)
            .is_some_and(|focus| focus.is_ancestor(self.page.tester.widget()))
    }
}

#[gtk::test]
fn a_keyboard_that_is_in_the_list_stays_in_the_list_when_the_page_changes() {
    let beside = Beside::new();
    beside.choose_the_first();
    beside.wait_for("the first article", |reader| {
        matches!(reader.content, Content::Article(_))
    });
    beside.wait_for("the page to say where it is", |reader| {
        reader.place().is_some()
    });
    wait_for_frames(&beside.page.window, 2);
    // The keyboard is on a row; the page was not asked to take it.
    let in_the_list = GtkWindowExt::focus(&beside.page.window)
        .is_some_and(|focus| focus.is_ancestor(beside.list.widget()));
    assert!(in_the_list, "J in the list leaves the keyboard in the list");

    beside.list.send_input(crate::list::Input::Action(
        crate::actions::catalog::Id::NextItem,
    ));
    beside.wait_for("the page of no text", |reader| {
        reader.content == Content::Unavailable
    });
    wait_for_frames(&beside.page.window, 3);
    assert!(!beside.keyboard_in_the_page());
}

#[gtk::test]
fn a_keyboard_that_is_in_the_page_stays_in_the_page_when_another_article_opens() {
    let beside = Beside::new();
    beside.choose_the_first();
    beside.wait_for("the first article", |reader| reader.place().is_some());
    // The person went into the article: the column gives the page the keyboard.
    beside.page.tester.model().view_handle().focus();
    wait_until("the keyboard to be in the page", || {
        beside.carry();
        beside.keyboard_in_the_page()
    });

    beside.page.tester.send_input(Input::Open(Some(open_id(
        beside.page.fixture.row(sample::FAVORITE_ON_THE_WAY).item.id,
    ))));
    beside.wait_for("the new article to be asked", |reader| {
        reader.shown() == Some(beside.page.fixture.row(sample::FAVORITE_ON_THE_WAY).item.id)
    });
    wait_for_frames(&beside.page.window, 3);
    assert!(beside.keyboard_in_the_page(), "the keyboard did not move");
}

// --- The place, through the real core --------------------------------------------------

/// The articles of the tests of the place: long, uploaded to the real library.
fn two_long_articles() -> (Bench, ItemId, ItemId) {
    let fixture = Fixture::new();
    let core = fixture.core();
    let mut ids = Vec::new();
    for name in ["first.md", "second.md"] {
        let document = Document::new(name, long_markdown().as_bytes()).expect("a document");
        let Ok(lectern_core::facade::answer::Saved::New { item, .. }) =
            fixture.run(core.upload(document))
        else {
            panic!("the document was not saved");
        };
        ids.push(item);
    }
    (Bench::over_real(fixture), ids[0], ids[1])
}

#[gtk::test]
fn the_place_that_the_page_says_is_stored_when_the_person_leaves_the_article() {
    let (bench, first, _) = two_long_articles();
    bench.open(open_id(first));
    bench.wait_for_the_article();
    assert!(
        stored(&bench, first).item.progress.is_none(),
        "opening is not reading"
    );

    read_synthetically(&bench, 0.6);
    bench.tester.send_input(Input::Open(None));
    bench.wait_for("the place to be stored", |_| {
        stored(&bench, first).item.progress.is_some()
    });
    let place = stored(&bench, first)
        .item
        .progress
        .expect("a place")
        .percentage;
    assert!((place - 0.6).abs() < 0.01, "{place}");
}

#[gtk::test]
fn what_the_article_that_was_left_says_late_is_not_saved_in_the_one_that_opened() {
    let (bench, first, second) = two_long_articles();
    bench.open(open_id(first));
    bench.wait_for_the_article();
    read_synthetically(&bench, 0.9);

    // The person goes to the second, and waits for it to be on the page.
    bench.open(open_id(second));
    bench.wait_for("the second article on the page", |reader| {
        reader.shown() == Some(second) && reader.place().is_some_and(|place| place < 0.5)
    });
    wait_for_frames(&bench.window, 2);
    bench.wait_for("the place of the first to be stored", |_| {
        stored(&bench, first).item.progress.is_some()
    });

    // The first still says, late, that it is at 0.9: the page of the first was
    // gone, and what it says is not the second's.
    bench.tester.send_input(Reader::read_message(1, 0.9));
    bench.settle();
    bench.tester.send_input(Input::Open(None));
    run_for(Duration::from_millis(400));
    bench.settle();
    assert!(
        stored(&bench, second).item.progress.is_none(),
        "the second article was not read: {:?}",
        stored(&bench, second).item.progress
    );
    let place = stored(&bench, first)
        .item
        .progress
        .expect("a place")
        .percentage;
    assert!(
        (place - 0.9).abs() < 0.01,
        "the first keeps its own: {place}"
    );
}

// --- The opening ---------------------------------------------------------------------------

fn three_long_articles() -> (Bench, [ItemId; 3]) {
    let fixture = Fixture::new();
    let core = fixture.core();
    let mut ids = Vec::new();
    for name in ["one.md", "two.md", "three.md"] {
        let document = Document::new(name, long_markdown().as_bytes()).expect("a document");
        let Ok(lectern_core::facade::answer::Saved::New { item, .. }) =
            fixture.run(core.upload(document))
        else {
            panic!("the document was not saved");
        };
        ids.push(item);
    }
    (Bench::over_real(fixture), [ids[0], ids[1], ids[2]])
}

#[gtk::test]
fn j_j_j_opens_only_the_last_and_nothing_of_the_others_is_asked() {
    let (bench, [one, two, three]) = three_long_articles();
    // Three presses in the same turn, as a held key gives them.
    for id in [one, two, three] {
        bench.tester.send_input(Input::Open(Some(open_id(id))));
    }
    bench.tester.process_events();
    bench.wait_for_the_article();
    run_for(Duration::from_millis(300));
    bench.tester.process_events();

    assert_eq!(bench.tester.model().shown(), Some(three));
    let asked = bench.asked.lock().expect("a lock").clone();
    assert_eq!(
        asked,
        [format!("lectern://reader/article/{}", three.0)],
        "only the last one was asked of the core"
    );
}

#[gtk::test]
fn the_same_article_again_does_not_load_the_page_again() {
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    bench.open(open_id(one));
    run_for(Duration::from_millis(300));
    bench.tester.process_events();
    assert_eq!(bench.asked.lock().expect("a lock").len(), 1);
}

#[gtk::test]
fn the_arrangement_changes_and_the_article_is_not_loaded_again_nor_moved() {
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    read_the_page_to(&bench, 0.4);

    for layout in [Layout::Pages, Layout::Split, Layout::Pages] {
        bench.tester.send_input(Input::Layout(layout));
        bench.settle();
        run_for(Duration::from_millis(300));
    }
    assert_eq!(bench.asked.lock().expect("a lock").len(), 1, "no new load");
    let place = bench.tester.model().place().expect("a place");
    assert!((place - 0.4).abs() < 0.03, "the place stays: {place}");
}

/// The page says, as after a gesture, that the person reached `place`: a message,
/// with the page where it is.
fn read_synthetically(bench: &Bench, place: f64) {
    let message = bench.tester.model().reads_to(place);
    bench.tester.send_input(message);
}

/// The person reads down to `place`: the page itself goes there, and says so.
fn read_the_page_to(bench: &Bench, place: f64) {
    use crate::webview::bridge::PageLink;
    use lectern_core::reader::protocol::{Command, Goto};
    bench.tester.model().view_handle().send(Command::Goto {
        to: Goto::Place(place),
    });
    wait_until("the page to be where it was sent", || {
        bench.tester.process_events();
        bench
            .tester
            .model()
            .place()
            .is_some_and(|now| (now - place).abs() < 0.03)
    });
    run_for(Duration::from_millis(300));
    bench.tester.process_events();
}

// --- The reading settings, in the open article -------------------------------------------

#[gtk::test]
fn a_change_of_the_settings_reaches_the_open_article_with_no_new_load_and_its_place_kept() {
    use lectern_core::reader::settings::Background;
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    read_the_page_to(&bench, 0.5);

    let core = bench.fixture.core();
    bench
        .fixture
        .run(lectern_core::facade::ReaderDoor::change_reader_settings(
            &core,
            Box::new(|settings| settings.background = Background::Sepia),
        ))
        .expect("the settings");
    wait_until("the page to have the new background", || {
        bench.tester.process_events();
        bench
            .tester
            .model()
            .style_attrs()
            .is_some_and(|attrs| attrs.background == Background::Sepia)
    });
    bench.settle();
    run_for(Duration::from_millis(200));

    assert_eq!(bench.asked.lock().expect("a lock").len(), 1, "no new load");
    let place = bench.tester.model().place().expect("a place");
    assert!((place - 0.5).abs() < 0.03, "the place stays: {place}");
}

// --- The keys the page gives back ----------------------------------------------------------

/// A window that has an action for each one of the catalog, which writes its name.
fn listening(bench: &Bench) -> Rc<RefCell<Vec<String>>> {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let group = gio::SimpleActionGroup::new();
    for def in crate::actions::catalog::ALL
        .iter()
        .filter(|def| def.group == crate::actions::catalog::Group::Window)
    {
        let action = gio::SimpleAction::new(def.name, None);
        let heard = Rc::clone(&heard);
        let name = def.name;
        action.connect_activate(move |_, _| heard.borrow_mut().push(name.to_owned()));
        group.add_action(&action);
    }
    bench.window.insert_action_group("win", Some(&group));
    heard
}

fn key(key: &str, repeat: bool) -> Input {
    Input::View(page_view::Output::Message(
        lectern_core::reader::protocol::Message::Key {
            visit: 1,
            key: key.to_owned(),
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
            repeat,
        },
    ))
}

#[gtk::test]
fn the_keys_that_the_page_gives_back_do_what_they_did_in_the_column() {
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    let heard = listening(&bench);

    for letter in ["j", "k", "l", "a", "t"] {
        bench.tester.send_input(key(letter, false));
    }
    bench.tester.send_input(key("Delete", false));
    bench.tester.send_input(key("q", false));
    bench.settle();
    let names: Vec<_> = heard.borrow().clone();
    assert_eq!(
        names,
        [
            crate::actions::catalog::Id::NextItem,
            crate::actions::catalog::Id::PreviousItem,
            crate::actions::catalog::Id::Favorite,
            crate::actions::catalog::Id::Archive,
            crate::actions::catalog::Id::EditTags,
            crate::actions::catalog::Id::Delete,
        ]
        .map(|id| id.def().name),
        "a key with no action does nothing"
    );

    // A held key does not archive, like, or delete a second time; J goes on.
    heard.borrow_mut().clear();
    for letter in ["l", "l", "j", "j"] {
        bench.tester.send_input(key(letter, true));
    }
    bench.settle();
    let names: Vec<_> = heard.borrow().clone();
    assert_eq!(
        names,
        [
            crate::actions::catalog::Id::NextItem,
            crate::actions::catalog::Id::NextItem
        ]
        .map(|id| id.def().name),
        "the one-press actions are not repeated"
    );
}

#[gtk::test]
fn the_space_at_the_end_of_the_article_finishes_it_once() {
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();

    read_synthetically(&bench, 1.0);
    bench.settle();
    // The page could not turn: it gave the key back.
    bench.tester.send_input(key(" ", false));
    bench.wait_for("the article to be finished", |_| {
        stored(&bench, one)
            .item
            .progress
            .is_some_and(|progress| progress.percentage >= 1.0)
    });
    let finished = stored(&bench, one).item.progress.expect("a place");
    // A second press is the same press for the session: nothing more is told.
    bench.tester.send_input(key(" ", false));
    bench.settle();
    run_for(Duration::from_millis(200));
    assert_eq!(
        stored(&bench, one)
            .item
            .progress
            .expect("a place")
            .timestamp,
        finished.timestamp,
        "told once"
    );
}

// --- The place that comes back -----------------------------------------------------------

#[gtk::test]
fn an_article_opens_at_the_place_where_the_person_left_it() {
    let (bench, [one, two, _]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    read_synthetically(&bench, 0.6);
    bench.settle();
    // Leaving for another article keeps the place of this one.
    bench.open(open_id(two));
    bench.wait_for("the place to be stored", |_| {
        stored(&bench, one).item.progress.is_some()
    });
    bench.wait_for("the other article", |reader| {
        reader.shown() == Some(two) && reader.place().is_some_and(|place| place < 0.1)
    });

    bench.open(open_id(one));
    bench.wait_for("the place to come back", |reader| {
        reader.shown() == Some(one)
            && reader
                .place()
                .is_some_and(|place| (place - 0.6).abs() < 0.05)
    });
}

/// The place that the phone got to, in the library: another device read.
fn the_phone_got_to(bench: &Bench, item: ItemId, place: f64) {
    let core = bench.fixture.core();
    bench
        .fixture
        .run(core.record_progress(
            item,
            lectern_core::facade::input::Fraction::new(place).expect("a share"),
            lectern_core::facade::input::Fraction::new(place).expect("a share"),
        ))
        .expect("stored");
    bench.changed(item);
}

#[gtk::test]
fn an_article_nobody_touched_goes_by_itself_to_the_place_the_phone_got_to() {
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();

    the_phone_got_to(&bench, one, 0.7);
    bench.wait_for("the page to go", |reader| {
        reader
            .place()
            .is_some_and(|place| (place - 0.7).abs() < 0.05)
    });
    assert!(bench.tester.model().banner.is_none(), "nobody to ask");
}

#[gtk::test]
fn an_article_that_is_being_read_is_not_pulled_and_the_band_offers_the_place() {
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    read_synthetically(&bench, 0.2);
    bench.settle();

    the_phone_got_to(&bench, one, 0.7);
    bench.wait_for("the band", |reader| reader.banner.is_some());
    bench.settle();
    assert!(bench.banner().reveals_child());
    assert!(bench
        .texts()
        .contains(&"You read further on another device.".to_owned()));
    assert!(
        bench
            .tester
            .model()
            .place()
            .is_some_and(|place| place < 0.3),
        "the page did not move"
    );

    // Go There takes the page to it, and the band goes.
    bench.tester.send_input(Input::GoThere);
    bench.wait_for("the page to go", |reader| {
        reader
            .place()
            .is_some_and(|place| (place - 0.7).abs() < 0.05)
    });
    assert!(bench.tester.model().banner.is_none());
}

#[gtk::test]
fn a_place_behind_the_person_is_nothing() {
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    read_synthetically(&bench, 0.6);
    bench.settle();

    the_phone_got_to(&bench, one, 0.3);
    bench.settle();
    run_for(Duration::from_millis(200));
    assert!(bench.tester.model().banner.is_none());
}

#[gtk::test]
fn a_key_typed_with_the_keyboard_in_the_page_does_its_action_once() {
    use gtk::gdk::{Key, ModifierType};
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    let heard = listening(&bench);
    bench.tester.model().view_handle().focus();
    wait_until("the keyboard to be in the page", || {
        bench.tester.process_events();
        GtkWindowExt::focus(&bench.window)
            .is_some_and(|focus| focus.is_ancestor(bench.tester.widget()))
    });

    crate::testing::display::press(Key::l, ModifierType::empty());
    let waited = std::time::Instant::now();
    while heard.borrow().is_empty() && waited.elapsed() < Duration::from_secs(8) {
        run_for(Duration::from_millis(50));
        bench.tester.process_events();
    }
    run_for(Duration::from_millis(400));
    bench.tester.process_events();
    eprintln!("TRACE {:?}", bench.tester.model().debug_state());
    assert_eq!(
        heard.borrow().clone(),
        [crate::actions::catalog::Id::Favorite.def().name.to_owned()],
        "the key did its action, once"
    );
}

#[gtk::test]
fn tab_leaves_the_page_and_a_letter_works_again_when_the_keyboard_comes_back() {
    use gtk::gdk::{Key, ModifierType};
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    let heard = listening(&bench);
    let web = bench.tester.model().view_web().expect("the page");
    // Nothing inside the view is a stop for the keyboard but the view itself.
    let mut child = web.first_child();
    while let Some(widget) = child {
        assert!(!widget.is_focusable(), "{widget:?} takes the keyboard");
        child = widget.next_sibling();
    }

    bench.tester.model().view_handle().focus();
    wait_until("the keyboard to be in the page", || {
        bench.tester.process_events();
        GtkWindowExt::focus(&bench.window).as_ref() == Some(web.upcast_ref())
    });
    // Tab goes on: the keyboard is not kept in the page.
    for _ in 0..3 {
        crate::testing::display::press(Key::Tab, ModifierType::empty());
    }
    let focus = GtkWindowExt::focus(&bench.window);
    assert!(
        focus.as_ref() != Some(web.upcast_ref())
            && !focus.is_some_and(|it| it.is::<gtk::TextView>()),
        "the keyboard left the page"
    );

    // And back in the page, a letter is the page's again.
    bench.tester.model().view_handle().focus();
    wait_until("the keyboard to be in the page again", || {
        bench.tester.process_events();
        GtkWindowExt::focus(&bench.window).as_ref() == Some(web.upcast_ref())
    });
    crate::testing::display::press(Key::t, ModifierType::empty());
    wait_until("T to open the tags", || {
        bench.tester.process_events();
        heard.borrow().iter().any(|name| name == "edit-tags")
    });
}

#[gtk::test]
fn the_page_asked_for_again_opens_at_the_saved_place_until_the_person_moves() {
    let (bench, [one, ..]) = three_long_articles();
    // A place that was saved before.
    let core = bench.fixture.core();
    bench
        .fixture
        .run(core.record_progress(
            one,
            lectern_core::facade::input::Fraction::new(0.6).expect("a share"),
            lectern_core::facade::input::Fraction::new(0.6).expect("a share"),
        ))
        .expect("stored");
    bench.open(open_id(one));
    bench.wait_for("the page to come back to the place", |reader| {
        reader
            .place()
            .is_some_and(|place| (place - 0.6).abs() < 0.05)
    });
    // The first thing that the page said was its top, and that is not where it
    // opens again if the pictures come now.
    let message = lectern_core::reader::protocol::Message::Relocate {
        visit: bench.tester.model().view_handle().visit(),
        place: 0.0001,
        seen: 0.0001,
        page: None,
        end_in_view: false,
        moved: false,
        columns: 1,
    };
    bench
        .tester
        .send_input(Input::View(page_view::Output::Message(message)));
    bench.settle();
    assert_eq!(bench.tester.model().reopen_place(), Some(0.6));

    // Once the person moves, it is where the person is.
    read_synthetically(&bench, 0.7);
    bench.settle();
    assert_eq!(bench.tester.model().reopen_place(), Some(0.7));
}

/// One long article on the real core, with a reader door in front that the test
/// can make fail: its place is the library's, and the article is the core's.
fn over_a_scripted_reader() -> (
    Bench,
    ItemId,
    Arc<crate::testing::scripted_reader::ReaderScript>,
) {
    let fixture = Fixture::new();
    let real = fixture.core();
    let document = Document::new("one.md", long_markdown().as_bytes()).expect("a document");
    let Ok(lectern_core::facade::answer::Saved::New { item, .. }) =
        fixture.run(real.upload(document))
    else {
        panic!("the document was not saved");
    };
    let rows = fixture.run(real.rows(vec![item])).expect("the row");
    let (core, library, reader) = fixture.scripted_reader();
    library.world.lock().expect("a lock").extend(rows);
    (Bench::over(fixture, core, library), item, reader)
}

#[gtk::test]
fn a_save_that_failed_is_no_toast_and_the_place_is_written_again() {
    let (bench, one, reader) = over_a_scripted_reader();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    reader
        .on
        .save_reading_place
        .fail(FacadeError::Library(LibraryError::Sqlite { code: 13 }));

    read_synthetically(&bench, 0.2);
    wait_until("the save that fails", || {
        bench.tester.process_events();
        reader.on.save_reading_place.times() >= 1
    });
    assert_eq!(bench.notices.all(), [], "a failed save is no toast");
    assert!(matches!(bench.tester.model().content, Content::Article(_)));

    // The person reads on and nothing is said; the place that failed is written
    // again (the session keeps it for its turn, `ReadingSession::failed`).
    wait_until("the place that failed to be written again", || {
        bench.tester.process_events();
        reader.on.save_reading_place.times() >= 2
    });
    let (item, place) = reader.on.save_reading_place.last_asked().expect("a save");
    assert_eq!(item, one);
    assert!(
        (place.place() - 0.2).abs() < 0.01,
        "the place that failed: {place:?}"
    );
    assert_eq!(bench.notices.all(), []);
}

#[gtk::test]
fn the_band_goes_when_the_person_reaches_the_place_it_offers() {
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    read_synthetically(&bench, 0.2);
    bench.settle();
    the_phone_got_to(&bench, one, 0.5);
    bench.wait_for("the band", |reader| reader.banner.is_some());

    read_synthetically(&bench, 0.3);
    bench.settle();
    assert!(bench.tester.model().banner.is_some(), "not yet there");

    read_synthetically(&bench, 0.55);
    bench.wait_for("the band to go", |reader| reader.banner.is_none());
}

#[gtk::test]
fn closing_the_band_keeps_it_away_for_that_place_and_a_further_one_brings_it_back() {
    let (bench, [one, ..]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    read_synthetically(&bench, 0.1);
    bench.settle();
    the_phone_got_to(&bench, one, 0.5);
    bench.wait_for("the band", |reader| reader.banner.is_some());

    bench.tester.send_input(Input::Dismiss);
    bench.settle();
    assert!(bench.tester.model().banner.is_none());

    bench.changed(one);
    bench.settle();
    assert!(
        bench.tester.model().banner.is_none(),
        "not for the same place"
    );

    the_phone_got_to(&bench, one, 0.8);
    bench.wait_for("the band again", |reader| reader.banner.is_some());
}

#[gtk::test]
fn a_band_that_was_for_the_article_before_does_not_stay_for_the_next() {
    let (bench, [one, two, _]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();
    read_synthetically(&bench, 0.1);
    bench.settle();
    the_phone_got_to(&bench, one, 0.7);
    bench.wait_for("the band", |reader| reader.banner.is_some());

    bench.open(open_id(two));
    bench.wait_for("the second", |reader| reader.shown() == Some(two));
    bench.wait_for_the_article();
    assert!(bench.tester.model().banner.is_none(), "the band went away");

    // And a page with no article has no band and has not been touched.
    bench.tester.send_input(Input::Open(None));
    bench.wait_for("nothing", |reader| reader.content == Content::Nothing);
    assert!(bench.tester.model().banner.is_none());
    assert!(!bench.tester.model().touched(), "nothing was touched");
}

// --- An article that nobody sees does not finish ----------------------------------------------

/// One short article, which fits the page whole: the end is in view from the
/// start, and five seconds of it finish the article.
fn a_short_article() -> (Bench, ItemId) {
    let fixture = Fixture::new();
    let core = fixture.core();
    let document = Document::new("short.md", b"A short text, of one screen.").expect("a document");
    let Ok(lectern_core::facade::answer::Saved::New { item, .. }) =
        fixture.run(core.upload(document))
    else {
        panic!("the document was not saved");
    };
    (Bench::over_real(fixture), item)
}

#[gtk::test]
fn a_short_article_on_the_screen_is_counted_toward_finishing() {
    let (bench, item) = a_short_article();
    bench.open(open_id(item));
    bench.wait_for_the_article();
    bench.wait_for("the five seconds to be counted", Reader::counting);
}

#[gtk::test]
fn an_article_that_is_opened_and_then_the_pane_goes_is_not_counted_and_the_count_goes_on_when_it_comes_back(
) {
    let (bench, item) = a_short_article();
    bench.open(open_id(item));
    bench.wait_for_the_article();
    bench.wait_for("the count", Reader::counting);

    // The narrow window goes back to the list: the pane is not on the screen.
    bench.tester.widget().set_visible(false);
    bench.wait_for("the count to stop", |reader| !reader.counting());
    run_for(Duration::from_millis(300));
    bench.tester.process_events();
    assert!(!bench.tester.model().counting());
    assert!(
        stored(&bench, item).item.progress.is_none(),
        "nothing was sent"
    );

    bench.tester.widget().set_visible(true);
    bench.wait_for("the count to go on", Reader::counting);
}

#[gtk::test]
fn an_article_that_is_opened_with_the_pane_hidden_is_not_counted() {
    let (bench, item) = a_short_article();
    bench.tester.widget().set_visible(false);
    bench.settle();
    bench.open(open_id(item));
    bench.wait_for("the article to be opened", |reader| {
        reader.shown() == Some(item)
    });
    run_for(Duration::from_millis(500));
    bench.tester.process_events();
    assert!(!bench.tester.model().counting(), "nobody sees it");
    assert!(
        stored(&bench, item).item.progress.is_none(),
        "nothing was sent"
    );

    bench.tester.widget().set_visible(true);
    bench.wait_for("the count to begin", Reader::counting);
}

#[gtk::test]
fn an_article_in_a_window_that_is_behind_another_is_not_counted() {
    let (bench, item) = a_short_article();
    bench.open(open_id(item));
    bench.wait_for_the_article();
    bench.wait_for("the count", Reader::counting);

    // Another window comes in front: this one is no longer the one in use.
    let other = gtk::Window::builder()
        .default_width(300)
        .default_height(200)
        .build();
    other.present();
    wait_until("the window to be put behind", || {
        bench.tester.process_events();
        !bench.window.is_active()
    });
    bench.wait_for("the count to stop", |reader| !reader.counting());
    assert!(
        stored(&bench, item).item.progress.is_none(),
        "nothing was sent"
    );

    bench.window.present();
    wait_until("the window to be in use again", || {
        bench.tester.process_events();
        bench.window.is_active()
    });
    bench.wait_for("the count to go on", Reader::counting);
    other.close();
}

// --- The order of the style and the opening -------------------------------------------------

#[gtk::test]
fn the_style_is_sent_before_the_article_is_opened_each_time() {
    use lectern_core::reader::settings::Background;
    let (bench, [one, two, _]) = three_long_articles();
    bench.open(open_id(one));
    bench.wait_for_the_article();

    // The setting changes and, in the same turn, the person goes to another
    // article: the new style is on its way to the page before the second is.
    let core = bench.fixture.core();
    let task = lectern_core::facade::ReaderDoor::change_reader_settings(
        &core,
        Box::new(|settings| settings.background = Background::Sepia),
    );
    bench.fixture.run(task).expect("the settings");
    bench
        .tester
        .send_input(Input::Core(Event::ReaderSettingsChanged));
    bench.tester.send_input(Input::Open(Some(open_id(two))));
    bench.tester.process_events();
    bench.wait_for("the second article", |reader| {
        reader.shown() == Some(two) && reader.place().is_some_and(|place| place < 0.5)
    });

    let order = bench.tester.model().order();
    assert_eq!(
        order,
        ["style", "open", "style", "open"],
        "the first style, the first article, the new style, the second article"
    );
}

// --- The fonts ----------------------------------------------------------------------------

#[gtk::test]
fn the_page_asks_for_the_font_of_the_text_and_does_not_say_that_it_is_missing() {
    let shipped = crate::testing::folder().join("shipped-fonts");
    let (bench, [one, ..]) = three_long_articles();
    if !shipped.exists() {
        eprintln!("no fonts in _build/fonts: this test has nothing to prove here");
        return;
    }
    bench.open(open_id(one));
    bench.wait_for_the_article();
    wait_until("the page to ask for Literata", || {
        bench.tester.process_events();
        crate::webview::testing::fonts_asked()
            .iter()
            .any(|address| address.contains("Literata"))
    });
    // The page checks its fonts itself, after it loads them: a family that it
    // could not load is a message (`FontsMissing`), and without the files of
    // `_build/fonts` that message arrives for Literata. With them, it does not.
    run_for(Duration::from_millis(2000));
    bench.tester.process_events();
    let state = bench.tester.model().debug_state();
    assert!(state.contains("Relocate"), "the page is alive: {state}");
    assert!(
        !state.contains("FontsMissing"),
        "the font of the text was served and loaded: {state}"
    );
}

// --- The states of the view ---------------------------------------------------------------

#[gtk::test]
fn a_view_that_cannot_start_says_so_in_the_column_with_a_way_to_try_again() {
    let fixture = Fixture::new();
    let core = fixture.core();
    let document = Document::new("one.md", long_markdown().as_bytes()).expect("a document");
    let Ok(lectern_core::facade::answer::Saved::New { item, .. }) =
        fixture.run(core.upload(document))
    else {
        panic!("the document was not saved");
    };
    // The folder of the content filter cannot be made: it is under a file.
    let blocker = crate::testing::folder().join("a-file-where-a-folder-should-be");
    std::fs::write(&blocker, b"not a folder").expect("a file");
    let (mut view, asked) = Bench::view_init(&core);
    view.filter_folder = blocker.join("filter");
    let (_, script) = fixture.scripted();
    let bench = Bench::over_view(fixture, core, script, view, asked);

    bench.open(open_id(item));
    bench.wait_for("the reader to say that it could not start", |_| {
        bench
            .button("Try Again")
            .is_some_and(|button| button.is_mapped())
    });
    assert!(
        bench
            .texts()
            .contains(&"The Reader Did Not Start".to_owned()),
        "{:?}",
        bench.texts()
    );
    assert!(bench.tester.model().place().is_none(), "no page, no place");
    // The column is whole: the person can go to another article, and nothing
    // was written for this one.
    bench.tester.send_input(Input::Open(None));
    bench.settle();
    assert!(stored(&bench, item).item.progress.is_none());
}
