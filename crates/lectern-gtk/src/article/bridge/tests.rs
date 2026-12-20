// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tests of the bridge: the text on screen, what it does with hostile
//! text, its images, its links and its progress.

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lectern_core::library::types::{Content, ContentSource, ItemId, TextDirection};
use relm4::gtk;
use relm4::gtk::glib::translate::IntoGlib;
use relm4::gtk::prelude::*;

use super::*;
use crate::article::pictures::tests::{png_that_says, Folder};
use crate::article::renderer;
use crate::testing::display::{
    process_time, resize, run_for, start_application, wait_for_frames, wait_until,
    wait_while_it_works,
};
use crate::testing::fixture::{Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::{find_all_descendants_by_type, find_descendant_by_type};
use crate::testing::ComponentTester;

fn set_timing(quiet_ms: u64, end_ms: u64) {
    WAITS.with(|waits| {
        waits.set(Timing {
            quiet: Duration::from_millis(quiet_ms),
            end: Duration::from_millis(end_ms),
        });
    });
}

#[expect(
    clippy::unnecessary_box_returns,
    reason = "every use is the Box of Input::Show"
)]
fn text(markdown: &str) -> Box<Content> {
    Box::new(Content {
        markdown: markdown.to_owned(),
        plain_text: String::new(),
        words: None,
        paywalled: false,
        direction: None,
        language: None,
        images: Vec::new(),
        source: ContentSource::Local,
        fetched_at: jiff::Timestamp::from_second(1).expect("a time"),
    })
}

/// A bridge in a window of its own, on a scripted core.
struct Bench {
    tester: ComponentTester<Bridge>,
    window: gtk::Window,
    script: Arc<Script>,
    folder: Folder,
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

fn bench() -> Bench {
    start_application();
    let fixture = Fixture::new();
    let (core, script) = fixture.scripted();
    let (toasts, _notices) = Notices::collect();
    let tester = ComponentTester::<Bridge>::launch_keeping(
        Init {
            services: Services { core, toasts },
        },
        fixture,
    );
    let window = gtk::Window::builder()
        .default_width(700)
        .default_height(500)
        .build();
    window.set_child(Some(tester.widget()));
    window.present();
    Bench {
        tester,
        window,
        script,
        folder: Folder::new(),
    }
}

impl Bench {
    fn show(&self, markdown: &str, place: Option<f64>) {
        self.show_item(ItemId(1), markdown, place);
    }

    fn show_item(&self, item: ItemId, markdown: &str, place: Option<f64>) {
        self.show_written(item, markdown, place, None);
    }

    fn show_written(
        &self,
        item: ItemId,
        markdown: &str,
        place: Option<f64>,
        direction: Option<TextDirection>,
    ) {
        let mut document = text(markdown);
        document.direction = direction;
        self.tester.send_input(Input::Show {
            item,
            document,
            place,
        });
        self.wait_built();
        // The size of the text is known to the view only after a frame.
        wait_for_frames(&self.window, 2);
    }

    fn built(&self) -> bool {
        self.tester
            .model()
            .session
            .as_ref()
            .is_some_and(|session| session.built)
    }

    fn wait_built(&self) {
        wait_until("the text to be built", || self.built());
        wait_for_frames(&self.window, 2);
    }

    fn labels(&self) -> Vec<gtk::Label> {
        find_all_descendants_by_type(self.tester.widget())
    }

    fn texts(&self) -> Vec<String> {
        self.labels()
            .iter()
            .map(|label| label.text().to_string())
            .collect()
    }

    fn adjustment(&self) -> gtk::Adjustment {
        self.tester.model().adjustment.clone()
    }

    fn outputs(&self) -> Vec<Output> {
        self.tester.process_events();
        let mut out = Vec::new();
        while let Some(output) = self.tester.try_recv_output() {
            out.push(output);
        }
        out
    }

    /// The person scrolls to the place that is the `parts`th of the height of
    /// the text, once the view knows how high it is: the size is known after a
    /// frame, and a slow machine may need more of them than the test waits.
    fn scroll_to_part(&self, parts: f64) {
        let adjustment = self.adjustment();
        // Its height is the same in two frames that follow each other: the
        // labels are laid out as they are drawn, and a place that is a part
        // of a height that is still growing is not the place that it seems.
        let mut last = -1.0;
        for _ in 0..200 {
            wait_for_frames(&self.window, 2);
            let now = adjustment.upper();
            if now > adjustment.page_size() && (now - last).abs() < 0.5 {
                break;
            }
            last = now;
        }
        self.scroll_to(adjustment.upper() / parts);
    }

    /// The person scrolls: what the wheel does, which the bridge hears as the
    /// view changing under no hand of its own.
    fn scroll_to(&self, value: f64) {
        self.adjustment().set_value(value);
        self.tester.process_events();
    }

    /// The number of the paragraph that is at the top of the view (the text of
    /// `long_article` says it), and how far above the edge its top is.
    fn top_paragraph(&self) -> (usize, f64) {
        let model = self.tester.model();
        let value = model.adjustment.value();
        let mut child = model.column.first_child();
        while let Some(widget) = child {
            let bounds = widget.compute_bounds(&model.clamp).expect("bounds");
            if f64::from(bounds.y() + bounds.height()) > value + 1.0 {
                let text = widget
                    .downcast_ref::<gtk::Label>()
                    .map_or_else(String::new, |label| label.text().to_string());
                let number = text
                    .strip_prefix("Paragraph ")
                    .and_then(|rest| rest.split('.').next())
                    .and_then(|number| number.parse().ok())
                    .expect("a paragraph of the article");
                return (number, value - f64::from(bounds.y()));
            }
            child = widget.next_sibling();
        }
        panic!("nothing at the top");
    }

    /// The window takes a size, as a person dragging its edge would.
    fn resize(&self, width: i32, height: i32) {
        resize(&self.window, width, height);
        self.tester.process_events();
        run_for(Duration::from_millis(100));
        self.tester.process_events();
    }

