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

use std::sync::Arc;
use std::time::Duration;

use adw::prelude::*;
use lectern_core::facade::events::Articles;
use lectern_core::facade::input::Document;
use lectern_core::facade::row::TextState;
use lectern_core::facade::state::Status;
use lectern_core::library::types::{ContentSource, Progress};
use relm4::gtk;

use super::*;
use crate::contract::Notice;
use crate::testing::display::{run_for, start_application, wait_for_frames, wait_until};
use crate::testing::fixture::{sample, Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_all_descendants_by_type, find_descendant_by_css_class,
};
use crate::testing::ComponentTester;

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
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.window.destroy();
    }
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
        start_application();
        let (toasts, notices) = Notices::collect();
        let tester = ComponentTester::<Reader>::launch(Init {
            area: Area::ToRead,
            services: Services { core, toasts },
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
        };
        bench.settle();
        bench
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

    pub(super) fn scroller(&self) -> gtk::ScrolledWindow {
        self.tester.model().bridge.widget().clone()
    }

    pub(super) fn adjustment(&self) -> gtk::Adjustment {
        self.scroller().vadjustment()
    }

    /// Runs until the article is drawn, with its text scrolled in the view.
    pub(super) fn wait_for_the_article(&self) {
        wait_until("the article to be drawn", || {
            self.tester.process_events();
            let adjustment = self.adjustment();
            self.scroller().is_visible()
                && matches!(self.tester.model().content, Content::Article(_))
                && adjustment.upper() > adjustment.page_size() * 2.0
        });
        wait_for_frames(&self.window, 2);
    }

    pub(super) fn wait_for(&self, what: &str, mut condition: impl FnMut(&Reader) -> bool) {
        wait_until(what, || {
            self.tester.process_events();
            condition(&self.tester.model())
        });
    }

    pub(super) fn sheet(&self) -> place::Sheet {
        self.tester
            .model()
            .sheet
            .as_ref()
            .and_then(Sheet::measure)
            .expect("a sheet with text in it")
    }

    /// The person scrolls to the share `fraction` of the text.
    pub(super) fn read_to(&self, fraction: f64) {
        let sheet = self.sheet();
        let adjustment = self.adjustment();
        let end = adjustment.upper() - adjustment.page_size();
        adjustment.set_value((sheet.in_sheet(fraction) * sheet.upper).min(end));
        self.tester.process_events();
    }

    /// Where the view is, as a share of the text.
    pub(super) fn place(&self) -> f64 {
        self.tester
            .model()
            .sheet
            .as_ref()
            .and_then(Sheet::place)
            .expect("a place")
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

    /// What the core now says the place of the article is.
    pub(super) fn set_place_in_the_world(&self, item: ItemId, place: f64) {
        let mut world = self.script.world.lock().expect("a lock");
        let row = world
            .iter_mut()
            .find(|row| row.item.id == item)
            .expect("the article");
        row.item.progress = Some(Progress {
            percentage: place,
            timestamp: jiff::Timestamp::from_second(9).expect("a time"),
        });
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

// --- The page with nothing open --------------------------------------------------

#[gtk::test]
fn with_nothing_open_the_title_says_lectern_and_the_item_buttons_are_not_there() {
    let bench = Bench::new(Fixture::with_library());

    assert_eq!(bench.header_title(), ("Lectern".to_owned(), String::new()));
    assert_eq!(bench.page(), "nothing");
    assert!(bench.states_show());
    let model = bench.tester.model();
    assert!(
        !model.actions.widget().is_visible(),
        "hidden, not insensitive"
    );
    assert!(!model.more.widget().is_visible());
    assert!(!bench.scroller().is_visible(), "no text on screen");
    assert!(bench.texts().contains(&"No Article Open".to_owned()));
    assert!(bench
        .texts()
        .contains(&"Choose an article from the list to start reading.".to_owned()));
}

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
fn an_article_with_its_text_shows_it_with_the_title_and_the_time_in_the_header() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);

    bench.open(open_item(&row));
    bench.wait_for_the_article();

    // 1450 words at 238 a minute is six minutes.
    assert_eq!(
        bench.header_title(),
        (sample::PLAIN.to_owned(), "6 min read".to_owned())
    );
    assert!(!bench.states_show());
    assert!(bench.scroller().is_visible());
    let model = bench.tester.model();
    assert!(model.actions.widget().is_visible());
    assert!(model.more.widget().is_visible());
    drop(model);
    assert!(bench
        .outputs()
        .iter()
        .any(|output| matches!(output, Output::Titled(title) if title == sample::PLAIN)));
}

#[gtk::test]
fn for_the_first_moments_of_an_opening_nothing_on_screen_changes() {
    WAIT.set(Duration::from_secs(30));
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    bench.open(open_item(&first));
    bench.wait_for_the_article();

    let gate = bench.script.on.text.hold();
    bench.open(open_item(&second));
    run_for(Duration::from_millis(100));
    bench.tester.process_events();

    // The text of the second is not here, and the first is still what is read.
    assert!(matches!(bench.tester.model().content, Content::Article(_)));
    assert_eq!(bench.header_title().0, sample::PLAIN);
    assert!(bench.scroller().is_visible());
    assert!(!bench.states_show());
    drop(gate);
}

#[gtk::test]
fn after_a_moment_the_page_says_that_the_article_is_downloading() {
    WAIT.set(Duration::from_millis(50));
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let gate = bench.script.on.text.hold();

    bench.open(open_item(&row));
    bench.wait_for("the page to say that it downloads", |reader| {
        reader.content == Content::Downloading
    });
    bench.settle();

    assert_eq!(bench.page(), "opening");
    assert!(bench.states_show());
    assert!(bench
        .texts()
        .contains(&"Downloading the article…".to_owned()));
    assert!(!bench.scroller().is_visible());
    // The row is local and was here at once: the header knows the article.
    assert_eq!(bench.header_title().0, sample::PLAIN);

    // And when the text comes, it is the page.
    assert!(gate.answer(ArticleText::Ready(text_of(&long_markdown(), None))));
    bench.wait_for_the_article();
    assert!(!bench.states_show());
}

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
    for label in ["Download Again", "Try Again", "Open in Browser"] {
        assert!(
            bench.button(label).is_none(),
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
    bench.wait_for_the_article();

    assert_eq!(bench.script.on.text.times(), asked + 1);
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

#[gtk::test]
fn an_article_changed_elsewhere_keeps_its_text_and_its_place() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    bench.read_to(0.4);
    let before = bench.adjustment().value();

    // Archived and favorited from somewhere else, and a tag came with it.
    let mut item = open_item(&row);
    item.archived = true;
    item.liked = true;
    bench.tester.send_input(Input::Update(item));
    {
        let mut world = bench.script.world.lock().expect("a lock");
        let changed = world
            .iter_mut()
            .find(|candidate| candidate.item.id == row.item.id)
            .expect("the row");
        changed.item.archived = true;
        changed.item.liked = true;
        changed.tags = vec![lectern_core::library::types::Tag {
            id: lectern_core::library::types::TagId(77),
            remote_id: None,
            name: "arrived".to_owned(),
        }];
    }
    bench.changed(row.item.id);
    bench.wait_for("the chip", |_| {
        bench.texts().contains(&"arrived".to_owned())
    });
    bench.settle();

    assert_eq!(bench.tester.model().item, Some(item));
    assert!(matches!(bench.tester.model().content, Content::Article(_)));
    assert!(
        (bench.adjustment().value() - before).abs() < 1.5,
        "the place stays: {} then {}",
        before,
        bench.adjustment().value()
    );
}

// --- The head of the article ------------------------------------------------------

/// The row of an article with nothing but a title, and a text with no count.
pub(super) fn bare_row() -> Row {
    let mut row = Fixture::with_articles(1).row("Article 1");
    row.item.domain = None;
    row.item.author = None;
    row.item.url = None;
    row.tags.clear();
    row.text = TextState::Ready { words: None };
    row
}

#[gtk::test]
fn the_head_has_the_site_the_title_the_author_the_date_the_time_and_the_tags() {
    start_application();
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::FAVORITE_ON_THE_WAY);
    let head = head::build(&row, &text_of("x", Some(820)));
    let labels: Vec<String> = find_all_descendants_by_type::<gtk::Label>(&head)
        .iter()
        .map(|label| label.text().to_string())
        .collect();

    // Names that come from outside are text, whatever they hold.
    assert!(labels.contains(&"markup.example.org".to_owned()));
    assert!(labels.contains(&sample::FAVORITE_ON_THE_WAY.to_owned()));
    assert!(labels.contains(&"Bruno <bruno@example.org>".to_owned()));
    assert!(labels.contains(&"3 min read".to_owned()), "{labels:?}");
    assert!(labels.contains(&"web".to_owned()) && labels.contains(&"essays".to_owned()));
    // The tile carries the first letter of the site.
    assert!(labels.contains(&"M".to_owned()));
    // The tags are the app's chip; the date is there, in words.
    let chips = find_all_descendants_by_css_class(&head, "tag-chip");
    assert_eq!(chips.len(), 2);
    assert!(find_descendant_by_css_class(&head, "reader-date").is_some());
    let title = find_descendant_by_css_class(&head, "reader-title")
        .and_downcast::<gtk::Label>()
        .expect("the title");
    assert!(!title.uses_markup(), "a title is never markup");
    assert!(title.wraps(), "a long title wraps");
}

#[gtk::test]
fn the_site_is_a_link_to_the_original_and_a_document_has_none() {
    start_application();
    let fixture = Fixture::with_library();
    let with_page = fixture.row(sample::PLAIN);
    let head = head::build(&with_page, &text_of("x", None));
    let link = find_all_descendants_by_type::<gtk::Button>(&head)
        .into_iter()
        .next()
        .expect("the site is a button");
    assert_eq!(
        link.action_name().as_deref(),
        Some(Id::OpenInBrowser.detailed_name().as_str())
    );
    assert!(link.tooltip_markup().is_some(), "it says what it does");

    let document = fixture.row(sample::DOCUMENT);
    let head = head::build(&document, &text_of("x", None));
    assert!(find_all_descendants_by_type::<gtk::Button>(&head).is_empty());
}

#[gtk::test]
fn what_an_article_lacks_leaves_no_gap_and_no_separator() {
    start_application();
    let head = head::build(&bare_row(), &text_of("x", None));
    let labels: Vec<String> = find_all_descendants_by_type::<gtk::Label>(&head)
        .iter()
        .map(|label| label.text().to_string())
        .collect();

    // No site, no author, no time, no tags: the title and the date, and the rule.
    assert!(find_descendant_by_css_class(&head, "reader-source").is_none());
    assert!(find_descendant_by_css_class(&head, "reader-author").is_none());
    assert!(find_descendant_by_css_class(&head, "reader-time").is_none());
    assert!(find_descendant_by_css_class(&head, "tag-chip").is_none());
    assert_eq!(labels.len(), 2, "the title and the date: {labels:?}");
    // The byline has only what it holds, so nothing is left between.
    let byline = find_descendant_by_css_class(&head, "reader-byline").expect("the byline");
    assert_eq!(count_children(&byline), 1);
}

fn count_children(widget: &gtk::Widget) -> usize {
    let mut count = 0;
    let mut child = widget.first_child();
    while let Some(next) = child {
        count += 1;
        child = next.next_sibling();
    }
    count
}

#[gtk::test]
fn an_untitled_article_says_so() {
    start_application();
    let mut row = bare_row();
    row.item.title = None;
    let head = head::build(&row, &text_of("x", None));
    let title = find_descendant_by_css_class(&head, "reader-title")
        .and_downcast::<gtk::Label>()
        .expect("the title");
    assert_eq!(title.text(), "Untitled");
}

#[gtk::test]
fn a_right_to_left_text_gives_its_direction_to_the_head() {
    start_application();
    let mut text = text_of("x", None);
    text.direction = Some(lectern_core::library::types::TextDirection::RightToLeft);
    let head = head::build(&bare_row(), &text);
    assert_eq!(head.direction(), gtk::TextDirection::Rtl);
}

#[gtk::test]
fn the_head_scrolls_with_the_text_and_is_the_first_thing_in_it() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();

    let sheet = bench.sheet();
    assert!(sheet.head > 60.0, "the head has a height: {sheet:?}");
    assert_eq!(sheet.tail, 0.0);
    // It is inside the scrolled area, above the text.
    let title = find_all_descendants_by_css_class(&bench.scroller(), "reader-title");
    assert_eq!(title.len(), 1);
    assert!(title[0].is_ancestor(&bench.scroller()));
    assert_eq!(bench.adjustment().value(), 0.0, "it opens at the head");
}

