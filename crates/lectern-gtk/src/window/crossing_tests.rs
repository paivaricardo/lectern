// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where the actions on an article (TAR-069), the search (TAR-068) and the
//! folders (TAR-071) meet, in the whole window with the real core: each one is
//! proved alone in its own tests, and here the key is always for the article
//! that the person sees open.

use std::future::Future;

use gtk::gdk::{Key, ModifierType};
use lectern_core::facade::row::Row;
use lectern_core::facade::undo::UndoKind;
use lectern_core::facade::FacadeError;
use lectern_core::library::LibraryError;
use relm4::gtk::glib;
use relm4::{adw, gtk};

use super::tests::{open_on, window_of};
use super::*;
use crate::contract::{Destination, ItemId, INBOX};
use crate::testing::display::{hold, press, resize, settle, wait_until};
use crate::testing::fixture::{sample, Fixture};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_all_descendants_by_type, find_descendant_by_type,
};
use crate::testing::ComponentTester;

const NONE: ModifierType = ModifierType::empty();
const CTRL: ModifierType = ModifierType::CONTROL_MASK;

/// The window on the library of the sample, on Inbox, with the list in use.
struct Whole {
    shell: ComponentTester<Window>,
    window: adw::ApplicationWindow,
    core: AppCore,
    script: std::sync::Arc<Script>,
    plain: ItemId,
    work: ItemId,
    document: ItemId,
    work_folder: Destination,
}