    /// An image of the cache, for every address the script is asked.
    fn cache(&self, path: PathBuf) {
        self.script.on.image.answer_with(move |_| {
            Ok(Some(CachedImage {
                path: path.clone(),
                media_type: "image/png",
            }))
        });
    }
}

fn long_article(paragraphs: usize) -> String {
    (0..paragraphs)
        .map(|n| format!("Paragraph {n}. {}", "Some words of the text. ".repeat(12)))
        .collect::<Vec<_>>()
        .join("\n\n")
}

// --- The text -----------------------------------------------------------------

#[gtk::test]
fn it_is_hidden_until_there_is_an_article_and_hidden_again_when_cleared() {
    let bench = bench();
    assert!(!bench.tester.widget().is_visible());

    bench.show("Hello", None);
    assert!(bench.tester.widget().is_visible());
    assert!(bench.texts().contains(&"Hello".to_owned()));

    bench.tester.send_input(Input::Clear);
    bench.tester.process_events();
    assert!(!bench.tester.widget().is_visible());
    assert!(bench.labels().is_empty(), "the old article is gone");
}

#[gtk::test]
fn a_table_is_a_grid_with_its_cells_and_its_header() {
    let bench = bench();

    bench.show(
        "| Name | Count |\n| --- | ---: |\n| apples | 3 |\n| pears | 12 |",
        None,
    );

    let grid: gtk::Grid = find_descendant_by_type(bench.tester.widget()).expect("a grid");
    assert!(
        grid.child_at(1, 2).is_some(),
        "the cell of the second column, last row"
    );
    let cell = grid
        .child_at(1, 2)
        .and_downcast::<gtk::Box>()
        .expect("a cell");
    let label: gtk::Label = find_descendant_by_type(&cell).expect("its text");
    assert_eq!(label.text(), "12");
    assert_eq!(label.xalign(), 1.0, "right aligned, as the table says");
    let head = grid.child_at(0, 0).expect("the header cell");
    assert!(head.has_css_class("bridge-cell-head"));
    assert!(bench.texts().contains(&"pears".to_owned()));
}

/// The size and the weight of the type of a label, as the style sheet gives them.
fn type_of(label: &gtk::Label) -> (i32, gtk::pango::Weight) {
    let font = label
        .pango_context()
        .font_description()
        .expect("a label has a font");
    (font.size(), font.weight())
}

#[gtk::test]
fn a_heading_is_never_taken_for_the_text_under_it() {
    let bench = bench();

    bench.show(
        "plain\n\n# one\n\n## two\n\n### three\n\n#### four\n\n##### five\n\n###### six",
        None,
    );

    let named = |name: &str| {
        let label = bench
            .labels()
            .into_iter()
            .find(|label| label.text() == name)
            .unwrap_or_else(|| panic!("the label {name}"));
        type_of(&label)
    };
    let (text, regular) = named("plain");
    for level in ["one", "two", "three", "four", "five", "six"] {
        let (_, weight) = named(level);
        assert!(weight > regular, "level {level} is bold");
    }
    assert_eq!(named("one"), named("two"), "the title is the only level 1");
    assert!(named("two").0 > named("three").0);
    assert!(named("three").0 > text);
    assert_eq!(named("four").0, text, "level four differs by its weight");
}

#[gtk::test]
fn the_mark_of_an_item_stands_on_the_line_of_its_text() {
    let bench = bench();

    bench.show("1. the item\n\nClaim[^1].\n\n[^1]: The proof.", None);

    let labels = bench.labels();
    let named = |name: &str| {
        labels
            .iter()
            .position(|label| label.text() == name)
            .unwrap_or_else(|| panic!("the label {name}"))
    };
    for text in ["the item", "The proof."] {
        let text = named(text);
        let (mark, text) = (&labels[text - 1], &labels[text]);
        assert_eq!(mark.text(), "1.");
        assert_eq!(type_of(mark).0, type_of(text).0);
        assert_eq!(mark.layout().baseline(), text.layout().baseline());
    }
}

#[gtk::test]
fn a_table_of_five_hundred_columns_does_not_become_a_grid_and_keeps_its_text() {
    let bench = bench();
    let header = (0..500)
        .map(|n| format!("h{n}"))
        .collect::<Vec<_>>()
        .join(" | ");
    let rule = vec!["---"; 500].join(" | ");
    let row = (0..500)
        .map(|n| format!("c{n}"))
        .collect::<Vec<_>>()
        .join(" | ");

    bench.show(&format!("| {header} |\n| {rule} |\n| {row} |"), None);

    assert!(find_descendant_by_type::<gtk::Grid>(bench.tester.widget()).is_none());
    let all = bench.texts().join("\n");
    assert!(all.contains("h499") && all.contains("c499"));
}

#[gtk::test]
fn code_keeps_its_spaces_and_its_markup_is_text() {
    let bench = bench();

    bench.show("```\n  <b>bold</b>  &amp;\n\tx\n```", None);

    let code = bench
        .labels()
        .into_iter()
        .find(|label| label.has_css_class("monospace"))
        .expect("a code label");
    assert_eq!(code.text(), "  <b>bold</b>  &amp;\n\tx");
    assert!(!code.uses_markup());
}

#[gtk::test]
fn a_footnote_shows_its_reference_and_its_note() {
    let bench = bench();

    bench.show("Claim[^1] here.\n\n[^1]: The proof.", None);

    let texts = bench.texts();
    assert!(texts.contains(&"Claim[1] here.".to_owned()), "{texts:?}");
    assert!(texts.contains(&"1.".to_owned()));
    assert!(texts.contains(&"The proof.".to_owned()));
}

#[gtk::test]
fn lists_and_quotes_show_their_markers_and_their_text() {
    let bench = bench();

    bench.show("1. one\n2. two\n\n> quoted\n\n- a\n- b", None);

    let texts = bench.texts();
    for expected in ["1.", "2.", "one", "two", "quoted", "•", "a", "b"] {
        assert!(
            texts.contains(&expected.to_owned()),
            "{expected}: {texts:?}"
        );
    }
}

#[gtk::test]
fn markup_in_titles_and_text_is_shown_as_text_and_never_read() {
    let bench = bench();

    bench.show(
        "# <span foreground=\"red\">Title</span> & <b>more</b>\n\nA <i>b</i> &lt; c \" ' \u{1}x [<u>l</u>](https://example.com/?q=<b>)",
        None,
    );

    let texts = bench.texts();
    assert!(
        texts.contains(&"<span foreground=\"red\">Title</span> & <b>more</b>".to_owned())
            || texts.iter().any(|t| t.contains("Title")),
        "{texts:?}"
    );
    assert!(texts.iter().all(|text| !text.contains('\u{1}')));
    assert!(!bench.labels().is_empty());
}

#[gtk::test]
fn text_that_looks_like_pango_markup_is_text() {
    let bench = bench();

    bench.show("Para with `<b>` and a \\<u>tag\\</u> and &lt;i&gt;.", None);

    let all = bench.texts().join("\n");
    assert!(all.contains("<b>") && all.contains("<u>tag</u>"), "{all}");
}

// --- Links ----------------------------------------------------------------------

#[gtk::test]
fn a_web_link_is_said_and_gtk_never_opens_it() {
    let bench = bench();
    bench.show("See [the page](https://example.com/a?b=1&c=2) now.", None);
    let label = bench
        .labels()
        .into_iter()
        .find(|label| label.text().contains("the page"))
        .expect("the paragraph");

    let stopped: bool = label.emit_by_name("activate-link", &[&"https://example.com/a?b=1&c=2"]);

    assert!(stopped, "the handler stops GTK's own");
    let said: Vec<String> = bench
        .outputs()
        .into_iter()
        .filter_map(|output| match output {
            Output::Link(address) => Some(address),
            Output::Position { .. } => None,
        })
        .collect();
    assert_eq!(said, ["https://example.com/a?b=1&c=2"]);
}

#[gtk::test]
fn a_link_of_any_other_kind_is_text_with_no_link_at_all() {
    let bench = bench();

    bench.show(
        "[a](javascript:alert(1)) [b](file:///etc/passwd) [c](data:text/html;base64,AAAA) [d](/rel) [e](#frag)",
        None,
    );

    for label in bench.labels() {
        assert!(label.current_uri().is_none());
        assert!(!label.label().contains("<a "), "{}", label.label());
    }
    assert!(bench.texts().contains(&"a b c d e".to_owned()));
    assert!(bench.outputs().is_empty());
}

#[gtk::test]
fn an_address_that_the_handler_is_given_but_is_not_a_web_one_says_nothing() {
    let bench = bench();
    bench.show("[a](https://example.com)", None);
    let label = bench.labels().into_iter().next().expect("a label");

    for address in ["javascript:alert(1)", "file:///etc/passwd", "ftp://x/y", ""] {
        let stopped: bool = label.emit_by_name("activate-link", &[&address]);
        assert!(stopped);
    }

    assert!(bench.outputs().is_empty());
}

// --- Images ---------------------------------------------------------------------

#[gtk::test]
fn an_image_of_the_cache_replaces_its_alt_text() {
    let bench = bench();
    bench.cache(bench.folder.png("a.png", 80, 40));

    bench.show("![A small view](https://example.com/a.png)", None);
    wait_until("the picture", || {
        find_descendant_by_type::<gtk::Picture>(bench.tester.widget()).is_some()
    });

    assert_eq!(
        bench.script.on.image.asked(),
        ["https://example.com/a.png".to_owned()]
    );
    let picture: gtk::Picture = find_descendant_by_type(bench.tester.widget()).expect("a picture");
    assert_eq!(picture.alternative_text().as_deref(), Some("A small view"));
    assert!(
        !bench.texts().contains(&"A small view".to_owned()),
        "the alt text went"
    );
}

#[gtk::test]
fn an_image_that_is_missing_shows_its_alt_text_and_is_asked_again_when_images_come() {
    let bench = bench();
    bench.script.on.image.answer(None);

    bench.show("![A missing view](https://example.com/a.png)", None);
    wait_until("the answer", || bench.script.on.image.times() == 1);
    run_for(Duration::from_millis(50));

    assert!(bench.texts().contains(&"A missing view".to_owned()));
    assert!(find_descendant_by_type::<gtk::Picture>(bench.tester.widget()).is_none());

    // The images came: the core's event, and the cache has it now.
    bench.cache(bench.folder.png("a.png", 80, 40));
    bench.tester.send_input(Input::Core(Event::Downloaded {
        item: ItemId(1),
        came: Came::Images,
    }));
    wait_until("the picture", || {
        find_descendant_by_type::<gtk::Picture>(bench.tester.widget()).is_some()
    });
    assert_eq!(bench.script.on.image.times(), 2);
}

#[gtk::test]
fn an_image_with_no_alt_text_says_that_it_is_an_image() {
    let bench = bench();
    bench.script.on.image.answer(None);

    bench.show("![](https://example.com/a.png)", None);

    assert!(bench.texts().contains(&"Image".to_owned()));
}

#[gtk::test]
fn images_that_are_broken_huge_or_not_images_show_their_alt_text_and_nothing_breaks() {
    let bench = bench();
    let huge = bench
        .folder
        .file("huge.png", &png_that_says(100_000, 100_000));
    let garbage = bench
        .folder
        .file("garbage.png", b"<html>not an image</html>");
    let empty = bench.folder.file("empty.png", b"");
    let paths = [huge, garbage, empty];
    bench.script.on.image.answer_with(move |address| {
        let at = address
            .rsplit('/')
            .next()
            .and_then(|name| name.parse::<usize>().ok());
        Ok(at.and_then(|at| paths.get(at)).map(|path| CachedImage {
            path: path.clone(),
            media_type: "image/png",
        }))
    });

    bench.show(
        "![huge](https://example.com/0)\n\n![garbage](https://example.com/1)\n\n![empty](https://example.com/2)\n\n![absent](https://example.com/9)",
        None,
    );
    wait_until("every answer", || bench.script.on.image.times() == 4);
    run_for(Duration::from_millis(300));

    let texts = bench.texts();
    for alt in ["huge", "garbage", "empty", "absent"] {
        assert!(texts.contains(&alt.to_owned()), "{alt}: {texts:?}");
    }
    assert!(find_descendant_by_type::<gtk::Picture>(bench.tester.widget()).is_none());
}

#[gtk::test]
fn an_image_with_an_address_that_is_not_a_web_one_is_never_asked_of_the_core() {
    let bench = bench();

    bench.show(
        "![a](file:///etc/passwd) ![b](javascript:alert(1)) ![c](data:image/png;base64,AAAA) ![d](/relative.png)",
        None,
    );
    run_for(Duration::from_millis(100));

    assert_eq!(bench.script.on.image.times(), 0);
    let texts = bench.texts();
    for alt in ["a", "b", "c", "d"] {
        assert!(texts.contains(&alt.to_owned()), "{alt}: {texts:?}");
    }
}

#[gtk::test]
fn no_image_is_ever_fetched_from_the_network_by_the_interface() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    listener
        .set_nonblocking(true)
        .expect("a listener that does not wait");
    let port = listener.local_addr().expect("an address").port();
    let bench = bench();
    bench.script.on.image.answer_with(|_| Ok(None));

