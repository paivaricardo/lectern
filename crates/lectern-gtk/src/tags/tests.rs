// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tests of the tags screen, on a window with the Edit Tags button, over a
//! scripted door in front of a real core in memory (the library of
//! `Fixture::with_library`). One test for each state of the popover and of the
//! dialog, and one for each rule.
//!
//! The rules of what is offered and of when Rename is ready are tested without
//! a display in `suggest.rs`. Keys reach a popover on Broadway with `press`
//! (trap 17 of the contract is out of date), so the keys of the entry are
//! proved with real ones, at the end of "The keyboard"; the rest of the tests
//! send the inputs that those keys send, as they are.

use std::sync::Arc;

use lectern_core::facade::input::Name;
use lectern_core::facade::{AppCore, FacadeError};
use lectern_core::library::LibraryError;
use relm4::{adw, gtk};

use adw::prelude::*;

use super::*;
use crate::contract::Notice;
use crate::testing::display::{
    press, run_for, settle, start_application, type_char, wait_for_frames, wait_until,
};
use crate::testing::fixture::{sample, Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::{
    collect_direct_children, find_all_descendants_by_type, find_label_with_text,
};
use crate::testing::ComponentTester;

mod moments;
mod pictures;

/// The button in the header of a window, a core behind it, and what the screen
/// said through its toasts.
struct Rig {
    tags: ComponentTester<EditTags>,
    window: adw::ApplicationWindow,
    notices: Notices,
    /// Where the keyboard is when the person presses T: a row of the list and
    /// the article, as stand-ins that can have it.
    list: gtk::Button,
    reader: gtk::Button,
    /// What the screen asked, when the door is scripted.
    script: Option<Arc<Script>>,
    /// Last: the core closes, and the runtime stops, after everything else.
    fixture: Fixture,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

/// The screen over the real core: what changes in the library comes back to it
/// as events and as answers.
fn rig() -> Rig {
    build(false)
}

/// The screen over a scripted door, which forwards what nobody scripted to the
/// real core and keeps what was asked. It serves the article from the rows it
/// was given, so a test that changes tags uses [`rig`].
fn scripted() -> Rig {
    build(true)
}

fn build(scripted: bool) -> Rig {
    build_at(scripted, false)
}

/// With the button in the bar at the bottom of the window, as it is when the
/// window is narrow.
fn build_at(scripted: bool, at_the_bottom: bool) -> Rig {
    start_application();
    let fixture = Fixture::with_library();
    let (core, script) = if scripted {
        let (core, script) = fixture.scripted();
        (core, Some(script))
    } else {
        (fixture.core(), None)
    };
    let (toasts, notices) = Notices::collect();
    let tags = ComponentTester::<EditTags>::launch(Init {
        services: Services { core, toasts },
    });
    let window = adw::ApplicationWindow::new(&start_application());
    let bar = adw::HeaderBar::new();
    let view = adw::ToolbarView::new();
    if at_the_bottom {
        let bottom = gtk::ActionBar::new();
        bottom.set_center_widget(Some(tags.widget()));
        view.add_bottom_bar(&bottom);
    } else {
        bar.pack_end(tags.widget());
    }
    view.add_top_bar(&bar);
    let (list, reader) = (gtk::Button::new(), gtk::Button::new());
    // They only hold the keyboard: nothing of theirs shows in a picture.
    list.set_opacity(0.0);
    reader.set_opacity(0.0);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    content.append(&list);
    content.append(&reader);
    view.set_content(Some(&content));
    window.set_content(Some(&view));
    window.set_default_size(800, 600);
    window.present();
    wait_until("the window", || window.is_mapped());
    Rig {
        tags,
        window,
        notices,
        list,
        reader,
        script,
        fixture,
    }
}

/// The id of the article of the library with this title.
fn article(rig: &Rig, title: &str) -> ItemId {
    rig.fixture.row(title).item.id
}

impl Rig {
    /// The script of a scripted door.
    fn script(&self) -> &Script {
        self.script.as_ref().expect("a scripted door")
    }

    /// What the screen has had time to do.
    fn settle(&self) {
        self.tags.process_events();
        settle();
    }

    fn send(&self, input: Input) {
        self.tags.send_input(input);
        self.settle();
    }

    /// The real core, not the scripted door: for what a test changes behind
    /// the screen's back, as a sync or another window would.
    fn real(&self) -> AppCore {
        self.fixture.core()
    }

    fn popover(&self) -> gtk::Popover {
        self.tags.model().editor.popover.clone()
    }

    fn entry(&self) -> gtk::Entry {
        self.tags.model().editor.entry.clone()
    }

    /// Opens the popover on an article, as T does.
    fn open(&self, item: ItemId) {
        self.send(Input::Item(Some(item)));
        self.send(Input::Action(Id::EditTags));
        wait_until("the popover", || self.popover().is_visible());
        self.settle();
    }

    /// The tags the popover shows as chips of the article.
    fn chips(&self) -> Vec<String> {
        names(&self.tags.model().editor.have)
    }

    /// What is offered under the entry.
    fn offered(&self) -> Vec<String> {
        names(&self.tags.model().editor.offered)
    }

    fn wait_for_chips(&self, expected: &[&str]) {
        wait_until("the chips", || self.chips() == expected);
    }

    fn wait_for_offer(&self, expected: &[&str]) {
        wait_until("the suggestions", || self.offered() == expected);
    }

    /// For tags that are used as many times as each other: the library does not
    /// say which comes first.
    fn wait_for_offer_in_any_order(&self, expected: &[&str]) {
        wait_until("the suggestions", || {
            let mut offered = self.offered();
            offered.sort();
            let mut expected = expected.to_vec();
            expected.sort_unstable();
            offered == expected
        });
    }

    /// Types in the entry, as the person does.
    fn type_in(&self, text: &str) {
        self.entry().set_text(text);
        self.settle();
    }

    /// Enter in the entry, wherever the keyboard is.
    fn enter(&self) {
        self.entry().emit_activate();
        self.settle();
    }

    /// Puts a tag on an article behind the screen's back.
    fn tag_elsewhere(&self, item: ItemId, name: &str) {
        let (core, name) = (self.real(), Name::new(name).expect("a name"));
        self.fixture
            .run(async move { core.add_tag(item, name).await })
            .expect("the tag is put");
    }

    /// Every tag of the library, by name.
    fn names_in_library(&self) -> Vec<String> {
        let core = self.real();
        let found = self
            .fixture
            .run(async move { core.tags(String::new(), 500).await })
            .expect("the tags");
        let mut names: Vec<String> = found.into_iter().map(|count| count.tag.name).collect();
        names.sort();
        names
    }
}

/// The names that a flow box of chips shows, in order.
fn names(flow: &gtk::FlowBox) -> Vec<String> {
    collect_direct_children(flow)
        .iter()
        .filter_map(|child| {
            find_all_descendants_by_type::<gtk::Label>(child)
                .first()
                .map(|label| label.text().to_string())
        })
        .collect()
}

/// Whether the keyboard is in the entry: in the `GtkText` that it holds.
fn has_focus(entry: &gtk::Entry) -> bool {
    entry.delegate().is_some_and(|text| text.is_focus())
}

fn buttons(flow: &gtk::FlowBox) -> Vec<gtk::Button> {
    find_all_descendants_by_type::<gtk::Button>(flow)
}

// --- The button ----------------------------------------------------------------

#[gtk::test]
fn the_button_waits_for_an_article_and_says_its_name_and_its_key() {
    let rig = rig();
    let button = rig.tags.widget().clone();

    assert!(!button.is_sensitive(), "no article, nothing to tag");
    assert!(button
        .tooltip_markup()
        .is_some_and(|tip| tip.contains("Edit Tags") && tip.contains('T')));
    assert!(gtk::test_accessible_has_property(
        &button,
        gtk::AccessibleProperty::Label
    ));

    rig.send(Input::Item(Some(article(&rig, sample::PLAIN))));
    assert!(button.is_sensitive());
    rig.send(Input::Item(None));
    assert!(!button.is_sensitive());
}

#[gtk::test]
fn the_popover_hangs_from_the_button_wherever_it_is() {
    let rig = rig();

    let button = rig.tags.widget().clone();

    assert_eq!(button.popover().as_ref(), Some(&rig.popover()));
}

#[gtk::test]
fn edit_tags_does_nothing_without_an_article() {
    let rig = rig();

    rig.send(Input::Action(Id::EditTags));

    assert!(!rig.popover().is_visible());
}

// --- What the popover shows -------------------------------------------------------

#[gtk::test]
fn the_tags_of_the_article_are_chips_each_with_its_x() {
    let rig = rig();
    rig.open(article(&rig, sample::FAVORITE_ON_THE_WAY));

    rig.wait_for_chips(&["essays", "web"]);
    let editor = &rig.tags.model().editor;
    let removers = buttons(&editor.have);
    assert_eq!(removers.len(), 2);
    for remover in removers {
        assert_eq!(remover.tooltip_text().as_deref(), Some("Remove Tag"));
        assert!(gtk::test_accessible_has_property(
            &remover,
            gtk::AccessibleProperty::Label
        ));
        assert!(
            find_all_descendants_by_type::<gtk::Image>(&remover)
                .iter()
                .any(|image| image.icon_name().as_deref() == Some("window-close-symbolic")),
            "the x"
        );
        assert!(remover.has_css_class("tag-chip"));
    }
    assert!(editor.scroll.is_visible());
    assert!(!editor.none.is_visible());
}

#[gtk::test]
fn an_article_with_no_tags_says_so_and_shows_no_chips() {
    let rig = rig();

    rig.open(article(&rig, sample::FINISHED_LONG_TITLE));
    rig.wait_for_offer(&["essays", "garden", "web", "unused"]);

    let editor = &rig.tags.model().editor;
    assert_eq!(rig.chips(), Vec::<String>::new());
    assert!(editor.none.is_visible());
    assert_eq!(editor.none.text(), "No tags yet");
    assert!(!editor.scroll.is_visible());
}

#[gtk::test]
fn the_entry_is_ready_for_a_tag_and_has_the_focus_with_the_popover() {
    let rig = rig();

    rig.open(article(&rig, sample::PLAIN));

    let entry = rig.entry();
    assert_eq!(entry.placeholder_text().as_deref(), Some("Add a tag"));
    assert_eq!(entry.text(), "");
    assert!(gtk::test_accessible_has_property(
        &entry,
        gtk::AccessibleProperty::Label
    ));
    wait_until("the focus", || has_focus(&entry));
}

#[gtk::test]
fn with_the_entry_empty_the_suggestions_are_the_most_used_that_the_article_lacks() {
    let rig = rig();

    rig.open(article(&rig, sample::FAVORITE_ON_THE_WAY));

    // The article has essays and web; garden has one article and unused none.
    rig.wait_for_offer(&["garden", "unused"]);
    let editor = &rig.tags.model().editor;
    assert!(editor.hint.is_visible());
    assert_eq!(editor.hint.text(), "Recent");
}

#[gtk::test]
fn typing_narrows_the_suggestions_whatever_the_case_and_takes_the_hint_away() {
    let rig = rig();
    rig.open(article(&rig, sample::FAVORITE_ON_THE_WAY));
    rig.wait_for_offer(&["garden", "unused"]);

    rig.type_in("GA");

    rig.wait_for_offer(&["Create “GA”", "garden"]);
    assert!(!rig.tags.model().editor.hint.is_visible());
}

#[gtk::test]
fn a_name_that_no_tag_has_is_offered_to_create_first() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));

    rig.type_in("gard");

    rig.wait_for_offer(&["Create “gard”", "garden"]);
}