#[gtk::test]
fn a_page_that_looks_paywalled_says_so_at_the_end_of_the_text() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let mut text = text_of(&long_markdown(), None);
    text.paywalled = true;
    bench.script.on.text.answer(ArticleText::Ready(text));

    bench.open(open_item(&row));
    bench.wait_for_the_article();

    assert!(bench
        .texts()
        .contains(&"The site may have shown only part of this article.".to_owned()));
    assert!(bench.sheet().tail > 0.0);
    // A text that does not look paywalled has no such line.
    let other = Bench::new(Fixture::with_library());
    let row = other.fixture.row(sample::PLAIN);
    other.open(open_item(&row));
    other.wait_for_the_article();
    assert!(!other
        .texts()
        .contains(&"The site may have shown only part of this article.".to_owned()));
}

// --- The progress ---------------------------------------------------------------------

#[gtk::test]
fn the_place_goes_to_the_core_as_a_share_of_the_text_and_not_of_the_sheet() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    let sheet = bench.sheet();

    // The person reads down to the middle of the text, and goes to another one.
    bench.read_to(0.5);
    bench.tester.send_input(Input::Open(None));
    bench.wait_for("the position to be written", |_| {
        bench.script.on.record_progress.times() >= 1
    });

    let (item, place, seen) = bench
        .script
        .on
        .record_progress
        .last_asked()
        .expect("a write");
    assert_eq!(item, row.item.id);
    assert!(
        (place.get() - 0.5).abs() < 0.002,
        "the middle of the text, not of the sheet ({}): {}",
        sheet.in_text(0.5),
        place.get()
    );
    assert!(seen.get() >= place.get() && seen.get() <= 0.99);
}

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