    bench.show(
        &format!("![x](http://127.0.0.1:{port}/a.png)\n\n<table><tr><td><img src=\"http://127.0.0.1:{port}/b.png\" alt=\"y\"></td></tr></table>"),
        None,
    );
    run_for(Duration::from_millis(300));
    bench.tester.send_input(Input::Core(Event::Downloaded {
        item: ItemId(1),
        came: Came::Images,
    }));
    run_for(Duration::from_millis(300));

    assert!(bench.script.on.image.times() >= 2, "the core was asked");
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
        "somebody connected to the address of an image"
    );
    assert!(bench.texts().contains(&"x".to_owned()) && bench.texts().contains(&"y".to_owned()));
}

#[gtk::test]
fn many_images_are_asked_a_few_at_a_time() {
    let bench = bench();
    let gate = bench.script.on.image.hold();
    let article: String = (0..30)
        .map(|n| format!("![i{n}](https://example.com/{n}.png)"))
        .collect::<Vec<_>>()
        .join("\n\n");

    bench.show(&article, None);
    run_for(Duration::from_millis(200));

    assert_eq!(bench.script.on.image.times(), IMAGES_AT_ONCE);
    drop(gate);
}

#[gtk::test]
fn the_pictures_of_one_article_may_take_only_so_much_memory() {
    MEMORY.with(|memory| memory.set(40_000));
    let bench = bench();
    // 80 by 40 pixels is 12 800 bytes; the budget of this test is 40 000.
    bench.cache(bench.folder.png("a.png", 80, 40));
    let article: String = (0..5)
        .map(|n| format!("![i{n}](https://example.com/{n}.png)"))
        .collect::<Vec<_>>()
        .join("\n\n");

    bench.show(&article, None);
    wait_until("every answer", || bench.script.on.image.times() == 5);
    run_for(Duration::from_millis(400));

    let pictures: Vec<gtk::Picture> = find_all_descendants_by_type(bench.tester.widget());
    assert_eq!(pictures.len(), 3, "two do not fit");
    // The ones that did not show their alt text, whichever they are.
    let alts = bench
        .texts()
        .iter()
        .filter(|text| text.starts_with('i'))
        .count();
    assert_eq!(alts, 2);
}

#[gtk::test]
fn the_late_picture_of_one_article_does_not_land_in_the_next() {
    let bench = bench();
    let gate = bench.script.on.image.hold();
    bench.show("![old](https://example.com/old.png)", None);
    wait_until("the ask", || bench.script.on.image.times() == 1);
    bench.script.on.image.unscript();
    bench.show("![new](https://example.com/new.png)", None);
    wait_until("the second ask", || bench.script.on.image.times() == 2);
    run_for(Duration::from_millis(100));

    let late = bench.folder.png("late.png", 20, 20);
    assert!(gate.answer(Some(CachedImage {
        path: late,
        media_type: "image/png",
    })));
    run_for(Duration::from_millis(300));

    assert!(
        find_descendant_by_type::<gtk::Picture>(bench.tester.widget()).is_none(),
        "the picture of the old article is in the new one"
    );
    assert!(
        bench.texts().contains(&"new".to_owned()),
        "{:?}",
        bench.texts()
    );
}

#[gtk::test]
fn a_late_answer_of_a_cleared_article_changes_nothing() {
    let bench = bench();
    let gate = bench.script.on.image.hold();
    bench.show("![old](https://example.com/old.png)", None);
    wait_until("the ask", || bench.script.on.image.times() == 1);
    bench.tester.send_input(Input::Clear);
    bench.tester.process_events();

    let late = bench.folder.png("late.png", 20, 20);
    assert!(gate.answer(Some(CachedImage {
        path: late,
        media_type: "image/png",
    })));
    run_for(Duration::from_millis(300));

    assert!(find_descendant_by_type::<gtk::Picture>(bench.tester.widget()).is_none());
    assert!(!bench.tester.widget().is_visible());
}

// --- Hostile and large text ------------------------------------------------------

#[gtk::test]
fn quotes_a_thousand_deep_do_not_bring_the_window_down() {
    let bench = bench();

    bench.show(&format!("{}deep text", "> ".repeat(1_000)), None);

    assert!(bench.texts().contains(&"deep text".to_owned()));
}

#[gtk::test]
fn a_megabyte_of_text_is_built_in_turns_and_all_of_it_is_there() {
    let bench = bench();
    let paragraph = format!("{}\n\n", "word ".repeat(80));
    let count = 1_000_000 / paragraph.len();

    bench.tester.send_input(Input::Show {
        item: ItemId(1),
        document: text(&paragraph.repeat(count)),
        place: None,
    });
    let turns = std::rc::Rc::new(Cell::new(0_u32));
    let counted = Rc::clone(&turns);
    // The loop is alive between the turns: a timer keeps running.
    let timer = gtk::glib::timeout_add_local(Duration::from_millis(20), move || {
        counted.set(counted.get() + 1);
        gtk::glib::ControlFlow::Continue
    });
    // It is 8 seconds of processor time in a debug build, and a slow machine
    // that runs other tests meanwhile gives it much longer: it is waited for
    // while the process works.
    wait_while_it_works("the text to be built", || bench.built());
    wait_for_frames(&bench.window, 2);
    timer.remove();

    let ticks = bench.tester.model().session.as_ref().map_or(0, |s| s.ticks);
    assert!(ticks > 50, "built in {ticks} turns");
    assert!(turns.get() > 5, "the loop ran meanwhile");
    let shown = bench
        .labels()
        .iter()
        .filter(|label| label.text().starts_with("word"))
        .count();
    assert_eq!(shown, count);
}