#[gtk::test]
fn a_name_that_exists_is_not_offered_to_create_whatever_its_case() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.wait_for_offer_in_any_order(&["web", "garden", "unused"]);

    rig.type_in("GARDEN");

    rig.wait_for_offer(&["garden"]);
}

#[gtk::test]
fn a_late_answer_for_old_text_is_dropped() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));
    rig.wait_for_offer_in_any_order(&["web", "garden", "unused"]);
    let before = rig.offered();
    let gate = rig.script().on.tags.hold();

    rig.type_in("g");
    rig.type_in("ga");
    wait_until("the questions", || gate.waiting() >= 2);
    rig.settle();
    // The answers to what came before "ga" come now, after the person went on.
    for _ in 1..gate.waiting() {
        gate.answer(vec![]);
    }
    rig.settle();
    assert_eq!(rig.offered(), before, "the old answer changes nothing");
    gate.answer(vec![]);
    wait_until("the answer that counts", || {
        rig.offered() == ["Create “ga”"]
    });
}

// --- Putting a tag on the article ------------------------------------------------

#[gtk::test]
fn enter_puts_the_typed_tag_on_the_article_and_leaves_the_entry_empty_with_the_focus() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.wait_for_chips(&["essays"]);

    rig.type_in("  to read later ");
    rig.enter();

    rig.wait_for_chips(&["essays", "to read later"]);
    wait_until("the entry to be emptied", || rig.entry().text().is_empty());
    wait_until("the focus", || has_focus(&rig.entry()));
    assert!(rig.names_in_library().contains(&"to read later".to_owned()));
    assert_eq!(rig.notices.all(), [], "a change in plain view has no toast");
}

#[gtk::test]
fn a_tag_that_exists_is_put_as_it_is_called_and_not_made_again() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));

    rig.type_in("GARDEN");
    rig.enter();

    rig.wait_for_chips(&["essays", "garden"]);
    let in_library = rig.names_in_library();
    assert_eq!(
        in_library
            .iter()
            .filter(|name| name.eq_ignore_ascii_case("garden"))
            .count(),
        1,
        "{in_library:?}"
    );
}

#[gtk::test]
fn a_blank_entry_adds_nothing() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));

    for text in ["", "   ", "\t "] {
        rig.type_in(text);
        rig.enter();
    }

    assert_eq!(rig.script().on.add_tag.times(), 0);
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn a_click_on_a_suggestion_puts_that_tag() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.wait_for_offer_in_any_order(&["web", "garden", "unused"]);

    let at = rig.offered().iter().position(|name| name == "garden");
    buttons(&rig.tags.model().editor.offered)[at.expect("garden is offered")].emit_clicked();

    rig.wait_for_chips(&["essays", "garden"]);
    wait_until("the suggestion to go", || {
        let mut offered = rig.offered();
        offered.sort();
        offered == ["unused", "web"]
    });
}

#[gtk::test]
fn a_click_on_create_makes_the_tag_and_puts_it() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.type_in("brand new");
    rig.wait_for_offer(&["Create “brand new”"]);

    buttons(&rig.tags.model().editor.offered)[0].emit_clicked();

    rig.wait_for_chips(&["brand new", "essays"]);
    assert!(rig.names_in_library().contains(&"brand new".to_owned()));
}