/// What the page keeps of an article that left (its sheet) is what the place
/// that the bridge says as it goes is read by: the two have been on screen.
fn both_have_been_open(bench: &Bench, first: &Row, second: &Row) {
    bench.open(open_item(first));
    bench.wait_for_the_article();
    bench.open(open_item(second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    bench.wait_for_the_article();
}

#[gtk::test]
fn a_position_that_cannot_be_written_interrupts_nothing_and_is_tried_again() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();
    let error = FacadeError::Library(LibraryError::Sqlite { code: 13 });
    bench.script.on.record_progress.fail(error);

    let said = |place: f64| {
        bench
            .tester
            .send_input(Input::Bridge(bridge::Output::Position {
                item: row.item.id,
                place,
                seen: place + 0.1,
            }));
    };
    said(0.2);
    bench.wait_for("the failure", |reader| !reader.unsaved.is_empty());
    assert_eq!(bench.notices.all(), [], "it is no toast");
    assert!(matches!(bench.tester.model().content, Content::Article(_)));

    // The next position is written, and what failed is not kept any more.
    said(0.3);
    bench.wait_for("the write", |reader| {
        reader.unsaved.is_empty() && bench.script.on.record_progress.times() == 2
    });
    assert_eq!(bench.notices.all(), []);
}

#[gtk::test]
fn a_position_that_failed_for_one_article_is_tried_again_when_another_is_written() {
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    both_have_been_open(&bench, &first, &second);
    bench
        .script
        .on
        .record_progress
        .fail(FacadeError::Library(LibraryError::Sqlite { code: 13 }));
    let said = |item: ItemId, place: f64| {
        bench
            .tester
            .send_input(Input::Bridge(bridge::Output::Position {
                item,
                place,
                seen: place,
            }));
    };
    said(first.item.id, 0.2);
    bench.wait_for("the failure", |reader| !reader.unsaved.is_empty());

    said(second.item.id, 0.4);
    bench.wait_for("both written", |_| {
        bench.script.on.record_progress.times() == 3
    });

    let asked = bench.script.on.record_progress.asked();
    assert_eq!(asked[0].0, first.item.id);
    assert!(asked[1..].iter().any(|(item, ..)| *item == first.item.id));
    assert!(asked[1..].iter().any(|(item, ..)| *item == second.item.id));
}

#[gtk::test]
fn a_finished_article_says_one_and_one() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for_the_article();

    bench.read_to(1.0);
    bench.tester.model().bridge.emit(bridge::Input::Finish);
    bench.tester.send_input(Input::Open(None));
    bench.wait_for("the write", |_| {
        bench.script.on.record_progress.times() >= 1
    });

    let (_, place, seen) = bench
        .script
        .on
        .record_progress
        .last_asked()
        .expect("a write");
    assert_eq!((place.get(), seen.get()), (1.0, 1.0));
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

#[gtk::test]
fn an_article_nobody_touched_goes_by_itself_to_the_place_the_phone_got_to() {
    let (bench, row) = opened();

    bench.set_place_in_the_world(row.item.id, 0.7);
    bench.changed(row.item.id);
    bench.wait_for("the view to go", |_| bench.adjustment().value() > 10.0);
    bench.settle();

    assert!((bench.place() - 0.7).abs() < 0.002, "{}", bench.place());
    assert!(bench.tester.model().banner.is_none(), "nobody to ask");
    assert!(!bench.banner().reveals_child());
}

#[gtk::test]
fn an_article_that_is_being_read_is_never_pulled_and_the_band_offers_the_place() {
    let (bench, row) = opened();
    bench.read_to(0.2);
    bench.tester.send_input(Input::Touched);
    let value = bench.adjustment().value();

    bench.set_place_in_the_world(row.item.id, 0.7);
    bench.changed(row.item.id);
    bench.wait_for("the band", |reader| reader.banner.is_some());
    bench.settle();

    assert!(bench.banner().reveals_child());
    assert!(bench
        .texts()
        .contains(&"You read further on another device.".to_owned()));
    assert_eq!(bench.adjustment().value(), value, "the view did not move");
}

#[gtk::test]
fn a_place_behind_the_person_is_nothing() {
    let (bench, row) = opened();
    bench.read_to(0.6);
    bench.tester.send_input(Input::Touched);

    bench.set_place_in_the_world(row.item.id, 0.3);
    bench.changed(row.item.id);
    bench.settle();

    assert!(bench.tester.model().banner.is_none());
}

#[gtk::test]
fn the_band_goes_when_the_person_reaches_the_place_it_offers() {
    let (bench, row) = opened();
    bench.read_to(0.2);
    bench.tester.send_input(Input::Touched);
    bench.set_place_in_the_world(row.item.id, 0.5);
    bench.changed(row.item.id);
    bench.wait_for("the band", |reader| reader.banner.is_some());

    bench.read_to(0.3);
    bench.tester.process_events();
    assert!(bench.tester.model().banner.is_some(), "not yet there");

    bench.read_to(0.55);
    bench.wait_for("the band to go", |reader| reader.banner.is_none());
}

#[gtk::test]
fn closing_the_band_keeps_it_away_for_that_place_and_a_further_one_brings_it_back() {
    let (bench, row) = opened();
    bench.read_to(0.1);
    bench.tester.send_input(Input::Touched);
    bench.set_place_in_the_world(row.item.id, 0.5);
    bench.changed(row.item.id);
    bench.wait_for("the band", |reader| reader.banner.is_some());

    bench.tester.send_input(Input::Dismiss);
    bench.settle();
    assert!(bench.tester.model().banner.is_none());

    bench.changed(row.item.id);
    bench.settle();
    assert!(
        bench.tester.model().banner.is_none(),
        "not for the same place"
    );

    bench.set_place_in_the_world(row.item.id, 0.8);
    bench.changed(row.item.id);
    bench.wait_for("the band again", |reader| reader.banner.is_some());
}

#[gtk::test]
fn go_there_takes_the_view_to_the_place_and_the_band_goes() {
    let (bench, row) = opened();
    bench.read_to(0.1);
    bench.tester.send_input(Input::Touched);
    bench.set_place_in_the_world(row.item.id, 0.6);
    bench.changed(row.item.id);
    bench.wait_for("the band", |reader| reader.banner.is_some());

    bench.tester.send_input(Input::GoThere);
    bench.settle();

    assert!((bench.place() - 0.6).abs() < 0.002, "{}", bench.place());
    assert!(bench.tester.model().banner.is_none());
    assert!(!bench.banner().reveals_child());
}

#[gtk::test]
fn the_two_buttons_of_the_band_have_names_and_are_wired() {
    let (bench, row) = opened();
    bench.read_to(0.1);
    bench.tester.send_input(Input::Touched);
    bench.set_place_in_the_world(row.item.id, 0.6);
    bench.changed(row.item.id);
    bench.wait_for("the band", |reader| reader.banner.is_some());
    let band = bench.banner();
    let buttons = find_all_descendants_by_type::<gtk::Button>(&band);

    let go = buttons
        .iter()
        .find(|button| button.label().as_deref() == Some("Go There"))
        .expect("Go There");
    let close = buttons
        .iter()
        .find(|button| button.icon_name().as_deref() == Some("window-close-symbolic"))
        .expect("the close button");
    // An icon alone has a name, which is also its tooltip.
    assert_eq!(close.tooltip_text().as_deref(), Some("Close"));
    assert!(gtk::test_accessible_has_property(
        close,
        gtk::AccessibleProperty::Label
    ));
    close.emit_clicked();
    bench.settle();
    assert!(bench.tester.model().banner.is_none());
    let _ = go;
}

#[gtk::test]
fn the_page_does_not_take_what_this_window_wrote_for_news() {
    let (bench, row) = opened();
    bench.read_to(1.0);
    bench.tester.send_input(Input::Touched);
    bench.tester.model().bridge.emit(bridge::Input::Finish);
    bench.tester.process_events();
    // The core says back the 1 that was written: it is no other device's.
    bench
        .tester
        .send_input(Input::Bridge(bridge::Output::Position {
            item: row.item.id,
            place: 1.0,
            seen: 1.0,
        }));
    bench.set_place_in_the_world(row.item.id, 1.0);
    bench.changed(row.item.id);
    bench.settle();

    assert!(bench.tester.model().banner.is_none());
}

#[gtk::test]
fn the_wheel_a_click_and_the_keys_that_read_are_the_person_touching_the_article() {
    let (bench, _row) = opened();
    assert!(!bench.tester.model().phone.is_touched());

    // A press on the text counts; a key that moves through it too.
    for controller in bench.scroller().observe_controllers().into_iter().flatten() {
        if let Some(press) = controller.downcast_ref::<gtk::GestureClick>() {
            if press.propagation_phase() == gtk::PropagationPhase::Capture && press.button() == 0 {
                press.emit_by_name::<()>("pressed", &[&1_i32, &10.0_f64, &10.0_f64]);
                break;
            }
        }
    }
    bench.tester.process_events();
    assert!(bench.tester.model().phone.is_touched());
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

fn open_id(item: ItemId) -> OpenItem {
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

#[gtk::test]
fn read_to_sixty_percent_close_and_open_again_in_the_same_place() {
    let fixture = Fixture::new();
    let core = fixture.core();
    let document = Document::new("long.md", long_markdown().as_bytes()).expect("a document");
    let Ok(lectern_core::facade::answer::Saved::New { item: id, .. }) =
        fixture.run(core.upload(document))
    else {
        panic!("the document was not saved");
    };
    let bench = Bench::over_real(fixture);

    bench.open(open_id(id));
    bench.wait_for_the_article();
    assert!(bench.place() < 0.01, "it opens at the start");
    assert!(
        stored(&bench, id).item.progress.is_none(),
        "opening is not reading"
    );

    // The person reads down to 60 % and goes elsewhere.
    bench.read_to(0.6);
    bench.tester.send_input(Input::Open(None));
    bench.wait_for("the position to be stored", |_| {
        stored(&bench, id).item.progress.is_some()
    });
    let row = stored(&bench, id);
    let progress = row.item.progress.expect("a place").percentage;
    assert!(
        (progress - 0.6).abs() < 0.003,
        "the text's share: {progress}"
    );
    assert!(row
        .item
        .seen
        .is_some_and(|seen| seen > progress && seen <= 0.99));

    // And opens it again: it is where it was left.
    bench.open(open_id(id));
    bench.wait_for_the_article();
    wait_for_frames(&bench.window, 3);
    assert!(
        (bench.place() - progress).abs() < 0.003,
        "back in the same place: {} and {progress}",
        bench.place()
    );
    // Going back in did not move the person, so nothing was written anew.
    let again = stored(&bench, id).item.progress.expect("a place");
    assert!((again.percentage - progress).abs() < 1e-9);
}

#[gtk::test]
fn an_article_that_was_never_open_in_this_run_opens_at_its_place() {
    let fixture = Fixture::new();
    let core = fixture.core();
    let document = Document::new("long.md", long_markdown().as_bytes()).expect("a document");
    let Ok(lectern_core::facade::answer::Saved::New { item: id, .. }) =
        fixture.run(core.upload(document))
    else {
        panic!("the document was not saved");
    };
    // The core has a place from another run, or another device.
    fixture
        .run(core.record_progress(
            id,
            Fraction::new(0.6).expect("a share"),
            Fraction::new(0.65).expect("a share"),
        ))
        .expect("stored");
    let bench = Bench::over_real(fixture);

    bench.open(open_id(id));
    bench.wait_for_the_article();
    wait_for_frames(&bench.window, 3);

    let place = bench.place();
    assert!((place - 0.6).abs() < 0.001, "the head is not text: {place}");
    let stored = stored(&bench, id).item.progress.expect("a place");
    assert!(
        (stored.percentage - 0.6).abs() < 1e-9,
        "opening is no reading"
    );
}

#[gtk::test]
fn read_to_the_end_and_close_writes_one_and_one() {
    let fixture = Fixture::new();
    let core = fixture.core();
    let document = Document::new("long.md", long_markdown().as_bytes()).expect("a document");
    let Ok(lectern_core::facade::answer::Saved::New { item: id, .. }) =
        fixture.run(core.upload(document))
    else {
        panic!("the document was not saved");
    };
    let bench = Bench::over_real(fixture);
    bench.open(open_id(id));
    bench.wait_for_the_article();

    // Space at the end of the text finishes the article.
    bench.read_to(1.0);
    bench.tester.model().bridge.emit(bridge::Input::Finish);
    bench.tester.send_input(Input::Open(None));
    bench.wait_for("the position to be stored", |_| {
        stored(&bench, id).item.progress.is_some()
    });

    let row = stored(&bench, id);
    assert_eq!(
        row.item.progress.map(|progress| progress.percentage),
        Some(1.0)
    );
    assert_eq!(row.item.seen, Some(1.0));
    // Opened again it is finished, and the header says so.
    bench.open(open_id(id));
    bench.wait_for_the_article();
    assert_eq!(bench.header_title().1, "Finished");
}

// --- With the list beside it --------------------------------------------------------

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
        let tester = ComponentTester::<Reader>::launch(Init {
            area: Area::ToRead,
            services: Services { core, toasts },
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
                self.list
                    .send_input(crate::list::Input::Action(Id::NextItem));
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

    /// The scrolled area that the window would give the keyboard to.
    fn scroller(&self) -> gtk::ScrolledWindow {
        scroller_of(self.page.tester.widget().upcast_ref()).expect("a scrolled area on screen")
    }
}

#[gtk::test]
fn j_and_k_in_the_article_change_it_and_the_keyboard_stays_so_that_space_goes_on_scrolling() {
    let beside = Beside::new();
    // The first article: nothing is chosen yet, and J starts at the first.
    beside.choose_the_first();
    beside.wait_for("the first article", |reader| {
        matches!(reader.content, Content::Article(_))
    });
    wait_for_frames(&beside.page.window, 2);
    // The person is in the article: the window gave the keyboard to its scrolled area.
    assert!(beside.scroller().grab_focus());
    assert!(beside.scroller().has_focus());
    assert!(beside.keyboard_in_the_page());

    // J again: the next one has no text, and the page that says so has its own
    // scrolled area; the keyboard goes with the page.
    beside
        .list
        .send_input(crate::list::Input::Action(Id::NextItem));
    beside.wait_for("the page of no text", |reader| {
        reader.content == Content::Unavailable
    });
    wait_for_frames(&beside.page.window, 3);
    assert!(
        beside.keyboard_in_the_page(),
        "J left the page: {:?} in {:?}",
        GtkWindowExt::focus(&beside.page.window),
        GtkWindowExt::focus(&beside.page.window).map(|w| w.css_classes())
    );
    assert!(
        beside.scroller().has_focus(),
        "and the keyboard has the area that scrolls"
    );

    // And back in a text: the keyboard is on the text's scrolled area, where
    // Space scrolls it.
    beside
        .list
        .send_input(crate::list::Input::Action(Id::NextItem));
    beside.wait_for("the next article", |reader| {
        matches!(reader.content, Content::Article(_))
    });
    wait_for_frames(&beside.page.window, 3);
    assert!(beside.keyboard_in_the_page());
    let area = beside.page.scroller();
    assert!(area.has_focus(), "Space goes on scrolling the new text");

    // K comes back the same way.
    beside
        .list
        .send_input(crate::list::Input::Action(Id::PreviousItem));
    beside.wait_for("the page of no text", |reader| {
        reader.content == Content::Unavailable
    });
    wait_for_frames(&beside.page.window, 3);
    assert!(beside.keyboard_in_the_page());
    assert!(beside.scroller().has_focus());
}

#[gtk::test]
fn a_keyboard_that_is_in_the_list_stays_in_the_list_when_the_page_changes() {
    let beside = Beside::new();
    beside.choose_the_first();
    beside.wait_for("the first article", |reader| {
        matches!(reader.content, Content::Article(_))
    });
    wait_for_frames(&beside.page.window, 2);
    // The keyboard is on a row; the page is not asked to take it.
    let in_the_list = GtkWindowExt::focus(&beside.page.window)
        .is_some_and(|focus| focus.is_ancestor(beside.list.widget()));
    assert!(in_the_list, "J in the list leaves the keyboard in the list");

    beside
        .list
        .send_input(crate::list::Input::Action(Id::NextItem));
    beside.wait_for("the page of no text", |reader| {
        reader.content == Content::Unavailable
    });
    wait_for_frames(&beside.page.window, 3);
    assert!(!beside.keyboard_in_the_page());
}

#[gtk::test]
fn the_title_is_said_with_the_keyboard_in_the_article_and_not_with_it_in_the_list() {
    ANNOUNCE.set(Duration::from_millis(60));
    let beside = Beside::new();
    beside.choose_the_first();
    beside.wait_for("the first article", |reader| {
        matches!(reader.content, Content::Article(_))
    });
    wait_for_frames(&beside.page.window, 2);
    let first = beside.page.tester.model().shown.expect("an article");
    assert!(
        !beside.keyboard_in_the_page(),
        "the keyboard is in the list"
    );

    // J, J: the third article is a text, and the list is read already.
    for _ in 0..2 {
        beside
            .list
            .send_input(crate::list::Input::Action(Id::NextItem));
    }
    beside.wait_for("another article", |reader| {
        matches!(reader.content, Content::Article(_)) && reader.shown != Some(first)
    });
    run_for(Duration::from_millis(300));
    beside.carry();
    assert_eq!(said_titles(), Vec::<String>::new());

    // The keyboard goes into the article; K, K comes back to the first.
    assert!(beside.scroller().grab_focus());
    for _ in 0..2 {
        beside
            .list
            .send_input(crate::list::Input::Action(Id::PreviousItem));
    }
    beside.wait_for("the first again", |reader| reader.shown == Some(first));
    wait_until("the title to be said", || {
        beside.carry();
        !said_titles().is_empty()
    });
    assert_eq!(said_titles(), [beside.page.header_title().0]);
}

// --- The keeper of the keyboard, on its own ------------------------------------------

/// A window with a button, and a body that holds a scrolled area.
fn body_with_a_scroller() -> (gtk::Window, gtk::Overlay, gtk::ScrolledWindow, gtk::Button) {
    start_application();
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&gtk::Label::new(Some("text"))));
    let body = gtk::Overlay::new();
    body.set_child(Some(&scroller));
    let button = gtk::Button::with_label("elsewhere");
    let panes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    panes.append(&button);
    panes.append(&body);
    let window = gtk::Window::builder().child(&panes).build();
    window.present();
    wait_until("the window", || window.is_mapped());
    (window, body, scroller, button)
}

/// Whether the window's keyboard is on `widget`, whether or not the window is
/// the one in use.
fn has(window: &gtk::Window, widget: &impl IsA<gtk::Widget>) -> bool {
    GtkWindowExt::focus(window).is_some_and(|focus| &focus == widget.upcast_ref::<gtk::Widget>())
}

#[gtk::test]
fn a_keyboard_that_rests_on_the_body_goes_to_the_scrolled_area_that_is_on_screen() {
    let (window, body, scroller, _button) = body_with_a_scroller();
    assert!(scroller.grab_focus());
    park(&body);
    assert!(has(&window, &body), "it rests while the page changes");

    wait_until("the scrolled area to have it", || has(&window, &scroller));
    assert!(!body.is_focusable(), "the body is no stop for Tab");
    drop(window);
}

#[gtk::test]
fn a_page_that_comes_late_gets_the_keyboard_when_it_comes() {
    let (window, body, scroller, _button) = body_with_a_scroller();
    assert!(scroller.grab_focus());
    park(&body);
    // The page that was there goes, and the new one is not there yet.
    scroller.set_visible(false);
    run_for(Duration::from_millis(60));
    assert!(has(&window, &body), "no page, no one to give it to");

    let page = gtk::ScrolledWindow::new();
    page.set_child(Some(&gtk::Label::new(Some("the next page"))));
    body.add_overlay(&page);
    wait_until("the new page to have it", || has(&window, &page));
    drop(window);
}

#[gtk::test]
fn a_keyboard_that_the_person_moved_in_the_meantime_is_not_taken_back() {
    let (window, body, scroller, button) = body_with_a_scroller();
    assert!(scroller.grab_focus());
    park(&body);

    assert!(button.grab_focus());
    run_for(Duration::from_millis(100));

    assert!(has(&window, &button));
    assert!(!has(&window, &scroller));
    drop(window);
}

#[gtk::test]
fn a_keyboard_that_is_not_in_the_body_is_not_parked_there() {
    let (window, body, _scroller, button) = body_with_a_scroller();
    assert!(button.grab_focus());

    park(&body);
    run_for(Duration::from_millis(100));

    assert!(has(&window, &button), "the list's keyboard is the list's");
    drop(window);
}

// --- The pieces of the head, one by one ------------------------------------------------

fn labels_of(widget: &impl IsA<gtk::Widget>) -> Vec<String> {
    find_all_descendants_by_type::<gtk::Label>(widget)
        .iter()
        .map(|label| label.text().to_string())
        .collect()
}

#[gtk::test]
fn the_line_after_a_paywalled_text_offers_the_page_only_when_there_is_one() {
    start_application();
    let mut row = bare_row();
    row.item.url = Some("https://example.org/a".to_owned());
    let tail = head::paywalled(&row);
    let button = find_all_descendants_by_type::<gtk::Button>(&tail)
        .into_iter()
        .next()
        .expect("a way to the page");
    assert_eq!(
        button.action_name().as_deref(),
        Some(Id::OpenInBrowser.detailed_name().as_str())
    );

    row.item.url = None;
    let tail = head::paywalled(&row);
    assert!(find_all_descendants_by_type::<gtk::Button>(&tail).is_empty());
    assert_eq!(labels_of(&tail).len(), 1, "the line stays");
}

#[gtk::test]
fn a_site_with_no_address_is_a_name_and_not_a_link() {
    start_application();
    let mut row = bare_row();
    row.item.domain = Some("notes.example.org".to_owned());
    row.item.url = None;
    let head = head::build(&row, &text_of("x", None));

    assert!(find_all_descendants_by_type::<gtk::Button>(&head).is_empty());
    assert!(labels_of(&head).contains(&"notes.example.org".to_owned()));
    assert!(find_descendant_by_css_class(&head, "reader-source").is_some());
}

#[gtk::test]
fn the_title_is_trimmed_and_a_blank_one_is_untitled() {
    start_application();
    let mut row = bare_row();
    let title_of = |row: &Row| {
        find_descendant_by_css_class(&head::build(row, &text_of("x", None)), "reader-title")
            .and_downcast::<gtk::Label>()
            .expect("the title")
            .text()
            .to_string()
    };
    row.item.title = Some("  A title with room around  ".to_owned());
    assert_eq!(title_of(&row), "A title with room around");
    row.item.title = Some("   ".to_owned());
    assert_eq!(title_of(&row), "Untitled");
    row.item.title = None;
    assert_eq!(title_of(&row), "Untitled");
}

#[gtk::test]
fn the_date_is_the_one_of_the_page_and_the_day_it_was_saved_when_the_page_has_none() {
    start_application();
    let mut row = bare_row();
    let date_of = |row: &Row| {
        find_descendant_by_css_class(&head::build(row, &text_of("x", None)), "reader-date")
            .and_downcast::<gtk::Label>()
            .expect("the date")
            .text()
            .to_string()
    };
    row.item.saved_at = jiff::Timestamp::now();
    row.item.published_at = None;
    let saved = date_of(&row);
    assert_eq!(saved, "Today");

    row.item.published_at =
        Some(jiff::Timestamp::now() - jiff::SignedDuration::from_hours(24 * 400));
    assert_ne!(date_of(&row), saved, "the day of the page counts");
}

#[gtk::test]
fn an_older_date_is_the_month_and_the_day_as_in_the_row_of_the_list() {
    start_application();
    let mut row = bare_row();
    let date_of = |row: &Row| {
        find_descendant_by_css_class(&head::build(row, &text_of("x", None)), "reader-date")
            .and_downcast::<gtk::Label>()
            .expect("the date")
            .text()
            .to_string()
    };
    row.item.published_at = None;
    // Twenty-five days ago: "Nov 25", not "3 weeks ago".
    let then = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(24 * 25);
    row.item.saved_at = then;
    let text = then.strftime("%b %-d").to_string();
    let with_year = then.strftime("%b %-d, %Y").to_string();
    let shown = date_of(&row);
    assert!(shown == text || shown == with_year, "{shown}");
    assert!(!shown.contains("ago"), "{shown}");
}

#[test]
fn the_tile_has_the_first_letter_of_the_site_in_capitals() {
    assert_eq!(head::initial_of("slow.example.org"), "S");
    assert_eq!(head::initial_of("--éclair.example"), "É");
    assert_eq!(head::initial_of("..."), "");
}

#[test]
fn the_color_of_a_site_is_always_the_same_one_and_one_of_the_eight() {
    let sites: Vec<String> = (0..300).map(|n| format!("site-{n}.example.org")).collect();
    let colors: Vec<usize> = sites.iter().map(|site| head::tile_color(site)).collect();
    assert!(colors.iter().all(|color| *color < 8), "{colors:?}");
    let mut seen = colors.clone();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 8, "the eight are all used");
    assert_eq!(
        head::tile_color("slow.example.org"),
        head::tile_color("slow.example.org")
    );
}

#[gtk::test]
fn a_sheet_with_nothing_in_it_measures_nothing() {
    start_application();
    let clamp = adw::Clamp::new();
    let viewport = gtk::Viewport::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    viewport.set_child(Some(&clamp));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&viewport));

    let sheet = Sheet::around(&scroller).expect("the sheet of a bridge");

    assert_eq!(sheet.measure(), None);
    assert_eq!(sheet.place(), None);
}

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
fn the_text_that_was_asked_for_before_nothing_was_chosen_is_not_shown() {
    WAIT.set(Duration::from_secs(30));
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let gate = bench.script.on.text.hold();

    bench.open(open_item(&row));
    bench.wait_for("the ask", |_| gate.arrived() == 1);
    bench.open_nothing();
    assert!(gate.answer(ArticleText::Ready(text_of(&long_markdown(), None))));
    run_for(Duration::from_millis(150));
    bench.settle();

    assert_eq!(bench.tester.model().content, Content::Nothing);
    assert_eq!(bench.page(), "nothing");
    assert!(!bench.scroller().is_visible());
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
fn the_window_finds_the_article_at_every_width_and_none_of_the_pages_without_one() {
    use crate::window::focus::scroller_of as the_window_finds;

    WAIT.set(Duration::from_millis(20));
    let fixture = Fixture::with_library();
    let (row, other) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::NOT_DOWNLOADED),
    );
    let bench = Bench::new(fixture);
    let found = |bench: &Bench| {
        bench
            .tester
            .widget()
            .content()
            .and_then(|content| the_window_finds(&content))
    };

    for (width, height, layout) in [
        (1400, 900, Layout::Split),
        (1024, 768, Layout::Split),
        (400, 800, Layout::Pages),
    ] {
        crate::testing::display::resize(&bench.window, width, height);
        bench.tester.send_input(Input::Layout(layout));
        bench.settle();

        // Nothing is open: a page that says so, and it is not the article.
        bench.open_nothing();
        bench.settle();
        assert_eq!(found(&bench), None, "nothing open at {width}");

        bench.script.on.text.answer(ArticleText::NotDownloaded);
        bench.open(open_item(&other));
        bench.wait_for("the page", |reader| {
            reader.content == Content::NotDownloaded
        });
        bench.settle();
        assert_eq!(found(&bench), None, "not downloaded at {width}");

        let gate = bench.script.on.text.hold();
        bench.open(open_item(&row));
        bench.wait_for("the page that waits", |reader| {
            reader.content == Content::Downloading
        });
        bench.settle();
        assert_eq!(found(&bench), None, "downloading at {width}");

        assert!(gate.answer(ArticleText::Ready(text_of(&long_markdown(), None))));
        bench.wait_for_the_article();
        assert_eq!(
            found(&bench),
            Some(bench.scroller()),
            "the article at {width}"
        );
        bench.script.on.text.unscript();
        bench
            .script
            .on
            .text
            .answer_with(|_| Ok(ArticleText::Ready(text_of(&long_markdown(), Some(2_380)))));
    }
}