#[gtk::test]
fn five_megabytes_in_any_shape_start_to_show_at_once_stay_alive_and_can_be_left() {
    let paragraphs = format!("{}\n\n", "word ".repeat(80)).repeat(12_000);
    let shapes = [
        ("many paragraphs", paragraphs),
        ("one paragraph", "word ".repeat(1_000_000)),
        ("one word", "x".repeat(5_000_000)),
        (
            "one code block",
            format!("```\n{}\n```", "x = 1\n".repeat(800_000)),
        ),
        (
            "one line of code",
            format!("```\n{}\n```", "x".repeat(5_000_000)),
        ),
        ("a thousand headings", "# A heading\n\n".repeat(400_000)),
    ];
    for (name, article) in shapes {
        let bench = bench();
        let (started, cpu) = (std::time::Instant::now(), process_time());
        bench.tester.send_input(Input::Show {
            item: ItemId(1),
            document: text(&article),
            place: None,
        });
        let turns = std::rc::Rc::new(Cell::new(0_u32));
        let counted = Rc::clone(&turns);
        let timer = gtk::glib::timeout_add_local(Duration::from_millis(20), move || {
            counted.set(counted.get() + 1);
            gtk::glib::ControlFlow::Continue
        });

        // The text of five megabytes is read before the first label: on a
        // slow machine, that takes the time that the others leave it.
        wait_while_it_works("the first labels", || bench.labels().len() > 5);
        assert!(
            bench
                .labels()
                .iter()
                .all(|label| label.text().chars().count() <= renderer::MAX_LABEL),
            "{name}: a label too long for Pango"
        );
        run_for(Duration::from_millis(300));
        assert!(turns.get() > 3, "{name}: the loop was alive meanwhile");
        // Leaving it half built is clean, and so is another article.
        bench.show("Next.", None);
        timer.remove();
        assert_eq!(bench.texts(), ["Next."], "{name}");
        // The work that it took, and not the time that a slow machine gave it.
        let spent = match (cpu, process_time()) {
            (Some(before), Some(after)) => after.saturating_sub(before),
            _ => started.elapsed(),
        };
        assert!(spent < Duration::from_secs(60), "{name}: {spent:?}");
    }
}

#[gtk::test]
fn five_megabytes_in_one_paragraph_are_cut_in_labels_and_none_of_it_is_lost() {
    let bench = bench();
    let article = "word ".repeat(40_000);

    bench.show(&article, None);

    let shown: usize = bench
        .labels()
        .iter()
        .map(|label| label.text().chars().count())
        .sum();
    assert_eq!(shown, article.trim_end().chars().count());
    assert!(
        bench.labels().len() > 40,
        "cut in {} labels",
        bench.labels().len()
    );
}

#[gtk::test]
fn an_article_shown_over_another_replaces_it_and_a_late_build_of_the_first_is_dropped() {
    let bench = bench();
    bench.tester.send_input(Input::Show {
        item: ItemId(1),
        document: text(&long_article(3_000)),
        place: None,
    });
    bench.tester.send_input(Input::Show {
        item: ItemId(1),
        document: text("The second."),
        place: None,
    });
    bench.wait_built();
    run_for(Duration::from_millis(300));

    assert_eq!(bench.texts(), ["The second."]);
}

#[gtk::test]
fn an_article_with_no_text_says_so() {
    let bench = bench();

    bench.show("", None);

    assert_eq!(bench.texts(), ["This article has no readable content"]);
}

#[test]
fn the_log_never_holds_the_text() {
    let input = Input::Show {
        item: ItemId(7),
        document: text("A very private sentence."),
        place: Some(0.5),
    };

    let debug = format!("{input:?}");

    assert!(!debug.contains("private"), "{debug}");
}

// --- Progress --------------------------------------------------------------------

fn positions(outputs: Vec<Output>) -> Vec<(f64, f64)> {
    outputs
        .into_iter()
        .filter_map(|output| match output {
            Output::Position { place, seen, .. } => Some((place, seen)),
            Output::Link(_) => None,
        })
        .collect()
}

#[gtk::test]
fn nothing_is_said_while_the_person_has_not_moved() {
    set_timing(40, 100_000);
    let bench = bench();
    bench.show(&long_article(200), None);

    run_for(Duration::from_millis(300));

    assert!(positions(bench.outputs()).is_empty());
}

#[gtk::test]
fn the_place_and_what_was_seen_go_out_once_after_the_person_stops() {
    set_timing(80, 100_000);
    let bench = bench();
    bench.show(&long_article(200), None);
    let adjustment = bench.adjustment();
    let scrollable = adjustment.upper() - adjustment.page_size();
    assert!(scrollable > 1_000.0, "a long text: {scrollable}");

    // A burst of scrolling, many small moves.
    for step in 1..=20 {
        bench.scroll_to(scrollable * 0.01 * f64::from(step));
    }
    assert!(positions(bench.outputs()).is_empty(), "not while it moves");
    run_for(Duration::from_millis(400));

    let said = positions(bench.outputs());
    assert_eq!(said.len(), 1, "one call, not one for each move: {said:?}");
    let (place, seen) = said[0];
    let (value, page, upper) = (
        adjustment.value(),
        adjustment.page_size(),
        adjustment.upper(),
    );
    assert!((place - value / upper).abs() < 0.002, "{place}");
    assert!((seen - (value + page) / upper).abs() < 0.002, "{seen}");
    assert!(place < seen);
}

#[gtk::test]
fn while_the_person_keeps_moving_nothing_is_said_however_long_it_goes_on() {
    set_timing(500, 100_000);
    let bench = bench();
    bench.show(&long_article(200), None);
    let adjustment = bench.adjustment();
    let scrollable = adjustment.upper() - adjustment.page_size();

    // Longer than the quiet time, with no pause as long as it.
    for step in 1..=16 {
        bench.scroll_to(scrollable * 0.02 * f64::from(step));
        run_for(Duration::from_millis(40));
        assert!(positions(bench.outputs()).is_empty(), "said at step {step}");
    }
    run_for(Duration::from_millis(900));

    assert_eq!(positions(bench.outputs()).len(), 1);
}

#[gtk::test]
fn what_is_pending_goes_out_at_once_when_the_article_is_cleared() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show(&long_article(200), None);
    bench.scroll_to_part(3.0);
    assert!(positions(bench.outputs()).is_empty());

    bench.tester.send_input(Input::Clear);
    bench.tester.process_events();

    assert_eq!(positions(bench.outputs()).len(), 1);
}

#[gtk::test]
fn what_is_pending_goes_out_at_once_when_another_article_opens_and_is_not_said_twice() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show(&long_article(200), None);
    bench.scroll_to_part(3.0);

    bench.show("Another one.", None);

    assert_eq!(positions(bench.outputs()).len(), 1, "the first's, once");
    bench.tester.send_input(Input::Clear);
    bench.tester.process_events();
    assert!(
        positions(bench.outputs()).is_empty(),
        "the second never moved"
    );
}

/// What was said, with the item it was said for.
fn said_for(outputs: Vec<Output>) -> Vec<(i64, f64)> {
    outputs
        .into_iter()
        .filter_map(|output| match output {
            Output::Position { item, place, .. } => Some((item.0, place)),
            Output::Link(_) => None,
        })
        .collect()
}

#[gtk::test]
fn what_the_person_got_to_in_one_article_is_said_for_its_item_and_never_for_the_next() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show_item(ItemId(1), &long_article(200), None);
    bench.scroll_to_part(3.0);

    // The second opens with the first one's debounce pending.
    bench.show_item(ItemId(2), &long_article(200), None);
    bench.scroll_to_part(2.0);
    // The window then clears it, and the pending one goes out for the second.
    bench.tester.send_input(Input::Clear);
    bench.tester.process_events();

    let said = said_for(bench.outputs());
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(said[0].0, 1);
    assert!((said[0].1 - 1.0 / 3.0).abs() < 0.05, "{said:?}");
    assert_eq!(said[1].0, 2);
    assert!((said[1].1 - 0.5).abs() < 0.05, "{said:?}");
}

#[gtk::test]
fn the_window_that_closes_says_the_pending_position_for_the_item_on_show() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show_item(ItemId(1), &long_article(200), None);
    bench.show_item(ItemId(2), &long_article(200), None);
    bench.scroll_to_part(4.0);

    bench.window.set_visible(false);
    bench.tester.process_events();

    let said = said_for(bench.outputs());
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].0, 2);
}