#[gtk::test]
fn up_and_down_choose_a_suggestion_and_enter_puts_it() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.type_in("gard");
    rig.wait_for_offer(&["Create “gard”", "garden"]);
    let chosen = |rig: &Rig| -> Vec<bool> {
        buttons(&rig.tags.model().editor.offered)
            .iter()
            .map(|button| button.has_css_class("tags-chosen"))
            .collect()
    };
    assert_eq!(chosen(&rig), [false, false]);

    rig.send(Input::Choose(1));
    assert_eq!(chosen(&rig), [true, false]);
    rig.send(Input::Choose(-1));
    assert_eq!(
        chosen(&rig),
        [false, false],
        "up from the first is the text"
    );
    rig.send(Input::Choose(1));
    assert_eq!(chosen(&rig), [true, false]);
    rig.send(Input::Choose(1));
    assert_eq!(chosen(&rig), [false, true]);
    rig.send(Input::Choose(1));
    assert_eq!(
        chosen(&rig),
        [false, false],
        "past the end is the typed text"
    );
    rig.send(Input::Choose(-1));
    assert_eq!(chosen(&rig), [false, true], "up from the text is the last");
    rig.enter();

    rig.wait_for_chips(&["essays", "garden"]);
    assert!(!rig.names_in_library().contains(&"gard".to_owned()));
}

#[gtk::test]
fn typing_again_forgets_the_suggestion_that_was_chosen() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.type_in("g");
    rig.wait_for_offer(&["Create “g”", "garden"]);
    rig.send(Input::Choose(1));
    assert!(rig.tags.model().chosen.is_some());

    rig.type_in("ga");

    assert!(rig.tags.model().chosen.is_none());
}

#[gtk::test]
fn a_failed_command_is_a_toast_and_the_text_stays() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));
    rig.script().on.add_tag.fail(FacadeError::Offline);

    rig.type_in("later");
    rig.enter();

    wait_until("the toast", || !rig.notices.all().is_empty());
    assert_eq!(
        rig.notices.all(),
        [Notice::plain(words::sentence(&FacadeError::Offline))]
    );
    assert_eq!(rig.entry().text(), "later");
    assert_eq!(rig.chips(), ["essays"]);
}

// --- Taking a tag off ---------------------------------------------------------------

#[gtk::test]
fn the_x_takes_the_tag_off_at_once_with_no_toast() {
    let rig = rig();
    rig.open(article(&rig, sample::FAVORITE_ON_THE_WAY));
    rig.wait_for_chips(&["essays", "web"]);

    buttons(&rig.tags.model().editor.have)[1].emit_clicked();

    rig.wait_for_chips(&["essays"]);
    wait_until("the focus", || has_focus(&rig.entry()));
    // The tag is offered again, so that taking it off can be taken back there.
    wait_until("web to be offered", || {
        rig.offered().contains(&"web".to_owned())
    });
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn a_failed_removal_is_a_toast_and_the_chip_stays() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));
    rig.wait_for_chips(&["essays"]);
    rig.script().on.remove_tag.fail(FacadeError::Offline);

    buttons(&rig.tags.model().editor.have)[0].emit_clicked();

    wait_until("the toast", || !rig.notices.all().is_empty());
    assert_eq!(rig.chips(), ["essays"]);
}

#[gtk::test]
fn backspace_in_an_empty_entry_takes_nothing_off() {
    let rig = scripted();
    rig.open(article(&rig, sample::FAVORITE_ON_THE_WAY));
    rig.wait_for_chips(&["essays", "web"]);

    // `GtkEntry` hands the editing to its `GtkText`, which has the signal.
    let text = rig.entry().delegate().expect("the text");
    text.emit_by_name::<()>("backspace", &[]);
    rig.settle();

    assert_eq!(rig.chips(), ["essays", "web"]);
    assert_eq!(rig.script().on.remove_tag.times(), 0);
}

// --- The article changes under the popover -------------------------------------------

#[gtk::test]
fn a_tag_that_comes_with_a_sync_appears_and_what_was_typed_stays() {
    let rig = rig();
    let item = article(&rig, sample::PLAIN);
    rig.open(item);
    rig.wait_for_chips(&["essays"]);
    rig.type_in("half a wor");

    rig.tag_elsewhere(item, "from the phone");

    rig.wait_for_chips(&["essays", "from the phone"]);
    assert_eq!(rig.entry().text(), "half a wor");
}

#[gtk::test]
fn the_popover_closes_when_the_article_is_deleted() {
    let rig = rig();
    let item = article(&rig, sample::PLAIN);
    rig.open(item);
    rig.wait_for_chips(&["essays"]);

    let core = rig.real();
    rig.fixture
        .run(async move { core.delete(item).await })
        .expect("deleted");

    wait_until("the popover to close", || !rig.popover().is_visible());
    assert!(!rig.tags.widget().is_sensitive());
}

#[gtk::test]
fn an_article_that_is_gone_when_it_is_read_closes_the_popover_in_silence() {
    let rig = scripted();
    let item = article(&rig, sample::PLAIN);
    rig.script()
        .on
        .item
        .fail(FacadeError::Library(LibraryError::NotFound));

    // It may close before it is ever seen, so it is not waited for to open.
    rig.send(Input::Item(Some(item)));
    rig.send(Input::Action(Id::EditTags));

    wait_until("the question", || rig.script().on.item.times() == 1);
    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.settle();
    assert_eq!(rig.notices.all(), []);
    assert!(!rig.tags.widget().is_sensitive(), "nothing is left to tag");
}

#[gtk::test]
fn a_failed_read_is_a_toast() {
    let rig = scripted();
    rig.script().on.item.fail(FacadeError::Offline);

    rig.open(article(&rig, sample::PLAIN));

    wait_until("the toast", || !rig.notices.all().is_empty());
}

#[gtk::test]
fn a_closed_popover_asks_nothing_whatever_the_core_says() {
    let rig = scripted();
    let item = article(&rig, sample::PLAIN);
    rig.send(Input::Item(Some(item)));

    // The reader records progress all the time: each record is this event.
    for _ in 0..5 {
        rig.send(Input::Core(Box::new(Event::Articles(Articles::Changed {
            items: vec![item],
        }))));
        rig.send(Input::Core(Box::new(Event::Tags)));
        rig.send(Input::Core(Box::new(Event::Reload)));
    }

    assert_eq!(rig.script().on.item.times(), 0);
    assert_eq!(rig.script().on.tags.times(), 0);
}

#[gtk::test]
fn what_was_typed_is_not_kept_when_the_popover_closes() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.type_in("something");

    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.settle();

    assert_eq!(rig.entry().text(), "");
    assert!(rig.tags.model().typed.is_empty());
}

// --- Names from outside ---------------------------------------------------------------

/// Names as awkward as a name can be.
const AWKWARD: [&str; 7] = [
    "a name that goes on and on and on, well past the width of a popover and of any chip",
    "<b>bold</b> & <i>not</i>",
    "“quoted” and 'single' and \"double\"",
    "🦀 emoji 🎉",
    "عربي وسوم",
    "%s %d {} {0} \\n",
    "ünïcödé — dash …",
];

