// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The search of the list in the real window (TAR-068): Ctrl+F by the action
//! and by the button, the change of width in the middle of it, the narrow
//! window, where a result opens the article and Back returns to the results,
//! and Esc from each place.

use gtk::gdk::{Key, ModifierType};
use relm4::{adw, gtk};

use super::tests::{open_with, window_of};
use super::*;
use crate::contract::ItemId;
use crate::testing::display::{press, resize, run_for, wait_for_frames, wait_until};
use crate::testing::fixture::{sample, Fixture};
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_all_descendants_by_type, find_descendant_by_type,
};
use crate::testing::ComponentTester;

const NONE: ModifierType = ModifierType::empty();
const CTRL: ModifierType = ModifierType::CONTROL_MASK;

/// The window on the library of the sample, on Inbox.
struct Searching {
    shell: ComponentTester<Window>,
    window: adw::ApplicationWindow,
    plain: ItemId,
    work: ItemId,
}

impl Searching {
    fn new(width: i32, height: i32) -> Self {
        let fixture = Fixture::with_library();
        let plain = fixture.row(sample::PLAIN).item.id;
        let work = fixture.row(sample::IN_THE_WORK_FOLDER).item.id;
        let shell = open_with(fixture);
        let window = window_of(&shell);
        resize(&window, width, height);
        let shell = Self {
            shell,
            window,
            plain,
            work,
        };
        shell.wait("the rows of Inbox", |it| it.titles().len() > 2);
        shell
    }

    fn wait(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        wait_until(what, || {
            self.shell.process_events();
            condition(self)
        });
    }

    fn list(&self) -> adw::ToolbarView {
        self.shell.model().list.widget().clone()
    }

    fn entry(&self) -> gtk::SearchEntry {
        find_descendant_by_type(&self.list()).expect("the search entry")
    }

    fn bar(&self) -> gtk::SearchBar {
        find_descendant_by_type(&self.list()).expect("the search bar")
    }

    fn button(&self) -> gtk::ToggleButton {
        find_all_descendants_by_type::<gtk::ToggleButton>(&self.list())
            .into_iter()
            .find(|button| button.icon_name().as_deref() == Some("edit-find-symbolic"))
            .expect("the Search button")
    }

    /// The titles of the rows on screen.
    fn titles(&self) -> Vec<String> {
        find_all_descendants_by_css_class(&self.list(), "list-title")
            .into_iter()
            .filter(WidgetExt::is_mapped)
            .filter_map(|title| title.downcast::<gtk::Label>().ok())
            .map(|title| title.label().to_string())
            .collect()
    }

    /// What the header of the list is called.
    fn heading(&self) -> String {
        find_descendant_by_type::<adw::WindowTitle>(&self.list())
            .expect("the title")
            .title()
            .to_string()
    }

    fn open_item(&self) -> Option<ItemId> {
        self.shell.model().item.map(|item| item.id)
    }

    fn page(&self) -> Page {
        self.shell.model().page
    }

    fn focus(&self) -> Option<gtk::Widget> {
        GtkWindowExt::focus(&self.window)
    }

    fn typing(&self) -> bool {
        self.focus()
            .is_some_and(|focus| focus.is_mapped() && focus.is_ancestor(&self.entry()))
    }

    /// Whether the keyboard is on a row that shows.
    fn on_a_row(&self) -> bool {
        self.focus().is_some_and(|focus| {
            focus.is_mapped()
                && (focus.is::<gtk::ListView>()
                    || focus.ancestor(gtk::ListView::static_type()).is_some())
                && focus.is_ancestor(&self.list())
        })
    }

    fn in_the_reader(&self) -> bool {
        self.focus().is_some_and(|focus| {
            focus.is_mapped() && focus.is_ancestor(self.shell.model().reader.widget())
        })
    }

    /// Ctrl+F, the text, and the results of the sample that are "slow".
    fn search_slow(&self) {
        press(Key::f, CTRL);
        self.wait("the keyboard in the entry", Self::typing);
        self.entry().set_text("slow");
        self.wait("the results", |it| {
            it.heading() == "Search Results" && it.titles().len() == 2
        });
    }

    /// Opens, from the entry, with the keyboard alone, the result from the
    /// folder Work.
    fn open_work(&self) {
        press(Key::Return, NONE);
        self.wait("the keyboard on the results", Self::on_a_row);
        // The first result is the one from the folder; the keyboard may be on
        // the other, which is open.
        for key in [Key::j, Key::k] {
            if self.open_item() != Some(self.work) {
                press(key, NONE);
            }
        }
        self.wait("the result in the reader", |it| {
            it.open_item() == Some(it.work)
        });
    }
}