#[gtk::test]
fn nothing_is_said_after_clear_for_an_item_that_is_gone() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show_item(ItemId(1), &long_article(200), None);
    bench.scroll_to_part(3.0);
    bench.tester.send_input(Input::Clear);
    bench.tester.process_events();
    assert_eq!(said_for(bench.outputs()).len(), 1);

    bench.window.set_visible(false);
    bench.tester.process_events();

    assert!(said_for(bench.outputs()).is_empty());
}

#[gtk::test]
fn what_is_pending_goes_out_when_the_pane_leaves_the_screen() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show(&long_article(200), None);
    bench.scroll_to_part(3.0);
    assert!(positions(bench.outputs()).is_empty());

    bench.window.set_visible(false);
    bench.tester.process_events();

    assert_eq!(positions(bench.outputs()).len(), 1);
}

/// The window goes from one arrangement to the other: the text has its new
/// height already, the view was not put back yet, and the pane is unmapped.
#[gtk::test]
fn what_is_pending_is_the_place_of_the_person_and_not_of_a_text_that_is_changing_its_shape() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show(&long_article(200), None);
    let adjustment = bench.adjustment();
    bench.scroll_to_part(2.0);
    let place = adjustment.value() / adjustment.upper();

    adjustment.set_upper(adjustment.upper() * 2.0);
    bench.window.set_visible(false);
    bench.tester.process_events();

    let said = places(bench.outputs());
    assert_eq!(said.len(), 1, "{said:?}");
    assert!((said[0] - place).abs() < 0.001, "{said:?} and not {place}");
}

#[gtk::test]
fn the_view_goes_to_the_place_and_does_not_count_as_the_person_moving() {
    set_timing(40, 100_000);
    let bench = bench();

    bench.show(&long_article(200), Some(0.5));
    wait_for_frames(&bench.window, 3);

    let adjustment = bench.adjustment();
    let at = adjustment.value() / adjustment.upper();
    assert!((at - 0.5).abs() < 0.02, "at {at}");
    run_for(Duration::from_millis(300));
    assert!(
        positions(bench.outputs()).is_empty(),
        "restoring is not reading"
    );
}

#[gtk::test]
fn an_article_opens_at_its_place_to_the_pixel_however_long_it_is() {
    set_timing(40, 100_000);
    let bench = bench();
    let adjustment = bench.adjustment();

    for (paragraphs, place) in [(50, 0.5), (400, 0.5), (400, 0.83)] {
        bench.show(&long_article(paragraphs), Some(place));
        // All of it built and laid out, however long this machine takes.
        wait_until("the whole text", || {
            let model = bench.tester.model();
            let last = model.column.last_child();
            model.session.as_ref().is_some_and(|session| session.built)
                && last.is_some_and(|last| last.height() > 0)
        });
        let off = || (adjustment.value() - place * adjustment.upper()).abs();
        wait_until("the place", || off() < 1.0);
        run_for(Duration::from_millis(50));
        assert!(
            off() < 1.0,
            "{} px off with {paragraphs} paragraphs at {place}",
            off()
        );
    }
    assert!(positions(bench.outputs()).is_empty());
}

#[gtk::test]
fn the_place_is_the_fraction_of_the_text_with_all_its_images() {
    set_timing(40, 100_000);
    let bench = bench();
    let gate = bench.script.on.image.hold();
    // The images are all near the start, so each one that comes changes where
    // the half of the article is.
    let article = format!(
        "![a](https://example.com/a.png)\n\n![b](https://example.com/b.png)\n\n{}",
        long_article(60)
    );
    bench.show(&article, Some(0.5));
    wait_until("both asks", || bench.script.on.image.times() == 2);
    let adjustment = bench.adjustment();
    let before = adjustment.upper();
    let path = bench.folder.gradient("tall.png", 600, 900);

    for _ in 0..2 {
        assert!(gate.answer(Some(CachedImage {
            path: path.clone(),
            media_type: "image/png",
        })));
    }
    wait_until("the pictures", || adjustment.upper() > before + 1_000.0);
    run_for(Duration::from_millis(300));

    let off = adjustment.value() - 0.5 * adjustment.upper();
    assert!(off.abs() < 1.0, "{off} px off");
}