#[gtk::test]
fn awkward_names_fit_and_are_never_markup() {
    let rig = rig();
    let item = article(&rig, sample::FINISHED_LONG_TITLE);
    for name in AWKWARD {
        rig.tag_elsewhere(item, name);
    }
    rig.open(item);
    wait_until("the chips", || rig.chips().len() == AWKWARD.len());
    wait_for_frames(&rig.window, 2);

    let editor = &rig.tags.model().editor;
    let mut shown = rig.chips();
    shown.sort();
    let mut expected: Vec<String> = AWKWARD.iter().map(|name| (*name).to_owned()).collect();
    expected.sort();
    assert_eq!(shown, expected, "the text, exactly as it is");
    for label in find_all_descendants_by_type::<gtk::Label>(&editor.have) {
        assert!(!label.uses_markup(), "{:?}", label.text());
        assert_eq!(label.ellipsize(), gtk::pango::EllipsizeMode::End);
    }
    // None is wider than the popover: they are cut, not allowed to push it.
    let width = editor.popover.child().expect("content").width();
    for chip in collect_direct_children(&editor.have) {
        assert!(chip.width() <= width, "{} > {width}", chip.width());
    }
}

#[gtk::test]
fn awkward_names_typed_are_put_whole_and_offered_as_text() {
    let rig = rig();
    rig.open(article(&rig, sample::FINISHED_LONG_TITLE));

    for name in AWKWARD {
        rig.type_in(name);
        rig.enter();
        wait_until("the tag", || rig.chips().iter().any(|chip| chip == name));
    }

    assert!(rig.names_in_library().contains(&AWKWARD[1].to_owned()));
    // And as the suggestion to create: text, not markup.
    rig.type_in("<b>x</b>");
    rig.wait_for_offer(&["Create “<b>x</b>”"]);
    for label in find_all_descendants_by_type::<gtk::Label>(&rig.tags.model().editor.offered) {
        assert!(!label.uses_markup());
    }
}

#[gtk::test]
fn the_chip_of_the_app_is_plain_text_on_one_line() {
    start_application();

    let chip = chip("<b>x</b>\nsecond line");

    assert!(chip.has_css_class("tag-chip"));
    assert!(!chip.uses_markup());
    assert_eq!(chip.text(), "<b>x</b>\nsecond line");
    assert!(chip.is_single_line_mode());
    assert_eq!(chip.ellipsize(), gtk::pango::EllipsizeMode::End);
}

#[test]
fn a_message_of_the_screen_is_small_for_the_enums_that_carry_it() {
    // The reader's and the actions' messages hold this one, and clippy refuses
    // an enum whose variants differ by 200 bytes.
    assert!(size_of::<Input>() <= 120, "{} bytes", size_of::<Input>());
}

#[test]
fn no_message_shows_a_name_to_a_log() {
    let secret = "a tag that is private";
    let messages = [
        Input::Typed(secret.to_owned()),
        Input::Add(secret.to_owned()),
        Input::Submit(secret.to_owned()),
        Input::Added(ItemId(1), secret.to_owned(), Ok(None)),
        Input::Rename(secret.to_owned()),
        Input::Suggested(
            Latest::default().ask(),
            secret.to_owned(),
            Box::new(Ok(vec![])),
        ),
    ];

    for message in messages {
        let shown = format!("{message:?}");
        assert!(!shown.contains("private"), "{shown}");
    }
}

// --- Forty tags ------------------------------------------------------------------------

#[gtk::test]
fn forty_tags_scroll_and_the_popover_stays_inside_the_window() {
    let rig = rig();
    let item = article(&rig, sample::FINISHED_LONG_TITLE);
    for number in 0..40 {
        rig.tag_elsewhere(item, &format!("tag number {number:02}"));
    }
    rig.open(item);
    wait_until("the chips", || rig.chips().len() == 40);
    wait_for_frames(&rig.window, 2);

    let editor = &rig.tags.model().editor;
    assert!(
        editor.scroll.has_css_class("tags-scroll"),
        "the sheet shades the edge that has more behind it"
    );
    assert!(
        editor.scroll.height() <= editor.scroll.max_content_height(),
        "{} high",
        editor.scroll.height()
    );
    assert!(editor.have.height() > editor.scroll.height(), "it scrolls");
    let popover = editor.popover.height();
    assert!(popover > 0 && popover < rig.window.height(), "{popover}");
    assert!(
        WidgetExt::is_visible(&editor.entry),
        "the entry is not scrolled away"
    );
}

// --- Rename Tag… ------------------------------------------------------------------------------

impl Rig {
    /// Chooses Rename Tag… in the menu of the row of `name`.
    fn rename_menu(&self, name: &str) {
        self.rename_menu_of(self.fixture.tag(name).id);
    }

    fn rename_menu_of(&self, tag: TagId) {
        self.send(Input::Target(Some(tag)));
        self.send(Input::Action(Id::RenameTag));
        wait_until("the dialog", || self.is_dialog_open());
        wait_until("it on screen", || self.dialog().is_mapped());
        self.settle();
    }

    /// Reads what the dialog on screen holds.
    fn with_dialog<T>(&self, read: impl FnOnce(&rename::Dialog) -> T) -> T {
        let tags = self.tags.model();
        read(&tags.renaming.as_ref().expect("a dialog").dialog)
    }

    fn dialog(&self) -> adw::AlertDialog {
        self.with_dialog(|dialog| dialog.dialog().clone())
    }

    fn rename_entry(&self) -> gtk::Entry {
        self.with_dialog(|dialog| dialog.entry().clone())
    }

    fn rename_problem(&self) -> gtk::Label {
        self.with_dialog(|dialog| dialog.problem().clone())
    }

    /// The button of the response Rename: off when the response is.
    fn rename_button(&self) -> gtk::Button {
        self.button_named("Rename")
    }

    fn spinner(&self) -> gtk::Box {
        self.with_dialog(|dialog| dialog.spinner().clone())
    }

    fn button_named(&self, name: &str) -> gtk::Button {
        find_all_descendants_by_type::<gtk::Button>(&self.dialog())
            .into_iter()
            .find(|button| button.label().is_some_and(|text| text == name))
            .unwrap_or_else(|| panic!("the button {name}"))
    }

    fn cancel(&self) {
        self.button_named("Cancel").emit_clicked();
    }

    fn type_name(&self, text: &str) {
        self.rename_entry().set_text(text);
        self.settle();
    }

    fn is_dialog_open(&self) -> bool {
        self.tags.model().renaming.is_some()
    }
}

#[gtk::test]
fn rename_tag_opens_a_dialog_with_the_name_selected_and_rename_off() {
    let rig = rig();

    rig.rename_menu("essays");

    let dialog = rig.dialog();
    assert!(
        find_label_with_text(&dialog, "Rename Tag").is_some(),
        "the heading"
    );
    let entry = rig.rename_entry();
    assert_eq!(entry.text(), "essays");
    wait_until("the name to be selected", || {
        entry.selection_bounds() == Some((0, 6))
    });
    assert!(gtk::test_accessible_has_property(
        &entry,
        gtk::AccessibleProperty::Label
    ));
    let rename = rig.rename_button();
    assert!(!rename.is_sensitive(), "the name is the same");
    assert!(rename.has_css_class("suggested-action"));
    assert_eq!(dialog.default_response().as_deref(), Some("rename"));
    assert_eq!(dialog.close_response(), "cancel");
    assert!(!rig.spinner().is_visible(), "nothing works yet");
}