#[gtk::test]
fn ctrl_f_and_the_button_are_one_search_and_the_keyboard_goes_to_the_entry() {
    let shell = Searching::new(1400, 900);
    press(Key::f, CTRL);
    shell.wait("the keyboard in the entry", Searching::typing);
    assert!(shell.bar().is_search_mode() && shell.button().is_active());
    assert_eq!(
        shell.entry().placeholder_text().as_deref(),
        Some("Search To Read")
    );

    press(Key::f, CTRL);
    shell.wait("the bar closed", |it| !it.bar().is_search_mode());
    assert!(!shell.button().is_active());

    shell.button().emit_clicked();
    shell.wait("the keyboard in the entry", Searching::typing);
    shell.button().emit_clicked();
    shell.wait("the bar closed", |it| !it.bar().is_search_mode());
    run_for(std::time::Duration::from_millis(200));
    assert!(shell.focus().is_some_and(|focus| focus.is_mapped()));
}

#[gtk::test]
fn the_results_the_text_the_cursor_and_the_keyboard_stay_when_the_width_changes() {
    let shell = Searching::new(1400, 900);
    shell.search_slow();
    shell.entry().set_position(2);
    wait_for_frames(&shell.window, 1);
    for (width, height) in [
        (1024, 768),
        (400, 800),
        (1400, 900),
        (400, 800),
        (1024, 768),
    ] {
        resize(&shell.window, width, height);
        shell.shell.process_events();
        wait_for_frames(&shell.window, 2);
        shell.wait("the keyboard in the entry", Searching::typing);
        shell.wait("the cursor", |it| it.entry().position() == 2);
        assert_eq!(shell.entry().text(), "slow", "{width}");
        assert_eq!(shell.titles().len(), 2, "{width}");
        assert_eq!(shell.heading(), "Search Results", "{width}");
    }
    assert_eq!(shell.shell.model().search.as_deref(), Some("slow"));
}

#[gtk::test]
fn in_the_narrow_window_a_result_opens_the_article_and_back_returns_to_the_results() {
    let shell = Searching::new(400, 800);
    shell.search_slow();
    shell.open_work();
    press(Key::Return, NONE);
    shell.wait("the page of the article", |it| it.page() == Page::Reader);
    shell.wait("the keyboard in the article", Searching::in_the_reader);

    press(Key::Left, ModifierType::ALT_MASK);
    shell.wait("the list", |it| it.page() == Page::List);
    shell.wait("a place for the keyboard", |it| {
        it.focus().is_some_and(|focus| focus.is_mapped())
    });
    run_for(std::time::Duration::from_millis(300));
    shell.shell.process_events();
    assert_eq!(shell.heading(), "Search Results");
    assert_eq!(shell.titles().len(), 2);
    assert_eq!(shell.entry().text(), "slow");
    assert_eq!(shell.open_item(), Some(shell.work));
    assert!(
        shell.on_a_row(),
        "J, K, Enter and Esc go on from the results"
    );

    press(Key::Escape, NONE);
    shell.wait("the section", |it| it.heading() == "Inbox");
    run_for(std::time::Duration::from_millis(300));
    shell.shell.process_events();
    assert_eq!(shell.page(), Page::List);
    assert!(shell.on_a_row());
}

#[gtk::test]
fn esc_from_the_entry_the_results_and_the_article() {
    let shell = Searching::new(1400, 900);
    shell
        .shell
        .model()
        .list
        .emit(list::Input::Select(shell.plain));
    shell.wait("the article of the section", |it| {
        it.open_item() == Some(it.plain)
    });

    // From the entry, with nothing opened.
    shell.search_slow();
    press(Key::Escape, NONE);
    shell.wait("the section", |it| it.heading() == "Inbox");
    assert!(!shell.bar().is_search_mode() && shell.entry().text().is_empty());
    run_for(std::time::Duration::from_millis(300));
    shell.shell.process_events();
    assert_eq!(shell.open_item(), Some(shell.plain));
    assert!(shell.on_a_row(), "after Esc in the entry");

    // From the results, with one open.
    shell.search_slow();
    shell.open_work();
    press(Key::Escape, NONE);
    shell.wait("the section", |it| it.heading() == "Inbox");
    run_for(std::time::Duration::from_millis(300));
    shell.shell.process_events();
    assert_eq!(
        shell.open_item(),
        Some(shell.work),
        "what is being read stays"
    );
    assert!(shell.on_a_row(), "after Esc in the results");

    // From the article, where the keyboard stays, and what is read too.
    shell.search_slow();
    shell.open_work();
    press(Key::Return, NONE);
    shell.wait("the keyboard in the article", Searching::in_the_reader);
    press(Key::Escape, NONE);
    run_for(std::time::Duration::from_millis(300));
    shell.shell.process_events();
    assert!(shell.in_the_reader());
    assert_eq!(shell.open_item(), Some(shell.work));
}