#[gtk::test]
fn an_article_entered_before_it_came_gets_the_keyboard_when_the_text_arrives() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let (core, script) = fixture.scripted();
    start_application();
    let (toasts, notices) = Notices::collect();
    let tester = ComponentTester::<Reader>::launch(Init {
        area: Area::ToRead,
        services: Services { core, toasts },
    });
    let app = adw::ApplicationWindow::new(&start_application());
    app.set_default_size(900, 700);
    app.set_content(Some(tester.widget()));
    app.present();
    let bench = Bench {
        tester,
        window: app.clone().upcast(),
        script,
        notices,
        fixture,
    };
    wait_until("the window", || bench.window.is_mapped());
    let gate = bench.script.on.text.hold();
    bench.open(open_item(&row));
    bench.wait_for("the ask", |_| gate.arrived() == 1);

    // Enter: the window waits for the article that is not here yet.
    crate::window::focus::into_the_article_when_it_comes(&app, bench.tester.widget());
    run_for(Duration::from_millis(200));
    assert!(gate.answer(ArticleText::Ready(text_of(&long_markdown(), None))));
    bench.wait_for_the_article();

    wait_until("the keyboard on the article", || {
        bench.tester.process_events();
        has(&bench.window, &bench.scroller())
    });
}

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
    bench.wait_for_the_article();
    assert_eq!(bench.script.on.text.times(), asked + 1);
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
fn a_new_title_reaches_the_header_the_head_and_the_window_but_a_new_place_changes_no_head() {
    let (bench, row) = opened();
    let _ = bench.outputs();
    let title_label = || {
        find_descendant_by_css_class(bench.tester.widget(), "reader-title")
            .and_downcast::<gtk::Label>()
            .expect("the title of the head")
    };
    let before = title_label();

    // A new place changes nothing of the head: the same widgets stay.
    bench.set_place_in_the_world(row.item.id, 0.01);
    bench.changed(row.item.id);
    bench.settle();
    assert_eq!(title_label(), before, "the head was not built again");

    // A new title does.
    change_the_world(&bench, row.item.id, |row| {
        row.item.title = Some("A new title".to_owned());
    });
    bench.changed(row.item.id);
    bench.wait_for("the head", |_| title_label().text() == "A new title");
    assert_eq!(bench.header_title().0, "A new title");
    assert!(bench
        .outputs()
        .iter()
        .any(|output| matches!(output, Output::Titled(title) if title == "A new title")));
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
fn a_place_from_another_device_on_a_page_with_no_text_is_not_offered() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::NO_TEXT_TO_SHOW);
    let bench = Bench::new(fixture);
    bench.script.on.text.answer(ArticleText::Unavailable);
    bench.open(open_item(&row));
    bench.wait_for("the page", |reader| reader.content == Content::Unavailable);
    bench.tester.send_input(Input::Touched);

    bench.set_place_in_the_world(row.item.id, 0.7);
    bench.changed(row.item.id);
    bench.settle();

    assert!(bench.tester.model().banner.is_none());
}