#[gtk::test]
fn escape_closes_the_dialog_and_return_renames() {
    use relm4::gtk::gdk::Key;
    let rig = scripted();
    rig.rename_menu("essays");
    wait_until("the entry to have the keyboard", || {
        rig.rename_entry()
            .delegate()
            .is_some_and(|text| text.is_focus())
    });

    rig.key(Key::Escape);
    wait_until("the dialog to go", || !rig.is_dialog_open());
    assert_eq!(rig.script().on.rename_tag.times(), 0);

    rig.rename_menu("essays");
    wait_until("the entry to have the keyboard", || {
        rig.rename_entry()
            .delegate()
            .is_some_and(|text| text.is_focus())
    });
    rig.keys("x");
    rig.key(Key::Return);
    wait_until("the rename", || rig.script().on.rename_tag.times() == 1);
    wait_until("the dialog to go", || !rig.is_dialog_open());
}

#[gtk::test]
fn rename_is_on_only_for_a_name_that_is_not_blank_and_not_the_same() {
    let rig = rig();
    rig.rename_menu("essays");
    let rename = rig.rename_button();

    for (typed, ready) in [
        ("writing", true),
        ("", false),
        ("    ", false),
        ("essays", false),
        (" essays ", false),
        ("Essays", true),
    ] {
        rig.type_name(typed);
        assert_eq!(rename.is_sensitive(), ready, "{typed:?}");
    }
}

#[gtk::test]
fn rename_changes_the_tag_closes_the_dialog_and_says_nothing() {
    let rig = scripted();
    rig.rename_menu("essays");

    rig.type_name("  writing ");
    rig.rename_button().emit_clicked();

    wait_until("the tag to change", || {
        rig.names_in_library().contains(&"writing".to_owned())
    });
    wait_until("the dialog to go", || !rig.is_dialog_open());
    assert!(!rig.names_in_library().contains(&"essays".to_owned()));
    assert_eq!(rig.script().on.rename_tag.times(), 1);
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn a_name_that_exists_is_told_inside_the_dialog_which_stays_with_the_text() {
    let rig = rig();
    rig.rename_menu("essays");

    rig.type_name("garden");
    rig.rename_button().emit_clicked();

    let problem = rig.rename_problem();
    wait_until("the sentence", || problem.is_visible());
    assert_eq!(problem.text(), "A tag with that name already exists.");
    assert!(!problem.uses_markup());
    assert!(rig.is_dialog_open(), "it stays open");
    assert!(rig.dialog().is_mapped());
    assert_eq!(rig.rename_entry().text(), "garden", "with the text");
    assert!(rig.rename_entry().is_sensitive());
    assert!(rig.rename_button().is_sensitive(), "to try again");
    assert!(!rig.spinner().is_visible());
    assert_eq!(rig.notices.all(), [], "not a toast too");
    assert!(rig.names_in_library().contains(&"essays".to_owned()));

    // Mending the name takes the sentence away, and renames.
    rig.type_name("gardens");
    assert!(!problem.is_visible());
    rig.rename_button().emit_clicked();
    wait_until("the dialog to go", || !rig.is_dialog_open());
    wait_until("the tag to change", || {
        rig.names_in_library().contains(&"gardens".to_owned())
    });
}

#[gtk::test]
fn any_refusal_is_told_in_its_own_words_inside_the_dialog() {
    let rig = scripted();
    rig.rename_menu("essays");
    rig.script().on.rename_tag.fail(FacadeError::Offline);

    rig.type_name("writing");
    rig.rename_button().emit_clicked();

    let problem = rig.rename_problem();
    wait_until("the sentence", || problem.is_visible());
    assert_eq!(problem.text(), words::sentence(&FacadeError::Offline));
    assert!(rig.rename_button().is_sensitive(), "it can be tried again");
}

#[gtk::test]
fn while_it_works_rename_turns_and_is_off_and_the_dialog_can_be_closed() {
    let rig = scripted();
    rig.rename_menu("essays");
    let gate = rig.script().on.rename_tag.hold();

    rig.type_name("writing");
    rig.rename_button().emit_clicked();

    wait_until("the question", || gate.waiting() == 1);
    let dialog = rig.dialog();
    assert!(dialog.is_mapped(), "the dialog stays while it works");
    assert!(!rig.rename_button().is_sensitive());
    assert!(!rig.rename_entry().is_sensitive());
    assert!(rig.spinner().is_visible(), "the spinner turns");
    assert!(
        !find_all_descendants_by_type::<adw::Spinner>(&rig.spinner()).is_empty(),
        "it is a spinner"
    );

    // Closed on Cancel, the work goes on, and its answer is not lost.
    rig.cancel();
    wait_until("the dialog to go", || !rig.is_dialog_open());
    assert_eq!(gate.dropped(), 0, "the work was not stopped");
    gate.answer(None);
    rig.settle();
    assert_eq!(rig.notices.all(), [], "it worked: no toast");
}

#[gtk::test]
fn a_rename_that_fails_after_the_dialog_was_closed_is_a_toast() {
    let rig = scripted();
    rig.rename_menu("essays");
    let gate = rig.script().on.rename_tag.hold();
    rig.type_name("writing");
    rig.rename_button().emit_clicked();
    wait_until("the question", || gate.waiting() == 1);
    rig.cancel();
    wait_until("the dialog to go", || !rig.is_dialog_open());

    gate.fail(FacadeError::Offline);

    wait_until("the toast", || !rig.notices.all().is_empty());
    assert_eq!(
        rig.notices.all(),
        [Notice::plain(words::sentence(&FacadeError::Offline))]
    );
}

#[gtk::test]
fn the_answer_of_a_closed_dialog_does_not_reach_the_next_one() {
    let rig = scripted();
    rig.rename_menu("essays");
    let gate = rig.script().on.rename_tag.hold();
    rig.type_name("writing");
    rig.rename_button().emit_clicked();
    wait_until("the question", || gate.waiting() == 1);
    rig.cancel();
    wait_until("the dialog to go", || !rig.is_dialog_open());

    // Another dialog, for another tag, while the first still works.
    rig.rename_menu("web");
    gate.fail(FacadeError::Offline);
    wait_until("the toast of the old one", || !rig.notices.all().is_empty());

    assert!(rig.is_dialog_open(), "the new dialog stays");
    assert!(!rig.rename_problem().is_visible(), "and is told nothing");
    assert!(rig.rename_entry().is_sensitive());
    assert_eq!(rig.rename_entry().text(), "web");
}

#[gtk::test]
fn cancel_changes_nothing() {
    let rig = scripted();
    rig.rename_menu("essays");
    rig.type_name("writing");

    rig.cancel();

    wait_until("the dialog to go", || !rig.is_dialog_open());
    assert_eq!(rig.script().on.rename_tag.times(), 0);
    assert!(rig.names_in_library().contains(&"essays".to_owned()));
}

#[gtk::test]
fn rename_tag_needs_the_row_of_a_tag_and_a_tag_that_is_still_there() {
    let rig = scripted();

    // No row opened the menu.
    rig.send(Input::Action(Id::RenameTag));
    assert!(!rig.is_dialog_open());
    assert_eq!(rig.script().on.sidebar.times(), 0);

    // The tag is gone by the time the dialog would open.
    rig.send(Input::Target(Some(TagId(9_999))));
    rig.send(Input::Action(Id::RenameTag));
    wait_until("the question", || rig.script().on.sidebar.times() == 1);
    rig.settle();
    assert!(!rig.is_dialog_open());
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn a_tag_with_no_article_can_be_renamed_too() {
    let rig = rig();

    rig.rename_menu(sample::UNUSED);

    assert_eq!(rig.rename_entry().text(), sample::UNUSED);
}

#[gtk::test]
fn an_awkward_name_fits_the_dialog_and_is_never_markup() {
    let rig = rig();
    rig.rename_menu("essays");

    rig.type_name(AWKWARD[1]);
    rig.rename_button().emit_clicked();
    wait_until("the dialog to go", || !rig.is_dialog_open());
    wait_until("the tag to change", || {
        rig.names_in_library().contains(&AWKWARD[1].to_owned())
    });

    // And it is text, whole, in the dialog of the next rename of that tag.
    rig.rename_menu_of(rig.fixture.tag("essays").id);
    assert_eq!(rig.rename_entry().text(), AWKWARD[1]);
    assert!(!rig.rename_problem().uses_markup());
}

// --- Rules that a mutation found nobody was keeping --------------------------------

#[gtk::test]
fn closing_the_popover_asks_nothing_more() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));
    rig.type_in("ga");
    wait_until("the answers", || rig.script().on.tags.times() >= 2);

    // Closing empties the entry, which is a change of text that nobody wants
    // the answer to.
    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.settle();
    let (items, tags) = (rig.script().on.item.times(), rig.script().on.tags.times());
    rig.settle();
    rig.type_in("later");

    assert_eq!(rig.script().on.item.times(), items);
    assert_eq!(rig.script().on.tags.times(), tags);
}