#[gtk::test]
fn down_goes_from_the_entry_to_the_first_result_and_on() {
    let shell = Searching::new(1400, 900);
    shell.search_slow();
    let titles = shell.titles();
    let focused = || {
        let row = shell.focus()?;
        let title = find_all_descendants_by_css_class(&row, "list-title");
        Some(
            title
                .first()?
                .downcast_ref::<gtk::Label>()?
                .label()
                .to_string(),
        )
    };
    press(Key::Down, NONE);
    shell.wait("the keyboard on the results", Searching::on_a_row);
    assert_eq!(focused().as_ref(), titles.first());
    assert_eq!(shell.open_item(), None, "nothing opens by itself");
    press(Key::Down, NONE);
    shell.wait("the first result in the reader", |it| {
        it.open_item() == Some(it.work)
    });
}

#[gtk::test]
fn the_undo_of_a_delete_made_in_a_search_returns_to_it_with_the_article_open() {
    let shell = Searching::new(1400, 900);
    shell.search_slow();
    shell.open_work();
    let core = shell.shell.model().core.clone();
    let work = shell.work;
    let deleted = Rc::new(Cell::new(None));
    let answer = Rc::clone(&deleted);
    let toasts = shell.shell.model().services.toasts.clone();
    relm4::spawn_local(async move {
        let undo = core.delete(work).await.expect("a delete");
        toasts.show(Notice {
            button: Some(Button::Undo(undo)),
            ..Notice::plain("Article deleted".to_owned())
        });
        answer.set(Some(undo));
    });
    shell.wait("one result", |it| {
        it.titles().len() == 1 && deleted.get().is_some()
    });
    shell.wait("the other result in the reader", |it| {
        it.open_item() == Some(it.plain)
    });
    run_for(std::time::Duration::from_millis(200));

    press(Key::z, CTRL);
    shell.wait("both results", |it| {
        it.titles().len() == 2 && it.heading() == "Search Results"
    });
    shell.wait("the article in the reader", |it| {
        it.open_item() == Some(it.work)
    });
    assert_eq!(shell.entry().text(), "slow");
    shell.wait("the keyboard on the results", Searching::on_a_row);
}

#[gtk::test]
fn a_long_section_keeps_its_scroll_after_esc_from_the_entry_and_from_the_results() {
    let shell = open_with(Fixture::with_articles(120));
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let list = shell.model().list.widget().clone();
    let view: gtk::ListView = find_descendant_by_type(&list).expect("the rows");
    let adjustment = view.vadjustment().expect("a scroll");
    wait_until("the rows", || {
        shell.process_events();
        adjustment.upper() > 3000.0
    });
    // The first article is open, and the person went on down the list.
    press(Key::j, NONE);
    adjustment.set_value(1500.0);
    wait_for_frames(&window, 3);

    for from_the_results in [false, true] {
        press(Key::f, CTRL);
        let entry: gtk::SearchEntry = find_descendant_by_type(&list).expect("the entry");
        entry.set_text("article");
        let heading: adw::WindowTitle = find_descendant_by_type(&list).expect("the title");
        wait_until("the results", || {
            shell.process_events();
            heading.title() == "Search Results"
        });
        if from_the_results {
            press(Key::Return, NONE);
            wait_for_frames(&window, 2);
        }
        press(Key::Escape, NONE);
        wait_until("the section", || {
            shell.process_events();
            heading.title() == "Inbox"
        });
        run_for(std::time::Duration::from_millis(400));
        shell.process_events();
        assert!(
            (adjustment.value() - 1500.0).abs() < 1.0,
            "{from_the_results}: {}",
            adjustment.value()
        );
        let focus = GtkWindowExt::focus(&window).expect("a focus");
        // On the row where it was, which may be off the screen, as before.
        assert!(
            focus == view || focus.is_ancestor(&view),
            "{from_the_results}: {focus:?}"
        );
    }
}

#[gtk::test]
fn ctrl_f_with_the_search_open_and_the_keyboard_in_the_article_goes_to_the_entry_with_the_text_selected(
) {
    let shell = Searching::new(1400, 900);
    shell.search_slow();
    shell.open_work();
    press(Key::Return, NONE);
    // The keyboard is in the article.
    shell.wait("the keyboard in the reader", Searching::in_the_reader);
    shell.entry().set_position(1);

    press(Key::f, CTRL);

    shell.wait("the keyboard in the entry", Searching::typing);
    assert!(shell.bar().is_search_mode(), "the search stays open");
    assert_eq!(shell.entry().selection_bounds(), Some((0, 4)));
    assert_eq!(shell.titles().len(), 2, "and so do the results");
    assert_eq!(shell.open_item(), Some(shell.work), "and the article");

    // The keyboard is in the entry: Ctrl+F closes.
    press(Key::f, CTRL);
    shell.wait("the bar closed", |it| !it.bar().is_search_mode());
    assert_eq!(
        shell.open_item(),
        Some(shell.work),
        "the article stays open"
    );
}