impl Whole {
    fn new() -> Self {
        let fixture = Fixture::with_library();
        let id = |title| fixture.row(title).item.id;
        let (plain, work) = (id(sample::PLAIN), id(sample::IN_THE_WORK_FOLDER));
        let document = id(sample::DOCUMENT);
        let work_folder = Destination::Folder(fixture.folder(sample::WORK).id);
        let core = fixture.core();
        let (door, script) = fixture.scripted();
        forward_to_the_real_core(&script, &core);
        let shell = open_on(door, fixture);
        let window = window_of(&shell);
        resize(&window, 1400, 900);
        let whole = Self {
            shell,
            window,
            core,
            script,
            plain,
            work,
            document,
            work_folder,
        };
        whole.wait("the rows of Inbox", |it| it.titles().len() > 2);
        whole.shell.model().list.emit(list::Input::Focus);
        settle();
        whole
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

    /// The titles of the rows on screen.
    fn titles(&self) -> Vec<String> {
        find_all_descendants_by_css_class(&self.list(), "list-title")
            .into_iter()
            .filter(WidgetExt::is_mapped)
            .filter_map(|title| title.downcast::<gtk::Label>().ok())
            .map(|title| title.label().to_string())
            .collect()
    }

    fn searching(&self) -> bool {
        find_descendant_by_type::<adw::WindowTitle>(&self.list())
            .is_some_and(|title| title.title() == "Search Results")
    }

    /// The article that the reader shows.
    fn open(&self) -> Option<ItemId> {
        self.shell.model().item.map(|item| item.id)
    }

    fn row(&self, item: ItemId) -> Result<Row, FacadeError> {
        now(self.core.item(item))
    }

    fn archived(&self, item: ItemId) -> bool {
        self.row(item).is_ok_and(|row| row.item.archived)
    }

    fn liked(&self, item: ItemId) -> bool {
        self.row(item).is_ok_and(|row| row.item.liked)
    }

    fn is_gone(&self, item: ItemId) -> bool {
        matches!(
            self.row(item),
            Err(FacadeError::Library(LibraryError::NotFound))
        )
    }

    fn place(&self, item: ItemId) -> Destination {
        now(self.core.move_choices(item))
            .expect("the choices")
            .current
    }

    fn toast(&self) -> Option<String> {
        self.shell
            .model()
            .showing
            .as_ref()
            .and_then(|showing| showing.toast.title())
            .map(|title| title.to_string())
    }

    fn wait_for_toast(&self, text: &str) {
        self.wait(text, |it| it.toast().as_deref() == Some(text));
    }

    /// Ctrl+F and the two articles of the sample that are "slow", with the
    /// keyboard on the results.
    fn search_slow(&self) {
        self.search("slow");
        self.wait("the results", |it| it.searching() && it.titles().len() == 2);
        press(Key::Return, NONE);
        settle();
    }

    fn search(&self, text: &str) {
        press(Key::f, CTRL);
        settle();
        let entry: gtk::SearchEntry = find_descendant_by_type(&self.list()).expect("the entry");
        entry.set_text(text);
    }

    /// J and K until the reader shows `item`.
    fn walk_to(&self, item: ItemId) {
        for key in [Key::j, Key::k, Key::k, Key::k, Key::k, Key::k, Key::k]
            .into_iter()
            .chain([Key::j; 8])
        {
            if self.open() == Some(item) {
                break;
            }
            press(key, NONE);
            settle();
        }
        assert_eq!(self.open(), Some(item), "the article in the reader");
        settle();
    }

    /// Esc, and Esc again: the search is closed, and its article stays open.
    fn close_the_search(&self) {
        for _ in 0..2 {
            if self.searching() {
                press(Key::Escape, NONE);
                settle();
            }
        }
        self.wait("the section", |it| !it.searching());
        settle();
    }

    /// Move to Folder…, by the keyboard, from More Actions.
    fn more_actions_move(&self) {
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
        self.wait("the folders", |it| it.folders().is_some());
        settle();
    }

    /// The lines of Move to Folder…, while it is open.
    fn folders(&self) -> Option<gtk::ListBox> {
        find_all_descendants_by_type::<gtk::ListBox>(self.shell.model().reader.widget())
            .into_iter()
            .find(|list| list.is_mapped() && list.ancestor(gtk::Popover::static_type()).is_some())
    }

    /// Chooses the line that says `title`, with Enter.
    fn choose_folder(&self, title: &str) {
        let line =
            find_all_descendants_by_type::<gtk::ListBoxRow>(&self.folders().expect("the folders"))
                .into_iter()
                .find(|row| {
                    find_all_descendants_by_type::<gtk::Label>(row)
                        .iter()
                        .any(|label| label.text() == title)
                })
                .expect("the line");
        assert!(line.grab_focus());
        press(Key::Return, NONE);
        settle();
    }
}

/// Waits for an answer of the core away from the loop of the window.
fn now<T>(answer: impl Future<Output = T>) -> T {
    relm4::tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime")
        .block_on(answer)
}

/// The script has lists and an Undo of its own: here they are the real core's,
/// and a test holds or fails only what it names.
fn forward_to_the_real_core(script: &Script, core: &AppCore) {
    let on = &script.on;
    let real = || core.clone();
    let core = real();
    on.list
        .answer_with(move |(view, after, limit)| now(core.list(*view, *after, *limit)));
    let core = real();
    on.rows
        .answer_with(move |items| now(core.rows(items.clone())));
    let core = real();
    on.item.answer_with(move |item| now(core.item(*item)));
    let core = real();
    on.move_to
        .answer_with(move |(item, to)| now(core.move_to(*item, *to)));
    let core = real();
    on.last_undo.answer_with(move |()| core.last_undo());
    let core = real();
    on.can_undo.answer_with(move |id| core.can_undo(*id));
    let core = real();
    on.undo.answer_with(move |id| now(core.undo(*id)));
    let core = real();
    on.undo_last.answer_with(move |()| now(core.undo_last()));
}

fn full() -> FacadeError {
    FacadeError::Library(LibraryError::Sqlite { code: 13 })
}

#[gtk::test]
fn delete_on_a_result_and_ctrl_z_returns_to_the_search_with_the_article_open() {
    let whole = Whole::new();
    whole.search_slow();
    whole.walk_to(whole.work);

    press(Key::Delete, NONE);

    whole.wait_for_toast("Article deleted");
    whole.wait("the other result", |it| it.open() == Some(it.plain));
    assert!(whole.is_gone(whole.work));
    assert!(whole.searching(), "the search goes on");
    settle();

    press(Key::z, CTRL);
    whole.wait("the result back, and open", |it| {
        it.searching() && it.titles().len() == 2 && it.open() == Some(it.work)
    });
    assert!(!whole.is_gone(whole.work));
}

#[gtk::test]
fn the_undo_of_a_delete_reopens_the_search_that_was_closed_since() {
    let whole = Whole::new();
    whole.search_slow();
    whole.walk_to(whole.work);
    press(Key::Delete, NONE);
    whole.wait_for_toast("Article deleted");
    whole.wait("the other result", |it| it.open() == Some(it.plain));
    settle();
    whole.close_the_search();

    press(Key::z, CTRL);

    whole.wait("the search again, with the article", |it| {
        it.searching() && it.titles().len() == 2 && it.open() == Some(it.work)
    });
}

/// The article that is open may not be one of the results: it was open before.
#[gtk::test]
fn the_undo_of_a_delete_of_an_article_that_is_no_result_opens_it_all_the_same() {
    let whole = Whole::new();
    whole.walk_to(whole.document);
    whole.search("slow");
    whole.wait("the results", |it| it.searching() && it.titles().len() == 2);
    assert_eq!(whole.open(), Some(whole.document), "still in the reader");
    press(Key::Return, NONE);
    settle();

    press(Key::Delete, NONE);
    whole.wait_for_toast("Article deleted");
    assert!(whole.is_gone(whole.document), "the one that was open");
    settle();

    press(Key::z, CTRL);

    whole.wait("the article back, and open", |it| {
        !it.is_gone(it.document) && it.open() == Some(it.document)
    });
}

#[gtk::test]
fn a_on_a_result_leaves_it_where_it_is_and_a_again_brings_it_back() {
    let whole = Whole::new();
    whole.search_slow();
    whole.walk_to(whole.plain);

    press(Key::a, NONE);
    whole.wait_for_toast("Article archived");
    settle();
    assert!(whole.archived(whole.plain));
    assert_eq!(whole.open(), Some(whole.plain), "it stays open");
    assert_eq!(whole.titles().len(), 2, "and in the results");

    press(Key::a, NONE);
    whole.wait_for_toast("Article moved to Inbox");
    settle();
    assert!(!whole.archived(whole.plain));
    assert_eq!(whole.open(), Some(whole.plain));

    for archived in [true, false] {
        press(Key::z, CTRL);
        whole.wait("the undo", |it| it.archived(it.plain) == archived);
        settle();
        assert_eq!(whole.open(), Some(whole.plain));
        assert!(whole.searching());
    }
}

/// Who chose is said among the results as in a section.
#[gtk::test]
fn a_key_that_waits_does_not_fall_on_the_result_that_j_chose() {
    let whole = Whole::new();
    // The last choice before the search is the list's own.
    whole
        .shell
        .model()
        .list
        .emit(list::Input::Select(whole.document));
    settle();
    whole.search_slow();
    whole.walk_to(whole.work);
    let held = whole.script.on.move_to.hold();
    whole.shell.send_input(Msg::Action(Id::Archive));
    whole.shell.send_input(Msg::Action(Id::Archive));
    whole.wait("the question", |_| held.arrived() == 1);

    press(Key::j, NONE);
    whole.wait("the other result", |it| it.open() == Some(it.plain));
    assert!(held.answer(Some(
        whole.script.entry(UndoKind::Move(Destination::Archive))
    )));
    settle();

    let asked = whole.script.on.move_to.asked();
    assert_eq!(asked, [(whole.work, Destination::Archive)]);
}

/// A result from a folder stays open when the search closes, and the section
/// on screen does not have it: no key may wait for a row that never leaves.
#[gtk::test]
fn the_keys_are_heard_on_a_result_that_stays_open_after_the_search() {
    let whole = Whole::new();
    whole.search_slow();
    whole.walk_to(whole.work);
    whole.close_the_search();
    assert_eq!(whole.open(), Some(whole.work), "still in the reader");

    press(Key::l, NONE);
    whole.wait("the favorite", |it| it.liked(it.work));
    settle();
    press(Key::a, NONE);
    whole.wait_for_toast("Article archived");
    settle();
    assert_eq!(whole.open(), Some(whole.work), "it was not of this section");

    press(Key::l, NONE);
    whole.wait("L after A", |it| !it.liked(it.work));
    settle();
    press(Key::a, NONE);
    whole.wait("A after A", |it| !it.archived(it.work));
    settle();

    press(Key::Delete, NONE);
    whole.wait_for_toast("Article deleted");
    assert!(whole.is_gone(whole.work));
    whole.wait("the reader to leave it", |it| it.open() != Some(it.work));
    assert!(!whole.is_gone(whole.plain));
    settle();

    // The second A brought it to Inbox, which has it now.
    press(Key::z, CTRL);
    whole.wait("the article back, and open", |it| {
        !it.is_gone(it.work) && it.open() == Some(it.work)
    });
    assert_eq!(view_of(whole.place(whole.work)), whole.shell.model().view);
}

/// Inbox never had it: the Undo of its delete goes to where it is.
#[gtk::test]
fn the_undo_of_a_delete_of_an_article_that_stayed_open_after_the_search_goes_to_its_section() {
    let whole = Whole::new();
    whole.search_slow();
    whole.walk_to(whole.work);
    whole.close_the_search();
    press(Key::Delete, NONE);
    whole.wait_for_toast("Article deleted");
    whole.wait("the reader to leave it", |it| it.open() != Some(it.work));
    settle();

    press(Key::z, CTRL);

    whole.wait("the article back, and open, in Work", |it| {
        it.open() == Some(it.work) && it.shell.model().view == view_of(it.work_folder)
    });
    assert_eq!(whole.place(whole.work), whole.work_folder);
}

/// The Undo of an action on an article that is still in front of the person
/// moves nothing but the article.
#[gtk::test]
fn the_undo_of_an_article_that_stayed_open_after_the_search_leaves_the_person_there() {
    let whole = Whole::new();
    whole.search_slow();
    whole.walk_to(whole.work);
    whole.close_the_search();
    press(Key::a, NONE);
    whole.wait_for_toast("Article archived");
    settle();

    press(Key::z, CTRL);

    whole.wait("Work again", |it| it.place(it.work) == it.work_folder);
    settle();
    assert_eq!(whole.open(), Some(whole.work));
    assert_eq!(whole.shell.model().view, INBOX);
    assert!(!whole.searching());
}

#[gtk::test]
fn move_to_folder_from_the_menu_moves_the_open_article_and_ctrl_z_brings_it_back() {
    let whole = Whole::new();
    whole.walk_to(whole.plain);
    whole.more_actions_move();

    whole.choose_folder(sample::WORK);

    whole.wait_for_toast("Article moved to Work");
    assert_eq!(whole.place(whole.plain), whole.work_folder);
    whole.wait("the next article", |it| it.open() != Some(it.plain));
    settle();

    press(Key::z, CTRL);
    whole.wait("the article back in Inbox, and open", |it| {
        it.place(it.plain) == INBOX_PLACE && it.open() == Some(it.plain)
    });
    assert_eq!(whole.toast(), None, "\"Article moved to Work\" is over");
}

const INBOX_PLACE: Destination = Destination::Inbox;

/// J and the action arrive in one go: the folders are for the article that J
/// chose.
#[gtk::test]
fn move_to_folder_right_after_j_is_for_the_article_that_j_chose() {
    let whole = Whole::new();
    whole.walk_to(whole.document);
    whole.shell.send_input(Msg::Action(Id::NextItem));
    whole.shell.send_input(Msg::Action(Id::MoveToFolder));
    whole.wait("the folders", |it| it.folders().is_some());
    settle();
    let open = whole.open().expect("an article");
    assert_ne!(open, whole.document);

    whole.choose_folder(sample::WORK);

    whole.wait_for_toast("Article moved to Work");
    assert_eq!(whole.place(open), whole.work_folder);
    assert_eq!(whole.place(whole.document), INBOX_PLACE);
}

#[gtk::test]
fn move_to_folder_of_a_result_and_its_undo_stay_in_the_search() {
    let whole = Whole::new();
    whole.search_slow();
    whole.walk_to(whole.plain);
    whole.more_actions_move();

    whole.choose_folder(sample::WORK);
    whole.wait_for_toast("Article moved to Work");
    settle();
    assert_eq!(whole.place(whole.plain), whole.work_folder);
    assert_eq!(whole.open(), Some(whole.plain), "a result stays");
    assert_eq!(whole.titles().len(), 2);

    press(Key::z, CTRL);
    whole.wait("Inbox again", |it| it.place(it.plain) == INBOX_PLACE);
    settle();
    assert!(whole.searching());
    assert_eq!(whole.open(), Some(whole.plain));
}

/// The letters do nothing in the popover, and a move does not block the keys
/// on the next article.
#[gtk::test]
fn the_keys_in_the_folders_do_nothing_and_after_the_move_they_are_for_the_next_article() {
    let whole = Whole::new();
    whole.walk_to(whole.plain);
    whole.more_actions_move();
    hold(Key::a, NONE, 3);
    press(Key::Delete, NONE);
    settle();
    assert!(!whole.archived(whole.plain) && !whole.is_gone(whole.plain));

    whole.choose_folder(sample::WORK);
    whole.wait_for_toast("Article moved to Work");
    whole.wait("the next article", |it| it.open() != Some(it.plain));
    settle();
    let next = whole.open().expect("an article");
    press(Key::a, NONE);
    whole.wait("A on it", |it| it.archived(next));
    assert_eq!(whole.place(whole.plain), whole.work_folder);
}

/// The row of `title` in the list, as what a drag takes from it.
fn drag_source(whole: &Whole, title: &str) -> gtk::DragSource {
    let label = find_all_descendants_by_css_class(&whole.list(), "list-title")
        .into_iter()
        .filter_map(|title| title.downcast::<gtk::Label>().ok())
        .find(|label| label.is_mapped() && label.label() == title)
        .expect("the row");
    let mut at = label.parent();
    while let Some(widget) = at {
        let source = widget
            .observe_controllers()
            .iter::<glib::Object>()
            .filter_map(Result::ok)
            .find_map(|controller| controller.downcast::<gtk::DragSource>().ok());
        if let Some(source) = source {
            return source;
        }
        at = widget.parent();
    }
    panic!("no drag source over {title:?}");
}

fn drop_on(whole: &Whole, item: ItemId, title: &str) {
    let sidebar = find_descendant_by_type::<adw::Sidebar>(&whole.window).expect("the sidebar");
    let at = (0..)
        .map_while(|at| sidebar.item(at))
        .position(|item| item.title().as_deref() == Some(title))
        .and_then(|at| u32::try_from(at).ok())
        .expect("the row of the folder");
    assert!(sidebar.emit_by_name::<bool>(
        "drop",
        &[
            &at,
            &glib::BoxedValue(item.0.to_value()),
            &gtk::gdk::DragAction::MOVE
        ],
    ));
}

/// The article is taken by the mouse while A, pressed on it a moment ago, is
/// on its way: both are done, the last one wins, and the keys go on.
#[gtk::test]
fn a_drag_while_an_action_is_on_its_way() {
    let whole = Whole::new();
    whole.walk_to(whole.plain);
    let held = whole.script.on.move_to.hold();
    press(Key::a, NONE);
    whole.wait("the question", |_| held.arrived() == 1);
    let source = drag_source(&whole, sample::PLAIN);
    source.emit_by_name::<()>("drag-begin", &[&None::<gtk::gdk::Drag>]);
    settle();

    // The core archives it, and answers, with the article in the hand.
    let undo = now(whole.core.move_to(whole.plain, Destination::Archive)).expect("archived");
    assert!(held.answer(undo));
    held.open();
    whole.wait("the next article", |it| it.open() != Some(it.plain));
    settle();

    drop_on(&whole, whole.plain, sample::WORK);
    source.emit_by_name::<()>("drag-end", &[&None::<gtk::gdk::Drag>, &false]);
    whole.wait_for_toast("Article moved to Work");
    assert_eq!(whole.place(whole.plain), whole.work_folder);

    let next = whole.open().expect("an article");
    let before = whole.liked(next);
    press(Key::l, NONE);
    whole.wait("L on the next one", |it| it.liked(next) != before);
}

/// Each failure is of its own action, and what failed is still as it was.
#[gtk::test]
fn each_failure_is_told_and_changes_nothing() {
    let words = crate::core::words::sentence(&full());
    let whole = Whole::new();
    let on = &whole.script.on;
    on.delete.fail(full());
    // A, and the choice of a folder.
    on.move_to.fail(full());
    on.move_to.fail(full());
    whole.search_slow();
    whole.walk_to(whole.plain);
    let close = |whole: &Whole| {
        let toast = whole
            .shell
            .model()
            .showing
            .as_ref()
            .map(|it| it.toast.clone());
        toast.expect("a toast").dismiss();
        whole.wait("no toast", |it| it.toast().is_none());
    };

    press(Key::Delete, NONE);
    whole.wait_for_toast(&words);
    close(&whole);
    press(Key::a, NONE);
    whole.wait_for_toast(&words);
    close(&whole);
    whole.more_actions_move();
    whole.choose_folder(sample::WORK);
    whole.wait_for_toast(&words);

    settle();
    assert_eq!(whole.open(), Some(whole.plain));
    assert_eq!(whole.titles().len(), 2);
    assert_eq!(whole.place(whole.plain), INBOX_PLACE);
    assert_eq!(whole.core.last_undo(), None, "nothing to take back");

    // The next key works.
    press(Key::a, NONE);
    whole.wait_for_toast("Article archived");
    // And an Undo that fails is told, and can be asked again.
    on.undo_last.fail(full());
    press(Key::z, CTRL);
    whole.wait_for_toast(&words);
    assert!(whole.archived(whole.plain));
    press(Key::z, CTRL);
    whole.wait("the undo", |it| !it.archived(it.plain));
}