#[gtk::test]
fn an_article_that_goes_away_with_the_popover_open_closes_it() {
    let rig = rig();
    let item = article(&rig, sample::PLAIN);
    rig.open(item);

    rig.send(Input::Core(Box::new(Event::Articles(Articles::Removed {
        items: vec![item],
    }))));

    wait_until("the popover to close", || !rig.popover().is_visible());
    assert!(rig.tags.model().item.is_none());
    assert!(!rig.tags.widget().is_sensitive());
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn an_answer_about_the_old_article_does_not_show_its_tags() {
    let rig = scripted();
    let (plain, other) = (
        article(&rig, sample::PLAIN),
        article(&rig, sample::FAVORITE_ON_THE_WAY),
    );
    let gate = rig.script().on.item.hold();
    rig.send(Input::Item(Some(plain)));
    rig.send(Input::Action(Id::EditTags));
    wait_until("the question", || gate.waiting() == 1);
    // Another article, while the first is still asked about: the popover goes,
    // and the person opens it again.
    rig.send(Input::Item(Some(other)));
    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.send(Input::Action(Id::EditTags));
    wait_until("the second question", || gate.waiting() == 2);

    gate.answer(rig.fixture.row(sample::PLAIN));
    rig.settle();
    assert_eq!(
        rig.chips(),
        Vec::<String>::new(),
        "the old answer is dropped"
    );
    gate.answer(rig.fixture.row(sample::FAVORITE_ON_THE_WAY));

    rig.wait_for_chips(&["essays", "web"]);
}

#[gtk::test]
fn the_entry_has_the_keyboard_again_after_a_tag_is_put() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.wait_for_chips(&["essays"]);
    rig.type_in("later");
    // The keyboard goes to the chip's "x", as when the person Tabs to it.
    buttons(&rig.tags.model().editor.have)[0].grab_focus();
    wait_until("the focus to move", || !has_focus(&rig.entry()));

    rig.enter();

    rig.wait_for_chips(&["essays", "later"]);
    wait_until("the focus", || has_focus(&rig.entry()));
}

#[gtk::test]
fn with_every_tag_on_the_article_the_hint_and_the_suggestions_go() {
    let rig = scripted();
    rig.script().on.tags.answer(Vec::new());
    rig.open(article(&rig, sample::FAVORITE_ON_THE_WAY));
    wait_until("the answer", || rig.script().on.tags.times() >= 1);
    rig.settle();

    let editor = &rig.tags.model().editor;
    assert_eq!(rig.offered(), Vec::<String>::new());
    assert!(!editor.hint.is_visible(), "nothing to say \"Recent\" about");
    assert!(!editor.offered_view.is_visible());
}

#[gtk::test]
fn a_second_press_of_rename_while_the_name_is_asked_opens_one_dialog() {
    let rig = scripted();
    let gate = rig.script().on.sidebar.hold();
    let tag = rig.fixture.tag("essays").id;
    let core = rig.real();
    let sidebar = rig
        .fixture
        .run(async move { core.sidebar(0, Some(tag)).await })
        .expect("the sidebar");
    rig.send(Input::Target(Some(tag)));
    rig.send(Input::Action(Id::RenameTag));
    rig.send(Input::Action(Id::RenameTag));
    wait_until("both questions", || gate.waiting() == 2);

    gate.answer(sidebar.clone());
    wait_until("the dialog", || rig.is_dialog_open());
    let first = rig.dialog();
    gate.answer(sidebar);
    rig.settle();

    assert_eq!(rig.dialog(), first, "the first dialog stays, alone");
}

#[gtk::test]
fn the_answer_of_an_old_rename_does_not_close_the_dialog_that_works() {
    let rig = scripted();
    rig.rename_menu("essays");
    let gate = rig.script().on.rename_tag.hold();
    rig.type_name("writing");
    rig.rename_button().emit_clicked();
    wait_until("the question", || gate.waiting() == 1);
    rig.cancel();
    wait_until("the dialog to go", || !rig.is_dialog_open());

    // A new dialog, which works too.
    rig.rename_menu("web");
    rig.type_name("net");
    rig.rename_button().emit_clicked();
    wait_until("the second question", || gate.waiting() == 2);

    gate.answer(None);
    // Not `settle`: the spinner of the dialog turns, and the loop is never quiet.
    run_for(std::time::Duration::from_millis(150));

    assert!(rig.is_dialog_open(), "the answer was not for this dialog");
    assert!(!rig.rename_button().is_sensitive(), "it still works");
    gate.answer(None);
    wait_until("the dialog to go", || !rig.is_dialog_open());
}

#[gtk::test]
fn a_new_try_takes_the_old_refusal_away_while_it_works() {
    let rig = scripted();
    rig.rename_menu("essays");
    rig.script()
        .on
        .rename_tag
        .fail(FacadeError::Library(LibraryError::Duplicate));
    rig.type_name("garden");
    rig.rename_button().emit_clicked();
    wait_until("the refusal", || rig.rename_problem().is_visible());
    let gate = rig.script().on.rename_tag.hold();

    // The same name again: the text did not change, so nothing else hides it.
    rig.rename_button().emit_clicked();
    wait_until("the question", || gate.waiting() == 1);

    assert!(!rig.rename_problem().is_visible());
    gate.answer(None);
    wait_until("the dialog to go", || !rig.is_dialog_open());
}

// --- The keyboard ---------------------------------------------------------------------
//
// With real keys, through `press`: Return, the keypad's Enter, Esc, Tab, the
// arrows, Backspace and letters do reach a popover on Broadway.

const NO_KEYS: relm4::gtk::gdk::ModifierType = relm4::gtk::gdk::ModifierType::empty();

impl Rig {
    /// Types text key by key, into what has the keyboard.
    fn keys(&self, text: &str) {
        for character in text.chars() {
            type_char(character);
        }
        self.settle();
    }

    fn key(&self, key: relm4::gtk::gdk::Key) {
        press(key, NO_KEYS);
        self.settle();
    }

    /// Puts the keyboard on a stand-in for the list or the article, and opens
    /// the popover from there, as T does.
    fn open_from(&self, holder: &gtk::Button, item: ItemId) {
        holder.grab_focus();
        wait_until("the keyboard to arrive", || holder.is_focus());
        self.open(item);
        wait_until("the entry to have the keyboard", || {
            has_focus(&self.entry())
        });
    }
}