#[gtk::test]
fn ctrl_f_with_the_keyboard_in_the_results_goes_to_the_entry_and_the_button_still_closes() {
    let shell = Searching::new(1400, 900);
    shell.search_slow();
    press(Key::Down, NONE);
    shell.wait("the keyboard on the results", Searching::on_a_row);

    press(Key::f, CTRL);

    shell.wait("the keyboard in the entry", Searching::typing);
    assert!(shell.bar().is_search_mode());
    assert_eq!(shell.entry().selection_bounds(), Some((0, 4)));

    // The button opens and closes, wherever the keyboard is.
    press(Key::Down, NONE);
    shell.wait("the keyboard on the results", Searching::on_a_row);
    shell.button().emit_clicked();
    shell.wait("the bar closed", |it| !it.bar().is_search_mode());
}

/// Reads the result of the folder in the narrow window, with the list behind.
fn reading_in_the_narrow_window() -> Searching {
    let shell = Searching::new(400, 800);
    shell.search_slow();
    shell.open_work();
    press(Key::Return, NONE);
    shell.wait("the page of the article", |it| it.page() == Page::Reader);
    shell.wait("the keyboard in the article", Searching::in_the_reader);
    shell
}

/// Counts how many times the bar opens or closes in the next moments.
fn flips(shell: &Searching) -> usize {
    let count = Rc::new(Cell::new(0));
    let seen = Rc::clone(&count);
    let id = shell
        .bar()
        .connect_search_mode_enabled_notify(move |_| seen.set(seen.get() + 1));
    run_for(std::time::Duration::from_millis(400));
    shell.bar().disconnect(id);
    count.get()
}

#[gtk::test]
fn ctrl_f_in_the_article_of_the_narrow_window_goes_back_to_the_search_with_its_text_selected() {
    let shell = reading_in_the_narrow_window();

    press(Key::f, CTRL);

    shell.wait("the list", |it| it.page() == Page::List);
    shell.wait("the keyboard in the entry", Searching::typing);
    run_for(std::time::Duration::from_millis(400));
    shell.shell.process_events();
    assert!(shell.typing(), "and it stays there: {:?}", shell.focus());
    assert!(shell.bar().is_search_mode());
    assert_eq!(shell.titles().len(), 2);
    assert_eq!(shell.entry().selection_bounds(), Some((0, 4)));
    assert_eq!(shell.open_item(), Some(shell.work));

    press(Key::f, CTRL);
    shell.wait("the bar closed", |it| !it.bar().is_search_mode());
    assert_eq!(flips(&shell), 0);
    assert_eq!(shell.page(), Page::List);
}

#[gtk::test]
fn two_ctrl_f_in_one_go_rest_from_the_article_and_from_the_results_wide_and_narrow() {
    for narrow in [false, true] {
        let shell = if narrow {
            reading_in_the_narrow_window()
        } else {
            let shell = Searching::new(1400, 900);
            shell.search_slow();
            press(Key::Down, NONE);
            shell.wait("the keyboard on the results", Searching::on_a_row);
            shell
        };
        shell.shell.send_input(Msg::Action(Id::Search));
        shell.shell.send_input(Msg::Action(Id::Search));
        run_for(std::time::Duration::from_millis(300));
        assert_eq!(flips(&shell), 0, "narrow {narrow}: the bar is still");
        assert!(!shell.bar().is_search_mode(), "narrow {narrow}");
        assert_eq!(shell.heading(), "Inbox", "narrow {narrow}");
        shell.window.destroy();
    }
}

#[gtk::test]
fn ctrl_f_in_the_pause_of_the_typing_closes_and_nothing_is_searched_for() {
    let shell = Searching::new(1400, 900);
    press(Key::f, CTRL);
    shell.wait("the keyboard in the entry", Searching::typing);
    shell.entry().set_text("slow");
    shell.shell.send_input(Msg::Action(Id::Search));
    run_for(std::time::Duration::from_millis(700));
    assert!(!shell.bar().is_search_mode());
    assert_eq!(shell.heading(), "Inbox");
    assert_eq!(shell.entry().text(), "");

    // Elsewhere, in the pause: to the entry, and the text is searched for.
    press(Key::f, CTRL);
    shell.wait("the keyboard in the entry", Searching::typing);
    shell.entry().set_text("slow");
    press(Key::Down, NONE);
    shell.wait("the keyboard on the section", Searching::on_a_row);
    press(Key::f, CTRL);
    shell.wait("the results", |it| it.titles().len() == 2);
    assert!(shell.typing());
    assert_eq!(flips(&shell), 0);
}