#[gtk::test]
fn an_article_that_went_to_the_place_by_itself_is_not_taken_there_again() {
    let (bench, row) = opened();
    bench.set_place_in_the_world(row.item.id, 0.7);
    bench.changed(row.item.id);
    bench.wait_for("the view to go", |_| bench.adjustment().value() > 10.0);
    // The view is moved by the program, not by the person (so nothing touched).
    bench.read_to(0.3);

    bench.changed(row.item.id);
    bench.settle();

    assert!(
        (bench.place() - 0.3).abs() < 0.01,
        "the same place is not news twice: {}",
        bench.place()
    );
}

#[gtk::test]
fn what_this_window_wrote_for_another_article_is_not_taken_for_its_own_echo() {
    let (bench, row) = opened();
    let other = bench.fixture.row(sample::FAVORITE_ON_THE_WAY);
    // The other one was on the page before: its sheet is known.
    bench.open(open_item(&other));
    bench.wait_for("the other", |reader| reader.shown == Some(other.item.id));
    bench.wait_for_the_article();
    bench.open(open_item(&row));
    bench.wait_for("the first again", |reader| {
        reader.shown == Some(row.item.id)
    });
    bench.wait_for_the_article();
    let sheet = bench
        .tester
        .model()
        .known(other.item.id)
        .expect("a sheet that was seen");
    let share = sheet.in_text(0.5);
    bench
        .tester
        .send_input(Input::Bridge(bridge::Output::Position {
            item: other.item.id,
            place: 0.5,
            seen: 0.5,
        }));
    bench.settle();

    // The place of the open article is the same number, from the phone.
    bench.set_place_in_the_world(row.item.id, share);
    bench.changed(row.item.id);
    bench.wait_for("the view to go", |_| bench.adjustment().value() > 10.0);
}