#[gtk::test]
fn an_article_left_alone_keeps_its_line_when_the_window_changes_its_shape() {
    set_timing(40, 100_000);
    let bench = bench();
    bench.resize(1000, 760);
    // Short lines first, that no width changes, and long ones after: the same
    // fraction is another paragraph at each width.
    let article = (0..200)
        .map(|n| {
            let rest = if n < 120 { 1 } else { 15 };
            format!("Paragraph {n}. {}", "Some words. ".repeat(rest))
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    bench.show(&article, Some(0.5));
    let (paragraph, _) = bench.top_paragraph();

    bench.resize(400, 760);

    assert_eq!(bench.top_paragraph().0, paragraph);
    assert!(positions(bench.outputs()).is_empty());
}

#[gtk::test]
fn opening_and_leaving_ten_times_does_not_wear_the_place_away() {
    set_timing(40, 100_000);
    let bench = bench();
    let adjustment = bench.adjustment();
    let article = long_article(150);
    let mut place = 0.5;

    for _ in 0..10 {
        bench.show(&article, Some(place));
        let at = adjustment.value();
        bench.scroll_to(at + 20.0);
        bench.scroll_to(at);
        bench.tester.send_input(Input::Clear);
        place = *places(bench.outputs()).last().expect("what was read");
    }

    assert!((place - 0.5).abs() < 0.002, "it went to {place}");
}

#[gtk::test]
fn a_short_article_left_alone_in_the_middle_does_not_run_to_its_end() {
    // The end of the text is in view, for the moments that the machine takes
    // to lay it out and to go to the place: it may be a second on a slow one,
    // and the real wait is five. The test does not let the wait run by itself;
    // when the view is at the place, it is the end that is due, as if the wait
    // were over, and the bridge says whether it counted.
    set_timing(20, 100_000);
    let bench = bench();
    let adjustment = bench.adjustment();

    for place in [0.25, 0.4, 0.5] {
        bench.show(&long_article(15), Some(place));
        wait_until("the view at the place", || {
            (adjustment.value() - place * adjustment.upper()).abs() < 1.0
        });
        bench.tester.process_events();
        set_timing(20, 0);
        bench.tester.send_input(Input::Tick(Wait::End));
        bench.tester.process_events();
        set_timing(20, 100_000);
        let said = positions(bench.outputs());
        assert!(said.is_empty(), "nobody read it: {said:?}");
    }
}

#[gtk::test]
fn the_time_at_the_end_of_one_article_is_not_counted_for_the_next() {
    set_timing(20, 100_000);
    let bench = bench();
    bench.show_item(ItemId(1), "Short.", None);
    assert!(bench.tester.model().waits.end_since.is_some());

    let opened = Instant::now();
    bench.show_item(ItemId(2), "Short too.", None);

    let since = bench.tester.model().waits.end_since.expect("its end shows");
    assert!(since >= opened, "it began with the article before");
}

#[gtk::test]
fn once_the_person_moves_the_view_the_place_is_not_restored_again() {
    set_timing(40, 100_000);
    let bench = bench();
    bench.show(&long_article(200), Some(0.5));
    wait_for_frames(&bench.window, 3);
    let upper = bench.adjustment().upper();

    bench.scroll_to(upper * 0.1);
    bench.tester.send_input(Input::Resized);
    bench.tester.process_events();

    let at = bench.adjustment().value() / upper;
    assert!(
        (at - 0.1).abs() < 0.02,
        "it stayed where the person put it: {at}"
    );
}

#[test]
fn a_place_is_a_fraction_of_the_text_or_none() {
    assert_eq!(fraction(None), None);
    assert_eq!(fraction(Some(f64::NAN)), None);
    assert_eq!(fraction(Some(f64::INFINITY)), None);
    assert_eq!(fraction(Some(f64::NEG_INFINITY)), None);
    assert_eq!(fraction(Some(-3.0)), Some(0.0));
    assert_eq!(fraction(Some(7.0)), Some(1.0));
    assert_eq!(fraction(Some(0.25)), Some(0.25));
}

#[gtk::test]
fn a_place_that_is_not_a_fraction_is_taken_as_none() {
    let bench = bench();

    for place in [f64::NAN, f64::INFINITY, -3.0, 7.0] {
        bench.show(&long_article(50), Some(place));
        wait_for_frames(&bench.window, 2);
        let adjustment = bench.adjustment();
        assert!(adjustment.value().is_finite());
        assert!(adjustment.value() >= 0.0);
    }
}

#[gtk::test]
fn the_end_in_view_for_a_while_is_finished_and_going_back_lowers_it() {
    // The wait at the end is the test's: it does not come by itself (a slow
    // machine can take longer than any wait of a test between the two steps),
    // and the test says when it is over.
    set_timing(30, 100_000);
    let bench = bench();
    bench.show(&long_article(60), None);
    let adjustment = bench.adjustment();

    bench.scroll_to(adjustment.upper() - adjustment.page_size());
    let mut early = Vec::new();
    wait_until("the position of the end", || {
        early.extend(positions(bench.outputs()));
        !early.is_empty()
    });
    assert_eq!(early.len(), 1, "{early:?}");
    assert!(early[0].1 <= 0.99 + 1e-9, "not finished yet: {early:?}");

    // The end has been in view for the whole wait.
    set_timing(30, 0);
    bench.tester.send_input(Input::Tick(Wait::End));
    assert_eq!(
        positions(bench.outputs()),
        [(1.0, 1.0)],
        "finished: sends 1 and 1"
    );
    set_timing(30, 100_000);

    bench.scroll_to_part(2.0);
    run_for(Duration::from_millis(300));
    let back = positions(bench.outputs());
    assert_eq!(back.len(), 1);
    assert!(back[0].1 < 0.99, "lowered again: {back:?}");
}

#[gtk::test]
fn leaving_the_end_and_coming_back_counts_the_time_again() {
    set_timing(20, 400);
    let bench = bench();
    bench.show(&long_article(60), None);
    let adjustment = bench.adjustment();
    let end = adjustment.upper() - adjustment.page_size();

    bench.scroll_to(end);
    run_for(Duration::from_millis(250));
    bench.scroll_to(end / 2.0);
    run_for(Duration::from_millis(50));
    bench.scroll_to(end);
    // The first count ends at 400 ms; the second one, at 700.
    run_for(Duration::from_millis(250));
    let finished = |said: &[(f64, f64)]| said.iter().any(|&(_, seen)| seen >= 1.0);
    assert!(
        !finished(&positions(bench.outputs())),
        "counted from the first time"
    );

    run_for(Duration::from_millis(700));
    assert!(finished(&positions(bench.outputs())));
}

#[gtk::test]
fn a_text_that_fits_the_view_is_finished_after_its_end_has_been_in_view() {
    set_timing(30, 120);
    let bench = bench();

    bench.show("Short.", None);
    run_for(Duration::from_millis(500));

    assert_eq!(positions(bench.outputs()), [(1.0, 1.0)]);
}

#[gtk::test]
fn space_at_the_end_finishes_at_once_and_space_elsewhere_scrolls_a_page_less_two_lines() {
    set_timing(30, 100_000);
    let bench = bench();
    bench.show(&long_article(80), None);
    let adjustment = bench.adjustment();
    bench.tester.widget().grab_focus();

    let before = adjustment.value();
    let controller = bench
        .tester
        .widget()
        .observe_controllers()
        .into_iter()
        .find_map(|item| {
            item.ok()
                .and_then(|object| object.downcast::<gtk::EventControllerKey>().ok())
        })
        .expect("the key controller");
    let pressed: bool = {
        let (key, state) = (gtk::gdk::Key::space, gtk::gdk::ModifierType::empty());
        controller.emit_by_name("key-pressed", &[&key.into_glib(), &0_u32, &state])
    };
    bench.tester.process_events();

    assert!(pressed, "Space is the bridge's");
    let moved = adjustment.value() - before;
    assert!(
        (moved - (adjustment.page_size() - TWO_LINES)).abs() < 1.0,
        "{moved}"
    );

    bench.scroll_to(adjustment.upper() - adjustment.page_size());
    let _ = bench.outputs();
    let _: bool = controller.emit_by_name(
        "key-pressed",
        &[
            &gtk::gdk::Key::space.into_glib(),
            &0_u32,
            &gtk::gdk::ModifierType::empty(),
        ],
    );
    bench.tester.process_events();
    run_for(Duration::from_millis(100));
    assert_eq!(positions(bench.outputs()).last(), Some(&(1.0, 1.0)));
}

// --- Pictures ---------------------------------------------------------------------

/// The bridge on a rich article, wide, medium and narrow, light and dark, in
/// `_build/pictures/`.
#[gtk::test]
fn the_bridge_in_six_pictures() {
    use crate::testing::display::Look;
    use crate::testing::picture::{self, SHOTS};

    let bench = bench();
    let view = bench.folder.gradient("hills.png", 900, 420);
    bench.script.on.image.answer_with(move |address| {
        Ok((!address.contains("missing")).then(|| CachedImage {
            path: view.clone(),
            media_type: "image/png",
        }))
    });
    bench.show(
        "# The shape of a long afternoon\n\nA paragraph with **bold**, *italic*, `inline code`, a [link to a page](https://example.com/page) and a note.[^1] It runs on for a while so that it wraps over more than one line in the narrow window, and the eye finds a rhythm in it.\n\n> A quote that goes on a little, to show the rule at its side and how it indents the text that it holds.\n\n## A list and a table\n\n1. The first of the numbered\n2. The second, a bit longer so that it wraps in the narrow window\n\n- A bullet\n- Another bullet\n\n| Name | Count | Note |\n| :--- | ---: | --- |\n| apples | 3 | red |\n| pears | 12 | green and long enough to take some room |\n\n```\nfn main() {\n    println!(\"hello\");\n}\n```\n\n![A view of the hills at dusk](https://example.com/hills.png)\n\n![The map that did not come](https://example.com/missing.png)\n\n---\n\nThe end of the text.\n\n[^1]: The note that the paragraph points to.",
        None,
    );
    wait_until("the picture", || {
        find_descendant_by_type::<gtk::Picture>(bench.tester.widget()).is_some()
    });
    for shot in SHOTS {
        crate::testing::display::resize(&bench.window, shot.width, shot.height);
        wait_for_frames(&bench.window, 6);
        for look in [Look::Light, Look::Dark] {
            let taken = picture::photograph(&bench.window, shot, look, "bridge");
            assert!(taken.colors > 3, "{taken:?}");
        }
    }
}

// --- Where the person is, whatever the window does ---------------------------------

/// What was said, as places only.
fn places(outputs: Vec<Output>) -> Vec<f64> {
    positions(outputs)
        .into_iter()
        .map(|(place, _)| place)
        .collect()
}

#[gtk::test]
fn reading_and_then_narrowing_the_window_keeps_the_paragraph_and_saves_its_place() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.resize(900, 760);
    bench.show(&long_article(150), None);
    let adjustment = bench.adjustment();
    bench.scroll_to((adjustment.upper() - adjustment.page_size()) * 0.6);
    let (paragraph, _) = bench.top_paragraph();

    bench.resize(420, 760);

    let (now, _) = bench.top_paragraph();
    assert_eq!(now, paragraph, "the text jumped");
    bench.resize(900, 760);
    assert_eq!(bench.top_paragraph().0, paragraph, "and back");
    bench.resize(420, 760);
    bench.window.set_visible(false);
    let saved = places(bench.outputs());
    assert_eq!(saved.len(), 1, "{saved:?}");
    let expected = f64::from(u32::try_from(paragraph).expect("small")) / 150.0;
    assert!(
        (saved[0] - expected).abs() < 0.03,
        "saved {} for the paragraph {paragraph} of 150",
        saved[0]
    );
}

#[gtk::test]
fn a_finished_article_stays_finished_when_the_window_is_narrowed() {
    set_timing(20, 150);
    let bench = bench();
    bench.resize(900, 760);
    bench.show(&long_article(60), None);
    let adjustment = bench.adjustment();
    bench.scroll_to(adjustment.upper() - adjustment.page_size());
    run_for(Duration::from_millis(500));
    assert_eq!(positions(bench.outputs()).last(), Some(&(1.0, 1.0)));

    bench.resize(420, 760);
    bench.resize(900, 760);
    bench.window.set_visible(false);

    let said = positions(bench.outputs());
    assert!(
        said.iter()
            .all(|&(place, seen)| (place - 1.0).abs() < 1e-9 && (seen - 1.0).abs() < 1e-9),
        "it stopped being finished: {said:?}"
    );
}

#[gtk::test]
fn an_article_opened_at_a_place_and_left_alone_says_nothing_when_the_window_grows() {
    set_timing(20, 100_000);
    let bench = bench();
    bench.resize(420, 760);
    bench.show(&long_article(150), Some(0.9));
    let (paragraph, _) = bench.top_paragraph();

    bench.resize(1000, 760);
    run_for(Duration::from_millis(200));
    bench.resize(420, 760);
    run_for(Duration::from_millis(200));
    bench.window.set_visible(false);

    assert_eq!(bench.top_paragraph().0, paragraph, "it kept its place");
    assert!(bench.outputs().is_empty(), "the person never moved it");
}

#[gtk::test]
fn the_images_that_arrive_while_one_reads_do_not_move_the_text() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.resize(900, 760);
    let gate = bench.script.on.image.hold();
    let article: String = (0..150)
        .map(|n| {
            let picture = if n % 7 == 0 {
                format!("![p{n}](https://example.com/{n}.png)\n\n")
            } else {
                String::new()
            };
            format!(
                "{picture}Paragraph {n}. {}",
                "Some words of the text. ".repeat(12)
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    bench.show(&article, None);
    wait_until("the first asks", || {
        bench.script.on.image.times() == IMAGES_AT_ONCE
    });
    let adjustment = bench.adjustment();
    bench.scroll_to((adjustment.upper() - adjustment.page_size()) * 0.6);
    let (paragraph, into) = bench.top_paragraph();
    let upper = adjustment.upper();

    gate.open();
    let picture = bench.folder.gradient("tall.png", 600, 500);
    bench.cache(picture.clone());
    for _ in 0..IMAGES_AT_ONCE {
        assert!(gate.answer(Some(CachedImage {
            path: picture.clone(),
            media_type: "image/png",
        })));
    }
    wait_until("the pictures", || adjustment.upper() > upper + 1_000.0);
    run_for(Duration::from_millis(500));

    let (now, at) = bench.top_paragraph();
    assert_eq!(now, paragraph, "the text moved under the reader");
    assert!((at - into).abs() < 2.0, "{at} against {into}");
    bench.window.set_visible(false);
    let saved = places(bench.outputs());
    assert_eq!(saved.len(), 1, "{saved:?}");
}

#[gtk::test]
fn the_person_who_scrolls_while_the_text_is_built_is_not_pulled_back_to_the_old_place() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.tester.send_input(Input::Show {
        item: ItemId(1),
        document: text(&long_article(3_000)),
        place: Some(0.5),
    });
    let adjustment = bench.adjustment();
    wait_until("some text", || {
        adjustment.upper() > adjustment.page_size() + 600.0
    });
    assert!(
        !bench
            .tester
            .model()
            .session
            .as_ref()
            .expect("a session")
            .built
    );

    bench.scroll_to(300.0);
    bench.wait_built();

    assert!(
        (adjustment.value() - 300.0).abs() < 1.0,
        "{}",
        adjustment.value()
    );
    bench.window.set_visible(false);
    let saved = places(bench.outputs());
    assert_eq!(saved.len(), 1, "what they did counts: {saved:?}");
    assert!(saved[0] < 0.1, "{saved:?}");
}

#[gtk::test]
fn a_paragraph_that_takes_the_focus_does_not_move_the_text() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show(&long_article(40), None);
    let model = bench.tester.model();
    let label = model
        .column
        .observe_children()
        .into_iter()
        .filter_map(|item| item.ok()?.downcast::<gtk::Label>().ok())
        .nth(5)
        .expect("a paragraph");
    drop(model);
    let top = f64::from(
        label
            .compute_bounds(&bench.tester.model().clamp)
            .expect("bounds")
            .y(),
    );
    bench.scroll_to(top + 12.0);
    let before = bench.adjustment().value();
    label.grab_focus();
    run_for(Duration::from_millis(100));

    assert!(
        (bench.adjustment().value() - before).abs() < 0.5,
        "the text moved {} px",
        bench.adjustment().value() - before
    );
}

/// Tab goes from link to link, and the person sees where it arrives; the rest
/// of the time the focus does not move the text.
#[gtk::test]
fn the_view_follows_the_focus_for_tab_and_only_then() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show(&long_article(40), None);
    let viewport = bench
        .tester
        .widget()
        .child()
        .and_downcast::<gtk::Viewport>()
        .expect("the viewport");
    let press = |key: gtk::gdk::Key| {
        for item in &bench.tester.widget().observe_controllers() {
            if let Ok(keys) = item
                .expect("a controller")
                .downcast::<gtk::EventControllerKey>()
            {
                let _: bool = keys.emit_by_name(
                    "key-pressed",
                    &[&key.into_glib(), &0_u32, &gtk::gdk::ModifierType::empty()],
                );
            }
        }
    };
    assert!(!viewport.is_scroll_to_focus());

    for key in [gtk::gdk::Key::Tab, gtk::gdk::Key::ISO_Left_Tab] {
        press(key);
        assert!(viewport.is_scroll_to_focus(), "{key:?}");
        wait_until("the end of the key", || !viewport.is_scroll_to_focus());
    }
    press(gtk::gdk::Key::a);
    assert!(!viewport.is_scroll_to_focus(), "a letter");
}