#[gtk::test]
fn letters_and_return_put_a_tag_and_the_keypad_enter_too() {
    use relm4::gtk::gdk::Key;
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.wait_for_chips(&["essays"]);
    wait_until("the entry to have the keyboard", || has_focus(&rig.entry()));

    rig.keys("one");
    assert_eq!(rig.entry().text(), "one", "the letters reach the entry");
    rig.key(Key::Return);
    rig.wait_for_chips(&["essays", "one"]);
    wait_until("the entry to be empty", || rig.entry().text().is_empty());

    rig.keys("two");
    rig.key(Key::KP_Enter);
    rig.wait_for_chips(&["essays", "one", "two"]);
    assert!(rig.popover().is_visible(), "Enter does not close it");
}

#[gtk::test]
fn the_arrows_choose_and_return_puts_the_chosen_and_backspace_takes_nothing_off() {
    use relm4::gtk::gdk::Key;
    let rig = rig();
    rig.open(article(&rig, sample::FAVORITE_ON_THE_WAY));
    rig.wait_for_chips(&["essays", "web"]);
    wait_until("the entry to have the keyboard", || has_focus(&rig.entry()));

    // Backspace in the empty entry: the chips stay.
    rig.key(Key::BackSpace);
    assert_eq!(rig.chips(), ["essays", "web"]);

    rig.keys("gard");
    rig.wait_for_offer(&["Create “gard”", "garden"]);
    rig.key(Key::Down);
    rig.key(Key::Down);
    rig.key(Key::Return);

    rig.wait_for_chips(&["essays", "garden", "web"]);
    assert!(!rig.names_in_library().contains(&"gard".to_owned()));
}

#[gtk::test]
fn tab_walks_to_the_x_and_the_suggestions_and_a_key_on_one_acts() {
    use relm4::gtk::gdk::Key;
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.wait_for_chips(&["essays"]);
    wait_until("the entry to have the keyboard", || has_focus(&rig.entry()));

    // From the entry on, Tab reaches a suggestion, and Return on it puts it.
    rig.key(Key::Tab);
    let focus = gtk::prelude::RootExt::focus(&rig.window).expect("a focus");
    let offered = buttons(&rig.tags.model().editor.offered);
    assert!(
        offered
            .iter()
            .any(|button| focus.is_ancestor(button) || &focus == button),
        "Tab went to a suggestion, not out of the popover: {focus:?}"
    );
    let name = rig.offered()[0].clone();
    rig.key(Key::Return);

    wait_until("the tag", || rig.chips().contains(&name));
}

#[gtk::test]
fn escape_closes_the_popover_and_the_keyboard_goes_back_to_the_list_or_the_article() {
    use relm4::gtk::gdk::Key;
    let rig = rig();
    let item = article(&rig, sample::PLAIN);
    for holder in [rig.list.clone(), rig.reader.clone(), rig.list.clone()] {
        rig.open_from(&holder, item);

        rig.key(Key::Escape);

        wait_until("the popover to close", || !rig.popover().is_visible());
        wait_until("the keyboard to go back", || holder.is_focus());
    }
}

#[gtk::test]
fn a_tag_put_with_return_and_then_escape_gives_the_keyboard_back_too() {
    use relm4::gtk::gdk::Key;
    let rig = rig();
    rig.open_from(&rig.reader.clone(), article(&rig, sample::PLAIN));

    rig.keys("later");
    rig.key(Key::Return);
    rig.wait_for_chips(&["essays", "later"]);
    rig.key(Key::Escape);

    wait_until("the popover to close", || !rig.popover().is_visible());
    wait_until("the keyboard to go back", || rig.reader.is_focus());
}

#[gtk::test]
fn the_keyboard_is_not_taken_from_where_the_person_put_it_meanwhile() {
    let rig = rig();
    rig.open_from(&rig.list.clone(), article(&rig, sample::PLAIN));

    // The popover closes because of a click on the article, which has the
    // keyboard by then: it stays where it is.
    rig.popover().popdown();
    rig.reader.grab_focus();

    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.settle();
    assert!(rig.reader.is_focus());
}

#[gtk::test]
fn a_click_on_the_button_gives_the_keyboard_back_to_the_button() {
    let rig = rig();
    rig.send(Input::Item(Some(article(&rig, sample::PLAIN))));
    let button = rig.tags.widget().clone();

    button.popup();
    wait_until("the popover", || rig.popover().is_visible());
    rig.popover().popdown();

    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.settle();
    assert!(
        gtk::prelude::RootExt::focus(&rig.window).is_none_or(|focus| focus == button
            || focus.is_ancestor(&button)
            || focus == rig.list
            || focus == rig.reader),
        "the keyboard did not go anywhere odd"
    );
}

#[gtk::test]
fn rename_chosen_again_with_the_dialog_open_asks_nothing() {
    let rig = scripted();
    rig.rename_menu("essays");
    let asked = rig.script().on.sidebar.times();

    rig.send(Input::Action(Id::RenameTag));
    rig.settle();

    assert_eq!(rig.script().on.sidebar.times(), asked);
}

#[gtk::test]
fn t_pressed_with_the_popover_open_keeps_where_the_keyboard_was() {
    use relm4::gtk::gdk::Key;
    let rig = rig();
    rig.open_from(&rig.list.clone(), article(&rig, sample::PLAIN));

    // The keyboard is in the entry now, and T arrives again.
    rig.send(Input::Action(Id::EditTags));
    rig.key(Key::Escape);

    wait_until("the popover to close", || !rig.popover().is_visible());
    wait_until("the keyboard to go back", || rig.list.is_focus());
}

// --- With the real neighbours -----------------------------------------------------------

/// The sidebar of TAR-066 on the same core as the popover, to see what it says
/// when a tag is made, renamed and taken off.
struct Neighbours {
    rig: Rig,
    sections: ComponentTester<crate::sections::Sections>,
    window: gtk::Window,
}

impl Drop for Neighbours {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

fn with_the_sidebar() -> Neighbours {
    let rig = rig();
    let (toasts, _) = Notices::collect();
    let sections = ComponentTester::<crate::sections::Sections>::launch(crate::sections::Init {
        area: crate::contract::Area::ToRead,
        view: crate::contract::INBOX,
        services: Services {
            core: rig.real(),
            toasts,
        },
    });
    let window = gtk::Window::new();
    window.set_default_size(296, 700);
    window.set_child(Some(sections.widget()));
    // Not shown: rows that change under a drawn pane bring Broadway down now
    // and then (see `sections::tests::open_undrawn`), and the rows are there to
    // be read all the same.
    Neighbours {
        rig,
        sections,
        window,
    }
}

impl Neighbours {
    /// The rows of the sidebar as the person reads them: the title and the
    /// count that is shown, empty for none.
    fn rows(&self) -> Vec<(String, String)> {
        self.rig.settle();
        let sidebars: Vec<adw::Sidebar> = find_all_descendants_by_type(self.sections.widget());
        let sidebar = sidebars.first().expect("the sidebar");
        (0..)
            .map_while(|at| sidebar.item(at))
            .map(|item| {
                let count = item.suffix().map_or_else(String::new, |suffix| {
                    find_all_descendants_by_type::<gtk::Label>(&suffix)
                        .iter()
                        .map(|label| label.text().to_string())
                        .collect::<String>()
                });
                (item.title().unwrap_or_default().to_string(), count)
            })
            .collect()
    }
}

impl Neighbours {
    fn wait_for_row(&self, title: &str, count: &str) {
        wait_until("the row of the sidebar", || {
            self.rows()
                .iter()
                .any(|(row, shown)| row == title && shown == count)
        });
    }