#[gtk::test]
fn a_write_that_works_does_not_forget_one_that_failed_for_another_article() {
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    both_have_been_open(&bench, &first, &second);
    let failure = || FacadeError::Library(LibraryError::Sqlite { code: 13 });
    // The first write fails, and so does its retry, when the second one comes.
    bench.script.on.record_progress.fail(failure());
    bench.script.on.record_progress.fail(failure());
    let said = |item: ItemId, place: f64| {
        bench
            .tester
            .send_input(Input::Bridge(bridge::Output::Position {
                item,
                place,
                seen: place,
            }));
    };
    said(first.item.id, 0.2);
    bench.wait_for("the failure", |reader| !reader.unsaved.is_empty());

    said(second.item.id, 0.4);
    bench.wait_for("the three writes", |_| {
        bench.script.on.record_progress.times() == 3
    });
    run_for(Duration::from_millis(100));
    bench.tester.process_events();

    assert_eq!(unsaved(&bench), [(first.item.id, 1)]);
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

#[gtk::test]
fn the_keyboard_stays_on_the_article_when_what_changes_is_not_the_page() {
    let (bench, _row) = opened();
    wait_until("the window in use", || bench.window.is_active());
    assert!(bench.scroller().grab_focus());
    bench.settle();
    // Counts the times that the body of the page has the keyboard, even for a
    // moment: it rests there only while one page gives way to another.
    let rested = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let body = bench.tester.model().body.clone();
    body.connect_has_focus_notify({
        let rested = rested.clone();
        move |body| {
            if body.has_focus() {
                rested.set(rested.get() + 1);
            }
        }
    });

    bench.tester.send_input(Input::Scrolled);
    bench.tester.send_input(Input::ListEmpty(false));
    bench.tester.process_events();
    run_for(Duration::from_millis(100));

    assert_eq!(rested.get(), 0, "it did not move");
    assert!(has(&bench.window, &bench.scroller()));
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
fn the_row_of_the_article_before_never_lands_on_the_one_that_is_open() {
    let (bench, first, second) = two();
    let rows = bench.script.on.item.hold();
    bench.changed(first.item.id);
    bench.wait_for("the refresh to ask", |_| rows.arrived() == 1);
    bench.script.on.item.unscript();

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    bench.wait_for_the_article();
    let before = bench.place();
    let mut late = first.clone();
    late.item.progress = Some(Progress {
        percentage: 0.7,
        timestamp: jiff::Timestamp::from_second(9).expect("a time"),
    });
    assert!(rows.answer(late));
    run_for(Duration::from_millis(100));
    bench.settle();

    assert_eq!(bench.header_title().0, sample::FAVORITE_ON_THE_WAY);
    assert!(
        (bench.place() - before).abs() < 0.001,
        "{before} then {}",
        bench.place()
    );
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

#[gtk::test]
fn j_and_then_k_leave_the_article_where_the_person_was() {
    WAIT.set(Duration::from_secs(30));
    let (bench, first, second) = two();
    bench.read_to(0.5);
    let gate = bench.script.on.text.hold();

    // The second has not come yet when the person goes back to the first.
    bench.open(open_item(&second));
    bench.wait_for("the second to ask", |_| gate.arrived() == 1);
    bench.open(open_item(&first));
    assert!(gate.answer(ArticleText::Unavailable));
    run_for(Duration::from_millis(100));
    bench.settle();

    assert_eq!(bench.tester.model().shown, Some(first.item.id));
    assert!((bench.place() - 0.5).abs() < 0.001, "{}", bench.place());
}

#[gtk::test]
fn the_place_that_is_being_written_wins_over_the_row_that_was_read_before_it() {
    let (bench, first, second) = two();
    let _writes = bench.script.on.record_progress.hold();
    bench.read_to(0.5);
    bench.open(open_item(&second));
    bench.wait_for("the place to be on its way", |_| {
        bench.script.on.record_progress.times() == 1
    });

    // The core still says the old place.
    bench.open(open_item(&first));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    bench.wait_for_the_article();

    assert!((bench.place() - 0.5).abs() < 0.001, "{}", bench.place());
}

#[gtk::test]
fn an_article_passed_by_while_it_was_built_opens_at_its_place() {
    let (bench, _, _) = two();
    let third = bench.fixture.row(sample::NO_TEXT_TO_SHOW);
    let long = (0..8)
        .map(|_| long_markdown())
        .collect::<Vec<_>>()
        .join("\n\n");
    bench
        .script
        .on
        .text
        .answer_with(move |_| Ok(ArticleText::Ready(text_of(&long, Some(2_380)))));
    bench.set_place_in_the_world(third.item.id, 0.1);
    bench.open(open_item(&third));
    bench.wait_for("it to come", |reader| reader.shown == Some(third.item.id));
    bench.open_nothing();

    bench.open(open_item(&third));
    bench.wait_for("its place", |reader| {
        reader
            .sheet
            .as_ref()
            .and_then(Sheet::place)
            .is_some_and(|place| (place - 0.1).abs() < 0.001)
    });
}

#[gtk::test]
fn a_place_that_the_phone_brings_while_the_text_is_built_is_not_lost() {
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench.open(open_item(&row));
    bench.wait_for("it to come", |reader| reader.shown == Some(row.item.id));
    bench.set_place_in_the_world(row.item.id, 0.7);
    bench.changed(row.item.id);

    bench.wait_for("the place of the phone", |reader| {
        reader
            .sheet
            .as_ref()
            .and_then(Sheet::place)
            .is_some_and(|place| (place - 0.7).abs() < 0.001)
    });
}

#[gtk::test]
fn an_article_that_the_phone_finished_is_not_written_as_unfinished() {
    let (bench, first, _) = two();
    bench.set_place_in_the_world(first.item.id, 1.0);
    bench.changed(first.item.id);
    bench.wait_for("the view to go", |_| bench.adjustment().value() > 10.0);
    bench.open_nothing();
    bench.settle();

    assert_eq!(bench.script.on.record_progress.asked(), []);
}

#[gtk::test]
fn a_change_that_comes_while_the_text_downloads_is_not_lost() {
    WAIT.set(Duration::from_millis(30));
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let gate = bench.script.on.text.hold();
    bench.open(open_item(&row));
    bench.wait_for("the page that waits", |_| {
        bench.header_title().0 == sample::PLAIN
    });

    change_the_world(&bench, row.item.id, |row| {
        row.item.title = Some("A new title".to_owned());
    });
    bench.set_place_in_the_world(row.item.id, 0.6);
    bench.changed(row.item.id);
    // The page that waits names the article by what the core says now.
    bench.wait_for("the new title on the page that waits", |_| {
        bench.header_title().0 == "A new title"
    });
    assert!(gate.answer(ArticleText::Ready(text_of(&long_markdown(), None))));
    bench.wait_for_the_article();

    assert_eq!(bench.header_title().0, "A new title");
    assert!((bench.place() - 0.6).abs() < 0.001, "{}", bench.place());
}

#[gtk::test]
fn a_window_that_changes_its_width_keeps_the_line_at_the_top() {
    let (bench, _, _) = two();
    crate::testing::display::resize(&bench.window, 1000, 700);
    bench.settle();
    bench.read_to(0.3);
    run_for(Duration::from_millis(50));

    crate::testing::display::resize(&bench.window, 400, 700);
    run_for(Duration::from_millis(200));
    bench.settle();

    // All the paragraphs are alike, so the share of the text is the line. With
    // the head counted as text it moved five lines.
    assert!((bench.place() - 0.3).abs() < 0.0015, "{}", bench.place());
}

#[gtk::test]
fn tab_which_moves_the_view_to_a_link_is_the_person_touching_the_article() {
    let (bench, _, _) = two();
    wait_until("the window in use", || bench.window.is_active());
    assert!(bench.scroller().grab_focus());
    assert!(!bench.tester.model().phone.is_touched());

    crate::testing::display::press(gtk::gdk::Key::Tab, gtk::gdk::ModifierType::empty());

    bench.wait_for("the touch", |reader| reader.phone.is_touched());
}

#[gtk::test]
fn shift_tab_is_the_person_touching_the_article_too() {
    let (bench, _, _) = two();
    wait_until("the window in use", || bench.window.is_active());
    assert!(bench.scroller().grab_focus());
    assert!(!bench.tester.model().phone.is_touched());

    crate::testing::display::press(
        gtk::gdk::Key::ISO_Left_Tab,
        gtk::gdk::ModifierType::SHIFT_MASK,
    );

    bench.wait_for("the touch", |reader| reader.phone.is_touched());
}

#[gtk::test]
fn the_head_says_the_description_under_the_title_and_leaves_no_gap_without_one() {
    let (bench, first, _) = two();
    let dek = || find_descendant_by_css_class(bench.tester.widget(), "reader-dek");
    assert!(dek().is_none());

    change_the_world(&bench, first.item.id, |row| {
        row.item.description = Some("  What <b>the page</b> says of itself.  ".to_owned());
    });
    bench.changed(first.item.id);
    bench.wait_for("the description", |_| dek().is_some());

    let label = dek().and_downcast::<gtk::Label>().expect("a label");
    assert_eq!(label.text(), "What <b>the page</b> says of itself.");
    assert!(!label.uses_markup(), "what the page says is never markup");
    assert!(label.wraps(), "a long description goes on the next line");

    // One that says nothing leaves no gap.
    change_the_world(&bench, first.item.id, |row| {
        row.item.description = Some("   ".to_owned());
    });
    bench.changed(first.item.id);
    bench.wait_for("no description", |_| dek().is_none());
}

#[gtk::test]
fn a_screen_reader_hears_the_title_as_a_heading_and_as_the_name_of_the_text() {
    let (bench, _, _) = two();
    let title = find_descendant_by_css_class(bench.tester.widget(), "reader-title")
        .expect("the title of the head");
    assert_eq!(title.accessible_role(), gtk::AccessibleRole::Heading);
    assert!(gtk::test_accessible_has_property(
        &title,
        gtk::AccessibleProperty::Level
    ));
    assert!(gtk::test_accessible_has_property(
        &bench.scroller(),
        gtk::AccessibleProperty::Label
    ));
}

// --- Every answer says which article it is about ------------------------------------

/// A write of the place of `item`, as the page sends it.
fn saved(item: ItemId, place: f64, serial: u64) -> Saved {
    Saved {
        item,
        place: Fraction::new(place).expect("a share"),
        seen: Fraction::new(place).expect("a share"),
        serial,
    }
}

/// The writes that wait to be tried again, with their serials.
fn unsaved(bench: &Bench) -> Vec<(ItemId, u64)> {
    let reader = bench.tester.model();
    let kept = reader.unsaved.iter();
    kept.map(|saved| (saved.item, saved.serial)).collect()
}

fn write_failure() -> FacadeError {
    FacadeError::Library(LibraryError::Sqlite { code: 13 })
}

#[gtk::test]
fn a_row_for_another_article_is_dropped_whatever_its_ticket_says() {
    let (bench, _, second) = two();
    let ticket = bench.tester.model().refreshed.ask();
    let mut late = second.clone();
    late.item.title = Some("Not this page".to_owned());
    late.item.progress = Some(Progress {
        percentage: 0.9,
        timestamp: jiff::Timestamp::from_second(9).expect("a time"),
    });

    bench.tester.send_input(Input::Refreshed(
        ticket,
        second.item.id,
        Box::new(Ok(late.clone())),
    ));
    bench.settle();

    assert_eq!(bench.header_title().0, sample::PLAIN);
    assert!(!bench.banner().reveals_child());

    // And a row that says another article than the one it was asked for.
    let ticket = bench.tester.model().refreshed.ask();
    let open = bench.tester.model().item.expect("an article").id;
    bench
        .tester
        .send_input(Input::Refreshed(ticket, open, Box::new(Ok(late))));
    bench.settle();
    assert_eq!(bench.header_title().0, sample::PLAIN);
}

#[gtk::test]
fn a_failure_that_comes_after_a_newer_write_of_the_article_is_not_tried_again() {
    let (bench, first, second) = two();
    let said = |place: f64| {
        bench
            .tester
            .send_input(Input::Bridge(bridge::Output::Position {
                item: first.item.id,
                place,
                seen: place,
            }));
    };
    let writes = bench.script.on.record_progress.hold();
    said(0.2);
    said(0.4);
    bench.wait_for("two writes", |_| writes.arrived() == 2);

    // The older one fails while the newer is still on its way.
    assert!(writes.fail(write_failure()));
    bench.settle();
    assert!(bench.tester.model().unsaved.is_empty());

    // And when the newer is answered first, the failure of the older is as old.
    let item = first.item.id;
    bench
        .tester
        .send_input(Input::Recorded(saved(item, 0.8, 9), Ok(())));
    bench
        .tester
        .send_input(Input::Recorded(saved(item, 0.6, 8), Err(write_failure())));
    bench.settle();
    assert!(bench.tester.model().unsaved.is_empty());

    // One that is the newest known still waits for its retry.
    bench
        .tester
        .send_input(Input::Recorded(saved(item, 0.9, 10), Err(write_failure())));
    bench.settle();
    assert_eq!(unsaved(&bench), [(item, 10)]);

    // What another article got is no reason to forget it.
    let other = second.item.id;
    bench
        .tester
        .send_input(Input::Recorded(saved(other, 0.1, 3), Err(write_failure())));
    bench.settle();
    assert_eq!(unsaved(&bench), [(item, 10), (other, 3)]);

    // And there is one for each article: the last.
    bench
        .tester
        .send_input(Input::Recorded(saved(item, 0.95, 12), Err(write_failure())));
    bench.settle();
    assert_eq!(unsaved(&bench), [(other, 3), (item, 12)]);
}

#[gtk::test]
fn the_position_of_an_article_that_left_with_no_known_sheet_is_not_written() {
    let (bench, _, second) = two();
    bench
        .tester
        .send_input(Input::Bridge(bridge::Output::Position {
            item: second.item.id,
            place: 0.5,
            seen: 0.5,
        }));
    bench.settle();
    assert_eq!(bench.script.on.record_progress.times(), 0);

    // One that is finished says so with no sheet at all.
    bench
        .tester
        .send_input(Input::Bridge(bridge::Output::Position {
            item: second.item.id,
            place: 1.0,
            seen: 1.0,
        }));
    bench.wait_for("the write", |_| {
        bench.script.on.record_progress.times() == 1
    });
}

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

fn said_titles() -> Vec<String> {
    crate::status::announce::said()
        .into_iter()
        .map(|(words, _)| words)
        .collect()
}

#[gtk::test]
fn j_and_k_inside_the_article_say_the_title_of_the_new_one_once() {
    ANNOUNCE.set(Duration::from_millis(60));
    let (bench, _, second) = two();
    assert!(bench.scroller().grab_focus());
    run_for(Duration::from_millis(150));
    bench.settle();
    let before = said_titles().len();

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    wait_until("the title to be said", || {
        bench.tester.process_events();
        said_titles().len() > before
    });
    run_for(Duration::from_millis(200));
    bench.settle();

    assert_eq!(said_titles()[before..], [sample::FAVORITE_ON_THE_WAY]);
}

#[gtk::test]
fn an_article_that_passes_by_is_not_said() {
    ANNOUNCE.set(Duration::from_millis(250));
    let (bench, first, second) = two();
    assert!(bench.scroller().grab_focus());
    run_for(Duration::from_millis(400));
    bench.settle();
    let before = said_titles().len();

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    bench.open(open_item(&first));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    run_for(Duration::from_millis(600));
    bench.settle();

    assert_eq!(said_titles()[before..], [sample::PLAIN]);
}

#[gtk::test]
fn with_the_keyboard_in_the_header_the_title_is_not_said() {
    ANNOUNCE.set(Duration::from_millis(40));
    let (bench, _, second) = two();
    let before = said_titles().len();
    // The keyboard is on a button of the header, outside the text.
    let button = find_all_descendants_by_type::<gtk::Button>(bench.tester.widget())
        .into_iter()
        .find(|button| button.is_sensitive() && button.is_mapped() && button.is_focusable())
        .expect("a button");
    assert!(button.grab_focus());

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    run_for(Duration::from_millis(300));
    bench.settle();

    assert_eq!(said_titles()[before..], Vec::<String>::new());
}

// --- The end of a text --------------------------------------------------------------------

#[gtk::test]
fn a_short_article_that_fits_the_page_is_finished_after_five_seconds_in_sight() {
    bridge::set_timing(Duration::from_millis(30), Duration::from_millis(250));
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    bench
        .script
        .on
        .text
        .answer(ArticleText::Ready(text_of("Short.", Some(1))));
    bench.open(open_item(&row));
    bench.wait_for("the article", |reader| {
        matches!(reader.content, Content::Article(_))
    });
    bench.settle();
    assert!(bench.adjustment().upper() <= bench.adjustment().page_size() + 1.0);
    assert_eq!(bench.script.on.record_progress.times(), 0, "not at once");

    bench.wait_for("the write", |_| {
        bench.script.on.record_progress.times() >= 1
    });
    let (_, place, seen) = bench
        .script
        .on
        .record_progress
        .last_asked()
        .expect("a write");
    assert_eq!((place.get(), seen.get()), (1.0, 1.0));
}

#[gtk::test]
fn an_article_cut_by_a_paywall_is_finished_at_its_end() {
    bridge::set_timing(Duration::from_millis(30), Duration::from_millis(250));
    let fixture = Fixture::with_library();
    let row = fixture.row(sample::PLAIN);
    let bench = Bench::new(fixture);
    let mut text = text_of(&long_markdown(), None);
    text.paywalled = true;
    bench.script.on.text.answer(ArticleText::Ready(text));
    bench.open(open_item(&row));
    bench.wait_for_the_article();

    let adjustment = bench.adjustment();
    adjustment.set_value(adjustment.upper() - adjustment.page_size());
    bench.wait_for("the write", |_| {
        bench
            .script
            .on
            .record_progress
            .last_asked()
            .is_some_and(|(_, place, seen)| place.get() >= 1.0 && seen.get() >= 1.0)
    });
}

// --- More of the answers that come back, each for its own article ---------------------

fn said_at(bench: &Bench, item: ItemId, place: f64) {
    bench
        .tester
        .send_input(Input::Bridge(bridge::Output::Position {
            item,
            place,
            seen: place,
        }));
}

#[gtk::test]
fn of_two_writes_still_on_their_way_the_newer_is_the_place_when_the_article_opens_again() {
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    both_have_been_open(&bench, &first, &second);
    bench.open(open_item(&first));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    bench.wait_for_the_article();
    let writes = bench.script.on.record_progress.hold();
    said_at(&bench, first.item.id, 0.2);
    said_at(&bench, first.item.id, 0.6);
    bench.wait_for("both writes", |_| writes.arrived() == 2);
    let asked = bench.script.on.record_progress.asked();
    let newest = asked[1].1.get();
    assert!(newest - asked[0].1.get() > 0.1);

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    bench.open(open_item(&first));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    bench.wait_for_the_article();

    assert!(
        (bench.place() - newest).abs() < 0.01,
        "{} and {newest}",
        bench.place()
    );
}

#[gtk::test]
fn a_write_that_failed_is_the_place_when_the_article_opens_again() {
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    both_have_been_open(&bench, &first, &second);
    bench.open(open_item(&first));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    bench.wait_for_the_article();
    bench.script.on.record_progress.fail(write_failure());
    said_at(&bench, first.item.id, 0.5);
    bench.wait_for("the failure", |reader| !reader.unsaved.is_empty());
    let kept = bench.tester.model().unsaved[0].place.get();
    bench.script.on.record_progress.unscript();

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    bench.open(open_item(&first));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    bench.wait_for_the_article();

    assert!(
        (bench.place() - kept).abs() < 0.01,
        "{} and {kept}",
        bench.place()
    );
}

#[gtk::test]
fn a_write_that_was_answered_is_no_longer_the_place_the_core_has_not_said() {
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    both_have_been_open(&bench, &first, &second);
    bench.open(open_item(&first));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    bench.wait_for_the_article();
    said_at(&bench, first.item.id, 0.3);
    bench.wait_for("the write, answered", |reader| {
        bench.script.on.record_progress.times() == 1 && reader.writing.is_empty()
    });

    // The phone read further since, and the core says so.
    bench.set_place_in_the_world(first.item.id, 0.8);
    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    bench.open(open_item(&first));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    bench.wait_for_the_article();

    assert!((bench.place() - 0.8).abs() < 0.01, "{}", bench.place());
}

#[gtk::test]
fn a_place_written_while_the_article_opens_again_is_the_place_it_opens_at() {
    WAIT.set(Duration::from_secs(30));
    let fixture = Fixture::with_library();
    let (first, second) = (
        fixture.row(sample::PLAIN),
        fixture.row(sample::FAVORITE_ON_THE_WAY),
    );
    let bench = Bench::new(fixture);
    both_have_been_open(&bench, &first, &second);
    let rows = bench.script.on.item.hold();

    // The row of the first is on its way when what the bridge said as it left
    // comes: the row may be older than that.
    bench.open(open_item(&first));
    bench.wait_for("the row to be asked", |_| rows.arrived() == 2);
    let share = bench
        .tester
        .model()
        .known(first.item.id)
        .expect("a sheet")
        .in_text(0.5);
    said_at(&bench, first.item.id, 0.5);
    bench.settle();
    assert!(rows.answer(first.clone()));
    assert!(rows.answer(first.clone()));
    bench.wait_for("the first", |reader| reader.shown == Some(first.item.id));
    bench.wait_for_the_article();

    assert!(
        (bench.place() - share).abs() < 0.01,
        "{} and {share}",
        bench.place()
    );
}

#[gtk::test]
fn the_failure_of_an_older_write_does_not_replace_a_newer_one_that_failed() {
    let (bench, first, _) = two();
    let item = first.item.id;
    bench
        .tester
        .send_input(Input::Recorded(saved(item, 0.8, 5), Err(write_failure())));
    bench
        .tester
        .send_input(Input::Recorded(saved(item, 0.4, 3), Err(write_failure())));
    bench.settle();

    assert_eq!(unsaved(&bench), [(item, 5)]);
}

#[gtk::test]
fn an_answer_that_worked_for_an_older_write_does_not_make_a_newer_failure_old() {
    let (bench, first, _) = two();
    let item = first.item.id;
    bench
        .tester
        .send_input(Input::Recorded(saved(item, 0.8, 20), Ok(())));
    bench
        .tester
        .send_input(Input::Recorded(saved(item, 0.5, 15), Ok(())));
    // Newer than the second answer, older than the first: it is old all the same.
    bench
        .tester
        .send_input(Input::Recorded(saved(item, 0.6, 18), Err(write_failure())));
    bench.settle();

    assert!(bench.tester.model().unsaved.is_empty());
}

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

#[gtk::test]
fn a_band_that_was_for_the_article_before_does_not_stay_for_the_next() {
    let (bench, first) = opened();
    let second = bench.fixture.row(sample::FAVORITE_ON_THE_WAY);
    bench.read_to(0.1);
    bench.tester.send_input(Input::Touched);
    bench.set_place_in_the_world(first.item.id, 0.7);
    bench.changed(first.item.id);
    bench.wait_for("the band", |reader| reader.banner.is_some());

    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    bench.wait_for_the_article();

    assert!(bench.tester.model().banner.is_none());

    // And a page with no article has no band and has not been touched.
    bench.read_to(0.1);
    bench.tester.send_input(Input::Touched);
    bench.wait_for("the touch", |reader| reader.phone.is_touched());
    bench.open_nothing();
    bench.wait_for("nothing", |reader| reader.content == Content::Nothing);
    assert!(!bench.tester.model().phone.is_touched());
}

// --- What the screen reader is told, in the order of the keys ------------------------

#[gtk::test]
fn k_after_j_names_the_article_that_never_left_once_and_does_not_open_it_again() {
    WAIT.set(Duration::from_secs(30));
    ANNOUNCE.set(Duration::from_millis(250));
    let (bench, first, second) = two();
    assert!(bench.scroller().grab_focus());
    run_for(Duration::from_millis(500));
    bench.settle();
    let (before, asked) = (said_titles().len(), bench.script.on.text.times());
    let gate = bench.script.on.text.hold();

    // J, K, J, K: the second never comes, and the first never leaves.
    for _ in 0..2 {
        bench.open(open_item(&second));
        bench.wait_for("the ask", |_| gate.arrived() >= 1);
        bench.open(open_item(&first));
    }
    run_for(Duration::from_millis(600));
    bench.settle();

    assert_eq!(said_titles()[before..], [sample::PLAIN]);
    assert_eq!(
        bench.script.on.text.times(),
        asked + 2,
        "only the second was asked for, twice, and never the first"
    );
}

#[gtk::test]
fn an_article_that_is_being_left_is_not_said_while_the_next_comes() {
    WAIT.set(Duration::from_secs(30));
    ANNOUNCE.set(Duration::from_millis(150));
    let (bench, first, second) = two();
    assert!(bench.scroller().grab_focus());
    run_for(Duration::from_millis(300));
    bench.settle();
    let before = said_titles().len();
    let gate = bench.script.on.text.hold();

    // The first is named again (K, after a J that has not come), and the person
    // goes on to the second, which is slow.
    bench.open(open_item(&second));
    bench.wait_for("the ask", |_| gate.arrived() == 1);
    bench.open(open_item(&first));
    bench.open(open_item(&second));
    run_for(Duration::from_millis(400));
    bench.settle();

    assert_eq!(said_titles()[before..], Vec::<String>::new());
}

#[gtk::test]
fn a_keyboard_that_leaves_the_article_before_the_title_is_due_says_nothing() {
    ANNOUNCE.set(Duration::from_millis(300));
    let (bench, _, second) = two();
    assert!(bench.scroller().grab_focus());
    let before = said_titles().len();
    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));
    let button = find_all_descendants_by_type::<gtk::Button>(bench.tester.widget())
        .into_iter()
        .find(|button| button.is_sensitive() && button.is_mapped() && button.is_focusable())
        .expect("a button");
    assert!(button.grab_focus());

    run_for(Duration::from_millis(700));
    bench.settle();

    assert_eq!(said_titles()[before..], Vec::<String>::new());
}

#[gtk::test]
fn a_keyboard_that_comes_into_the_article_after_it_came_is_not_told_the_title() {
    ANNOUNCE.set(Duration::from_millis(300));
    let (bench, _, second) = two();
    let button = find_all_descendants_by_type::<gtk::Button>(bench.tester.widget())
        .into_iter()
        .find(|button| button.is_sensitive() && button.is_mapped() && button.is_focusable())
        .expect("a button");
    assert!(button.grab_focus());
    let before = said_titles().len();
    bench.open(open_item(&second));
    bench.wait_for("the second", |reader| reader.shown == Some(second.item.id));

    // Enter on the list: the keyboard goes into the article, which is read by
    // its name, and nobody says the title on top of that.
    assert!(bench.scroller().grab_focus());
    run_for(Duration::from_millis(700));
    bench.settle();

    assert_eq!(said_titles()[before..], Vec::<String>::new());
}

#[gtk::test]
fn an_article_that_the_phone_finished_is_not_finished_again_by_the_view_that_went_to_its_end() {
    bridge::set_timing(Duration::from_millis(30), Duration::from_millis(150));
    let (bench, first, _) = two();
    bench.set_place_in_the_world(first.item.id, 1.0);
    bench.changed(first.item.id);
    bench.wait_for("the view to go", |_| bench.adjustment().value() > 10.0);

    // The end has been in view for longer than the wait, and nothing is said.
    run_for(Duration::from_millis(600));
    bench.settle();

    assert_eq!(bench.script.on.record_progress.asked(), []);
}

#[gtk::test]
fn a_place_that_the_phone_brought_is_kept_by_the_line_when_the_width_changes() {
    let (bench, first, _) = two();
    crate::testing::display::resize(&bench.window, 1000, 700);
    bench.settle();
    bench.set_place_in_the_world(first.item.id, 0.3);
    bench.changed(first.item.id);
    bench.wait_for("the view to go", |_| (bench.place() - 0.3).abs() < 0.01);
    run_for(Duration::from_millis(50));

    crate::testing::display::resize(&bench.window, 400, 700);
    run_for(Duration::from_millis(200));
    bench.settle();

    assert!((bench.place() - 0.3).abs() < 0.0015, "{}", bench.place());
}