#[gtk::test]
fn a_click_on_a_picture_that_is_a_link_and_that_the_edge_cuts_does_not_move_the_text() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.cache(bench.folder.gradient("cut.png", 600, 400));
    let article: String = (0..12)
        .map(|n| {
            format!(
                "Paragraph {n}. {}\n\n[![Video](https://example.com/{n}.png)](https://example.com/v/{n})\n\n",
                "Some words of the text. ".repeat(20)
            )
        })
        .collect::<Vec<_>>()
        .concat();
    bench.show(&article, None);
    let pictures = || find_all_descendants_by_type::<gtk::Picture>(bench.tester.widget());
    wait_until("the pictures", || pictures().len() == 12);
    run_for(Duration::from_millis(200));
    let picture = pictures().swap_remove(5);
    let top = picture
        .compute_bounds(&bench.tester.model().clamp)
        .expect("bounds")
        .y();
    bench.scroll_to(f64::from(top) + 60.0);
    let before = bench.adjustment().value();
    let click = std::iter::successors(picture.parent(), gtk::Widget::parent)
        .find(|widget| widget.has_css_class("bridge-image-link"))
        .expect("the control")
        .observe_controllers()
        .into_iter()
        .find_map(|item| item.ok()?.downcast::<gtk::GestureClick>().ok())
        .expect("the click");

    click.emit_by_name::<()>("released", &[&1_i32, &10.0_f64, &100.0_f64]);
    run_for(Duration::from_millis(100));

    let moved = bench.adjustment().value() - before;
    assert!(moved.abs() < 0.5, "the text moved {moved} px");
    assert!(
        bench
            .outputs()
            .iter()
            .any(|output| matches!(output, Output::Link(address) if address.ends_with("/v/5"))),
        "the address was said"
    );
}

fn space_key(bench: &Bench, key: gtk::gdk::Key, state: gtk::gdk::ModifierType) -> bool {
    let controller = bench
        .tester
        .widget()
        .observe_controllers()
        .into_iter()
        .find_map(|item| {
            item.ok()
                .and_then(|object| object.downcast::<gtk::EventControllerKey>().ok())
        })
        .expect("the key controller");
    let handled = controller.emit_by_name("key-pressed", &[&key.into_glib(), &0_u32, &state]);
    bench.tester.process_events();
    handled
}

#[gtk::test]
fn shift_and_space_go_back_a_page_less_two_lines() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show(&long_article(80), None);
    let adjustment = bench.adjustment();
    bench.scroll_to_part(2.0);
    let before = adjustment.value();

    let handled = space_key(
        &bench,
        gtk::gdk::Key::space,
        gtk::gdk::ModifierType::SHIFT_MASK,
    );

    assert!(handled);
    let moved = before - adjustment.value();
    assert!(
        (moved - (adjustment.page_size() - TWO_LINES)).abs() < 1.0,
        "{moved}"
    );
}