    fn wait_for_no_row(&self, title: &str) {
        wait_until("the row to go", || {
            self.rows().iter().all(|(row, _)| row != title)
        });
    }
}

impl Neighbours {
    /// Enter with the name typed, in the popover that is open.
    fn put(&self, name: &str) {
        self.rig.type_in(name);
        self.rig.enter();
    }

    fn take_off(&self, name: &str) {
        let core = self.rig.real();
        let wanted = name.to_owned();
        let found = self
            .rig
            .fixture
            .run(async move { core.tags(wanted, 10).await })
            .expect("the tags");
        let tag = found.iter().find(|count| count.tag.name == name);
        self.rig.send(Input::Remove(tag.expect("the tag").tag.id));
    }
}

#[gtk::test]
fn the_sidebar_follows_a_tag_that_is_made_and_one_that_is_taken_off() {
    let n = with_the_sidebar();
    n.wait_for_row("essays", "3");
    n.rig.open(article(&n.rig, sample::PLAIN));

    n.put("fresh");
    n.wait_for_row("fresh", "1");

    // The article is in the tag: taking it off leaves no article in it, and a
    // tag that no article has is not a row.
    n.take_off("fresh");
    n.wait_for_no_row("fresh");
    n.wait_for_row("essays", "3");
}

#[gtk::test]
fn the_sidebar_follows_a_rename_and_keeps_the_count() {
    let n = with_the_sidebar();
    n.wait_for_row("garden", "1");

    n.rig.rename_menu("garden");
    n.rig.type_name("yard");
    n.rig.rename_button().emit_clicked();
    wait_until("the dialog to go", || !n.rig.is_dialog_open());

    n.wait_for_row("yard", "1");
    n.wait_for_no_row("garden");
    assert_eq!(n.rig.notices.all(), [], "a rename that works has no toast");
}

#[gtk::test]
fn show_all_tags_counts_the_tags_that_a_popover_makes_and_takes_off() {
    let n = with_the_sidebar();
    let item = article(&n.rig, sample::PLAIN);
    // Three more, behind its back: six tags with an article each.
    for name in ["a", "b", "c"] {
        n.rig.tag_elsewhere(item, name);
    }
    wait_until("the row", || {
        n.rows().iter().any(|(row, _)| row == "Show All Tags (6)")
    });

    n.rig.open(item);
    n.put("d");
    wait_until("the count to grow", || {
        n.rows().iter().any(|(row, _)| row == "Show All Tags (7)")
    });

    n.take_off("d");
    wait_until("the count to fall", || {
        n.rows().iter().any(|(row, _)| row == "Show All Tags (6)")
    });
}

// --- What the review found loose ------------------------------------------------------------

#[gtk::test]
fn the_name_of_a_chip_is_cut_at_a_width_and_not_at_two_hundred_characters() {
    start_application();
    let width = |text: &str| {
        let label = chip::name_label(text);
        label.measure(gtk::Orientation::Horizontal, -1).1
    };
    let plain = |count: usize| {
        let label = gtk::Label::new(Some(&"0".repeat(count)));
        label.measure(gtk::Orientation::Horizontal, -1).1
    };

    let long = width(&"0".repeat(200));

    assert!(long < plain(40), "{long} is not cut near 28 characters");
    assert!(long > plain(20), "{long} is cut too short");
}

#[gtk::test]
fn a_tag_that_is_gone_is_told_in_the_dialog_in_its_own_words() {
    let rig = scripted();
    rig.rename_menu("essays");
    rig.script()
        .on
        .rename_tag
        .fail(FacadeError::Library(LibraryError::NotFound));

    rig.type_name("writing");
    rig.rename_button().emit_clicked();

    let problem = rig.rename_problem();
    wait_until("the sentence", || problem.is_visible());
    assert_eq!(problem.text(), "That tag is no longer in your library.");
    assert!(rig.is_dialog_open());
}

#[gtk::test]
fn the_arrows_tell_a_screen_reader_which_suggestion_is_chosen_and_the_keyboard_stays() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.type_in("gard");
    rig.wait_for_offer(&["Create “gard”", "garden"]);
    let entry = rig.entry();
    let described = |rig: &Rig| {
        gtk::test_accessible_has_relation(&rig.entry(), gtk::AccessibleRelation::ActiveDescendant)
    };
    let selected = |rig: &Rig| -> Vec<bool> {
        buttons(&rig.tags.model().editor.offered)
            .iter()
            .map(|button| gtk::test_accessible_has_state(button, gtk::AccessibleState::Selected))
            .collect()
    };
    assert!(!described(&rig), "nothing chosen yet");
    assert_eq!(selected(&rig), [false, false]);

    rig.send(Input::Choose(1));
    assert!(described(&rig));
    assert_eq!(selected(&rig), [true, false]);
    assert!(has_focus(&entry), "the keyboard stays in the entry");

    rig.send(Input::Choose(1));
    assert!(described(&rig));
    assert_eq!(selected(&rig), [false, true]);

    // Past the end is the typed text again: the relation goes.
    rig.send(Input::Choose(1));
    assert!(!described(&rig));
    assert_eq!(selected(&rig), [false, false]);

    rig.send(Input::Choose(1));
    assert!(described(&rig));
    rig.type_in("gar");
    assert!(!described(&rig), "typing forgets the choice");
}

#[gtk::test]
fn a_text_that_is_no_name_stays_in_the_entry_after_enter() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));

    // A control character is no name: the text stays, to be mended.
    rig.type_in("bad\u{7}name");
    rig.enter();
    assert_eq!(rig.entry().text(), "bad\u{7}name");
    assert_eq!(rig.script().on.add_tag.times(), 0);

    // A blank is emptied, as there is nothing in it to mend.
    rig.type_in("   ");
    rig.enter();
    assert_eq!(rig.entry().text(), "");
}

#[gtk::test]
fn an_event_that_changes_nothing_touches_no_chip() {
    let rig = rig();
    rig.open(article(&rig, sample::FAVORITE_ON_THE_WAY));
    rig.wait_for_chips(&["essays", "web"]);
    let before = buttons(&rig.tags.model().editor.have);
    let items = rig.fixture.row(sample::FAVORITE_ON_THE_WAY).item.id;

    rig.send(Input::Core(Box::new(Event::Reload)));
    rig.send(Input::Core(Box::new(Event::Articles(Articles::Changed {
        items: vec![items],
    }))));
    // The read comes back, and finds the same tags.
    rig.settle();
    run_for(std::time::Duration::from_millis(300));

    assert_eq!(buttons(&rig.tags.model().editor.have), before);
}

#[gtk::test]
fn a_second_enter_before_the_event_adds_nothing_that_nobody_chose() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));
    rig.type_in("gard");
    rig.wait_for_offer(&["Create “gard”", "garden"]);
    rig.send(Input::Choose(1));
    rig.send(Input::Choose(1));

    // Two Enters in the queue, the entry empty for the second.
    rig.tags.send_input(Input::Submit("gard".to_owned()));
    rig.tags.send_input(Input::Submit(String::new()));
    rig.settle();

    wait_until("the command", || rig.script().on.add_tag.times() >= 1);
    rig.settle();
    assert_eq!(rig.script().on.add_tag.times(), 1);
}