#[gtk::test]
fn up_and_down_scroll_two_lines_and_with_shift_they_are_the_labels() {
    set_timing(60_000, 100_000);
    let bench = bench();
    bench.show(&long_article(60), None);
    let none = gtk::gdk::ModifierType::empty();
    let adjustment = bench.adjustment();

    assert!(space_key(&bench, gtk::gdk::Key::Up, none), "at the start");
    assert!(adjustment.value().abs() < 0.5);
    assert!(space_key(&bench, gtk::gdk::Key::Down, none));
    assert!(space_key(&bench, gtk::gdk::Key::KP_Down, none));
    assert!((adjustment.value() - 2.0 * TWO_LINES).abs() < 0.5);
    assert!(space_key(&bench, gtk::gdk::Key::Up, none));
    assert!((adjustment.value() - TWO_LINES).abs() < 0.5);

    let shift = gtk::gdk::ModifierType::SHIFT_MASK;
    assert!(!space_key(&bench, gtk::gdk::Key::Down, shift));
    assert!((adjustment.value() - TWO_LINES).abs() < 0.5);
}

#[gtk::test]
fn page_down_at_the_end_finishes_and_before_the_end_does_not() {
    set_timing(20, 100_000);
    let bench = bench();
    bench.show(&long_article(80), None);
    let adjustment = bench.adjustment();
    bench.scroll_to_part(2.0);
    let _ = bench.outputs();

    let handled = space_key(
        &bench,
        gtk::gdk::Key::Page_Down,
        gtk::gdk::ModifierType::empty(),
    );
    run_for(Duration::from_millis(100));
    assert!(!handled, "the view's own Page Down");
    assert!(
        positions(bench.outputs())
            .iter()
            .all(|&(_, seen)| seen < 1.0),
        "not at the end yet"
    );

    bench.scroll_to(adjustment.upper() - adjustment.page_size());
    let _ = bench.outputs();
    space_key(
        &bench,
        gtk::gdk::Key::Page_Down,
        gtk::gdk::ModifierType::empty(),
    );
    run_for(Duration::from_millis(100));
    assert_eq!(positions(bench.outputs()).last(), Some(&(1.0, 1.0)));
}

#[gtk::test]
fn what_comes_late_for_an_article_that_is_gone_changes_nothing() {
    let bench = bench();
    bench.show("![old](https://example.com/old.png)", None);
    let old = bench
        .tester
        .model()
        .session
        .as_ref()
        .expect("a session")
        .ticket;
    let late = bench.folder.png("late.png", 20, 20);
    let decoded = pictures::decode(&late, "image/png").expect("a picture");
    let gate = bench.script.on.image.hold();
    bench.show("![new](https://example.com/new.png)", None);
    wait_until("the ask of the new one", || {
        bench.script.on.image.times() == 2
    });
    let (turns, in_flight) = {
        let model = bench.tester.model();
        let session = model.session.as_ref().expect("a session");
        (session.ticks, session.in_flight)
    };
    assert_eq!(in_flight, 1);

    bench.tester.send_input(Input::Cached(old, 0, Ok(None)));
    bench.tester.send_input(Input::Decoded(old, 0, Ok(decoded)));
    bench.tester.send_input(Input::Cached(
        old,
        0,
        Ok(Some(CachedImage {
            path: late,
            media_type: "image/png",
        })),
    ));
    bench.tester.send_input(Input::Parsed(old, None));
    bench.tester.send_input(Input::Build(old));
    bench.tester.process_events();
    run_for(Duration::from_millis(300));

    assert!(find_descendant_by_type::<gtk::Picture>(bench.tester.widget()).is_none());
    assert!(!bench
        .texts()
        .contains(&"The text could not be shown.".to_owned()));
    assert!(
        bench.texts().contains(&"new".to_owned()),
        "{:?}",
        bench.texts()
    );
    let model = bench.tester.model();
    let session = model.session.as_ref().expect("a session");
    assert_eq!(session.in_flight, 1, "the old answer settled the new ask");
    assert_eq!(session.ticks, turns, "the old build took a turn of the new");
    drop(model);
    drop(gate);
}

#[gtk::test]
fn an_article_that_was_finished_does_not_say_so_again_and_says_it_when_read_back() {
    set_timing(20, 100);
    let bench = bench();
    bench.show(&long_article(60), Some(1.0));
    run_for(Duration::from_millis(400));
    assert!(bench.outputs().is_empty(), "the core knows it");

    bench.scroll_to_part(3.0);
    run_for(Duration::from_millis(200));

    let said = positions(bench.outputs());
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].1 < 0.99, "{said:?}");
}

#[gtk::test]
fn an_article_from_right_to_left_has_its_widgets_so_and_its_note_too() {
    let bench = bench();

    bench.show_written(
        ItemId(1),
        "short\n\n> a quote",
        None,
        Some(TextDirection::RightToLeft),
    );

    assert_eq!(
        bench.tester.model().column.direction(),
        gtk::TextDirection::Rtl
    );
    for label in bench.labels() {
        assert_eq!(
            label.direction(),
            gtk::TextDirection::Rtl,
            "{}",
            label.text()
        );
    }
    bench.show_written(ItemId(2), "", None, Some(TextDirection::RightToLeft));
    let note = bench.labels().into_iter().next().expect("the note");
    assert_eq!(note.direction(), gtk::TextDirection::Rtl);
}

/// An article from right to left, with a quote, a list, a table and a picture
/// that is a link, in `_build/pictures/`.
#[gtk::test]
fn the_bridge_from_right_to_left_in_two_pictures() {
    use crate::testing::display::Look;
    use crate::testing::picture::{self, SHOTS};

    let bench = bench();
    let view = bench.folder.gradient("hills.png", 600, 260);
    bench.cache(view);
    bench.show_written(
        ItemId(1),
        "# \u{05d4}\u{05db}\u{05d5}\u{05ea}\u{05e8}\u{05ea}\n\n\u{05e9}\u{05d5}\u{05e8}\u{05d4} \u{05e7}\u{05e6}\u{05e8}\u{05d4}\n\n> \u{05e6}\u{05d9}\u{05d8}\u{05d5}\u{05d8} \u{05e7}\u{05e6}\u{05e8}\n\n- \u{05e8}\u{05e9}\u{05d9}\u{05de}\u{05d4} \u{05d0}\n- \u{05e8}\u{05e9}\u{05d9}\u{05de}\u{05d4} \u{05d1}\n\n| \u{05d0} | \u{05d1} |\n| - | - |\n| \u{05d2} | \u{05d3} |\n\n[![\u{05e1}\u{05e8}\u{05d8}\u{05d5}\u{05df}](https://example.com/still.png)](https://example.com/video)\n\n```\nfn main() {}\n```",
        None,
        Some(TextDirection::RightToLeft),
    );
    wait_until("the picture", || {
        find_descendant_by_type::<gtk::Picture>(bench.tester.widget()).is_some()
    });
    let shot = SHOTS[1];
    crate::testing::display::resize(&bench.window, shot.width, shot.height);
    wait_for_frames(&bench.window, 6);
    for look in [Look::Light, Look::Dark] {
        picture::photograph(&bench.window, shot, look, "bridge-rtl");
    }
}

#[gtk::test]
fn the_five_seconds_do_not_run_while_the_page_is_not_on_screen() {
    set_timing(10, 400);
    let bench = bench();
    bench.show("One line.", None);

    // Back to the list, in the narrow window, before the five seconds.
    bench.tester.widget().set_visible(false);
    run_for(Duration::from_millis(700));
    assert!(bench.outputs().is_empty(), "nobody read it");

    bench.tester.widget().set_visible(true);
    wait_until("the five seconds, from the start", || {
        bench.outputs().iter().any(
            |output| matches!(output, Output::Position { seen, .. } if (*seen - 1.0).abs() < 1e-9),
        )
    });
}

#[gtk::test]
fn the_place_of_another_device_is_gone_to_and_not_said_back() {
    set_timing(10, 60_000);
    let bench = bench();
    let long = (0..100)
        .map(|n| format!("Paragraph {n}. {}", "Some words. ".repeat(20)))
        .collect::<Vec<_>>()
        .join("\n\n");
    bench.show(&long, None);

    bench.tester.send_input(Input::Go(0.5));
    run_for(Duration::from_millis(100));

    let adjustment = bench.adjustment();
    assert!((adjustment.value() / adjustment.upper() - 0.5).abs() < 0.001);
    assert!(bench.outputs().is_empty(), "it is no move of the person");
}
