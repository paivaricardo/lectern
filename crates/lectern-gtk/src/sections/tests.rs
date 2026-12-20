// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sections pane on the headless display: the rows of the library of the
//! tests, what a choice says, what the window asks of it, the menus, the
//! drops, the narrow arrangement and the answers that come late or not at all.
//! The rules of what the sidebar holds are tested without a display, in
//! `plan.rs` and `menus.rs`.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use lectern_core::facade::events::Articles;
use lectern_core::facade::row::{FolderEntry, Sidebar};
use lectern_core::facade::state::{Account, Status as SyncStatus, Token};
use lectern_core::library::tags::TagCount;
use lectern_core::library::types::{Folder, FolderId, Residence, Tag, TagId};
use relm4::adw;
use relm4::adw::prelude::*;
use relm4::gtk::{self, gdk, glib};

use super::*;
use crate::testing::display::{
    close_all_windows, resize, start_application, wait_for_frames, wait_until,
};
use crate::testing::fixture::{sample, Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::{find_all_descendants_by_type, find_descendant_by_type};
use crate::testing::ComponentTester;

/// The pane, on a window, with what it said to the toasts and the script that
/// stands for the core.
struct Pane {
    tester: ComponentTester<Sections>,
    window: gtk::Window,
    notices: Notices,
    script: Arc<Script>,
    fixture_folders: Vec<Folder>,
}

impl Drop for Pane {
    fn drop(&mut self) {
        close_all_windows();
    }
}

fn open(fixture: Fixture) -> Pane {
    open_at(fixture, Area::ToRead, INBOX, |_| {})
}

/// The pane at `area` and `view`, after `setup` said what the core answers.
fn open_at(fixture: Fixture, area: Area, view: View, setup: impl FnOnce(&Script)) -> Pane {
    launch(fixture, area, view, setup, true)
}

fn open_undrawn_with(
    answer: impl Fn(&(usize, Option<TagId>)) -> Result<Sidebar, FacadeError> + Send + Sync + 'static,
) -> Pane {
    launch(
        Fixture::new(),
        Area::ToRead,
        INBOX,
        |script| script.on.sidebar.answer_with(answer),
        false,
    )
}

/// The pane on a window that is never shown. A test that only reads the model,
/// the widgets and what the pane said needs no drawing, and Broadway goes down
/// now and then (`append_node_ops`, "reused_node->consumed") when pages or
/// rows change under one.
fn open_undrawn(fixture: Fixture) -> Pane {
    launch(fixture, Area::ToRead, INBOX, |_| {}, false)
}

fn launch(
    fixture: Fixture,
    area: Area,
    view: View,
    setup: impl FnOnce(&Script),
    draw: bool,
) -> Pane {
    start_application();
    let (core, script) = fixture.scripted();
    setup(&script);
    let (toasts, notices) = Notices::collect();
    // Only the library of the screens has folders to look up.
    let fixture_folders = if fixture.rows().iter().any(|row| row.folder.is_some()) {
        [sample::WORK, sample::KEPT_HERE]
            .iter()
            .map(|title| fixture.folder(title))
            .collect()
    } else {
        Vec::new()
    };
    let tester = ComponentTester::<Sections>::launch_keeping(
        Init {
            area,
            view,
            services: Services { core, toasts },
        },
        fixture,
    );
    let window = gtk::Window::new();
    window.set_default_size(296, 700);
    // In the app the close button is over another pane: here it would take the
    // place of the names of the switcher.
    window.set_deletable(false);
    window.set_child(Some(tester.widget()));
    if draw {
        window.present();
        wait_until("the pane to open", || window.is_mapped());
    }
    Pane {
        tester,
        window,
        notices,
        script,
        fixture_folders,
    }
}

impl Pane {
    fn sidebar(&self) -> adw::Sidebar {
        self.tester.model().sidebar.widget.clone()
    }

    /// The rows as the person reads them: the title and the count that is
    /// shown, empty for none.
    fn rows(&self) -> Vec<(String, String)> {
        let sidebar = self.sidebar();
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

    fn titles(&self) -> Vec<String> {
        self.rows().into_iter().map(|(title, _)| title).collect()
    }

    fn count_of(&self, title: &str) -> String {
        self.rows()
            .into_iter()
            .find(|(row, _)| row == title)
            .unwrap_or_else(|| panic!("no row {title:?} in {:?}", self.titles()))
            .1
    }

    fn index_of(&self, title: &str) -> u32 {
        self.titles()
            .iter()
            .position(|row| row == title)
            .and_then(|at| u32::try_from(at).ok())
            .unwrap_or_else(|| panic!("no row {title:?} in {:?}", self.titles()))
    }

    fn selected_title(&self) -> Option<String> {
        self.sidebar()
            .selected_item()
            .and_then(|item| item.title())
            .map(|title| title.to_string())
    }

    /// Nothing is drawn from here on. A test that only reads the model, the
    /// widgets and what the pane said does not need the display, and Broadway
    /// goes down now and then (`append_node_ops`, "reused_node->consumed")
    /// when rows or pages change under a drawing.
    fn undrawn(&self) {
        self.window.set_visible(false);
        self.tester.process_events();
    }

    fn drawn(&self) -> bool {
        self.window.is_mapped()
    }

    fn loaded(&self) {
        // The first answer has the folders, and no question is out: what was
        // asked is what the screen shows.
        wait_until("the sidebar to load", || {
            let model = self.tester.model();
            model.data.is_some() && model.reads.out.is_none()
        });
        // And the first drawing is over: Broadway goes down now and then (an
        // `append_node_ops` assertion) when the rows change under a drawing.
        if self.drawn() {
            wait_for_frames(&self.window, 2);
        }
    }

    /// What the pane said since the last time, in words.
    fn said(&self) -> Vec<String> {
        self.tester.process_events();
        std::iter::from_fn(|| self.tester.try_recv_output())
            .map(|output| describe(&output))
            .collect()
    }

    /// Waits for what the pane says, and gives it back.
    fn said_at_least(&self, count: usize) -> Vec<String> {
        let mut said = Vec::new();
        wait_until("the pane to speak", || {
            said.extend(self.said());
            said.len() >= count
        });
        said
    }

    /// What the person does: chooses a row by clicking it. A click moves the
    /// selection and then activates the row.
    fn click(&self, title: &str) {
        let at = self.index_of(title);
        self.sidebar().set_selected(at);
        self.sidebar().emit_by_name::<()>("activated", &[&at]);
        self.tester.process_events();
    }

    fn send(&self, input: Input) {
        self.tester.send_input(input);
        self.tester.process_events();
    }

    /// The row of the sidebar that shows `title`, as GTK builds it.
    fn row_widget(&self, title: &str) -> gtk::ListBoxRow {
        find_all_descendants_by_type::<gtk::ListBoxRow>(&self.sidebar())
            .into_iter()
            .find(|row| {
                find_all_descendants_by_type::<gtk::Label>(row)
                    .iter()
                    .any(|label| label.text() == title)
            })
            .unwrap_or_else(|| panic!("no widget for the row {title:?}"))
    }

    /// A long press, which is what a secondary click does.
    fn long_press(&self, title: &str) {
        let press = self
            .row_widget(title)
            .observe_controllers()
            .iter::<glib::Object>()
            .filter_map(Result::ok)
            .find_map(|controller| controller.downcast::<gtk::GestureLongPress>().ok())
            .expect("a row has a long press gesture");
        press.emit_by_name::<()>("pressed", &[&10.0_f64, &10.0_f64]);
        wait_for_frames(&self.window, 1);
    }

    fn popover(&self) -> Option<gtk::PopoverMenu> {
        find_descendant_by_type(&self.sidebar())
    }

    fn folder(&self, title: &str) -> FolderId {
        self.fixture_folders
            .iter()
            .find(|folder| folder.title == title)
            .expect("a folder of the library")
            .id
    }
}

fn describe(output: &Output) -> String {
    match output {
        Output::AreaChosen(area) => format!("area {area:?}"),
        Output::Entered => "entered".to_owned(),
        Output::GaveUp => "gave up".to_owned(),
        Output::ViewChosen { view, name } => format!("view {} {name}", short(*view)),
        Output::Renamed(name) => format!("renamed {name}"),
        Output::MenuOpened(view) => format!("menu {}", short(*view)),
        Output::Drop { item, to } => format!("drop {} on {to:?}", item.0),
    }
}

fn short(view: View) -> String {
    match view {
        View::Folder(id) => format!("folder {}", id.0),
        View::Tag(id) => format!("tag {}", id.0),
        other => format!("{other:?}"),
    }
}

// --- Values for what the core answers -------------------------------------

pub(super) fn folder(id: i64, title: &str, residence: Residence, items: u64) -> FolderEntry {
    FolderEntry {
        folder: Folder {
            id: FolderId(id),
            residence,
            remote_id: None,
            title: title.to_owned(),
            position: id,
        },
        items,
    }
}

pub(super) fn tag(id: i64, name: &str, items: u32) -> TagCount {
    TagCount {
        tag: Tag {
            id: TagId(id),
            remote_id: None,
            name: name.to_owned(),
        },
        items,
    }
}

pub(super) fn sidebar_data(folders: Vec<FolderEntry>, tags: Vec<TagCount>) -> Sidebar {
    Sidebar {
        inbox: 7,
        favorites: 0,
        archive: 2,
        tags_total: tags.len(),
        folders,
        tags,
        open_tag: None,
    }
}

/// The core answers every question about the sidebar with `data`.
pub(super) fn always(script: &Script, data: Sidebar) {
    script.on.sidebar.answer_with(move |_| Ok(data.clone()));
}

fn connected() -> SyncStatus {
    SyncStatus {
        account: Account::Connected {
            username: None,
            sync: true,
            last_sync: None,
            token: Token::Working,
        },
        ..SyncStatus::nothing()
    }
}

// --- The rows -------------------------------------------------------------

#[gtk::test]
fn the_rows_are_the_library_with_its_counts_and_the_tags_most_used_first() {
    let pane = open(Fixture::with_library());
    pane.loaded();

    assert_eq!(
        pane.rows(),
        [
            ("Inbox".to_owned(), "4".to_owned()),
            ("Favorites".to_owned(), "2".to_owned()),
            ("Archive".to_owned(), "3".to_owned()),
            (sample::WORK.to_owned(), "1".to_owned()),
            (sample::KEPT_HERE.to_owned(), "1".to_owned()),
            (sample::ESSAYS.to_owned(), "3".to_owned()),
            // Ties are the core's to order; the screen shows what it was given.
            (pane.rows()[6].0.clone(), "1".to_owned()),
            (pane.rows()[7].0.clone(), "1".to_owned()),
        ]
    );
    // A tag with no article is not in the sidebar, and three tags are not
    // more than five: there is nothing to show all of.
    assert!(!pane.titles().contains(&sample::UNUSED.to_owned()));
    assert!(pane
        .titles()
        .iter()
        .all(|title| !title.starts_with("Show All")));
    assert_eq!(pane.selected_title().as_deref(), Some("Inbox"));
    assert_eq!(pane.said(), Vec::<String>::new(), "loading says nothing");
}

#[gtk::test]
fn a_count_of_zero_is_not_shown() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, sidebar_data(vec![], vec![]));
    });
    pane.loaded();

    assert_eq!(pane.count_of("Inbox"), "7");
    assert_eq!(pane.count_of("Favorites"), "");
    assert!(pane
        .sidebar()
        .item(1)
        .expect("Favorites")
        .suffix()
        .is_none());
}

#[gtk::test]
fn the_crossed_cloud_marks_a_folder_only_in_lectern_once_an_account_is_connected() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    let clouds = |pane: &Pane| -> Vec<bool> {
        [sample::WORK, sample::KEPT_HERE]
            .iter()
            .map(|title| {
                let item = pane.sidebar().item(pane.index_of(title)).expect("a row");
                item.suffix().is_some_and(|suffix| {
                    find_descendant_by_type::<gtk::Image>(&suffix).is_some_and(|icon| {
                        icon.icon_name().as_deref() == Some("cloud-disabled-symbolic")
                    })
                })
            })
            .collect()
    };
    assert_eq!(
        clouds(&pane),
        [false, false],
        "no account, nothing is marked"
    );

    pane.send(Input::Core(Event::Status(connected())));
    assert_eq!(clouds(&pane), [false, true]);
    // The count stays beside the cloud.
    assert_eq!(pane.count_of(sample::KEPT_HERE), "1");

    pane.send(Input::Core(Event::Status(SyncStatus::nothing())));
    assert_eq!(
        clouds(&pane),
        [false, false],
        "disconnected, unmarked again"
    );
}

#[gtk::test]
fn the_names_that_come_from_outside_are_shown_as_they_are_and_never_as_markup() {
    let awkward = [
        "R&D <b>bold</b> & more",
        "Reading 📚 list 🌍",
        "a rather long name for a folder that cannot possibly fit in two hundred and ninety six pixels of sidebar",
        "Same name",
        "Same name",
    ];
    let folders: Vec<_> = awkward
        .iter()
        .zip(10..)
        .map(|(title, id)| folder(id, title, Residence::Instapaper, 1))
        .collect();
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, sidebar_data(folders, vec![tag(1, "<tag> & 🏷", 2)]));
    });
    pane.loaded();

    let titles = pane.titles();
    for name in awkward {
        assert!(titles.contains(&name.to_owned()), "{name:?} in {titles:?}");
    }
    assert!(titles.contains(&"<tag> & 🏷".to_owned()));
    // The tooltip is markup for libadwaita: the name is escaped in it.
    let item = pane
        .sidebar()
        .item(pane.index_of(awkward[0]))
        .expect("a row");
    assert_eq!(
        item.tooltip().as_deref(),
        Some("R&amp;D &lt;b&gt;bold&lt;/b&gt; &amp; more")
    );
    // Two folders with one name are two rows, and each leads to its own.
    pane.click("Same name");
    let said = pane.said_at_least(2);
    assert_eq!(said, ["view folder 13 Same name", "entered"]);
    let second = pane
        .sidebar()
        .item(pane.index_of("Same name") + 1)
        .expect("the other");
    let at = second.index();
    pane.sidebar().set_selected(at);
    pane.sidebar().emit_by_name::<()>("activated", &[&at]);
    assert_eq!(
        pane.said_at_least(2),
        ["view folder 14 Same name", "entered"]
    );
}

#[gtk::test]
fn hundreds_of_tags_are_five_and_show_all_tags() {
    let tags: Vec<_> = (1..=300)
        .map(|id| {
            tag(
                id,
                &format!("tag {id}"),
                u32::try_from(400 - id).expect("a count"),
            )
        })
        .collect();
    let total = tags.len();
    let shown: Vec<_> = tags.iter().take(TOP_TAGS).cloned().collect();
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        let mut data = sidebar_data(vec![], shown);
        data.tags_total = total;
        always(script, data);
    });
    pane.loaded();

    let titles = pane.titles();
    assert_eq!(
        &titles[titles.len() - 6..],
        [
            "tag 1",
            "tag 2",
            "tag 3",
            "tag 4",
            "tag 5",
            "Show All Tags (300)"
        ]
    );
    assert_eq!(
        pane.script.on.sidebar.last_asked().map(|(top, _)| top),
        Some(TOP_TAGS),
        "the core is asked for five, not for all"
    );
}

/// The core answers with the `total` tags `t1`, `t2`… (the first of them the
/// most used), as many as it is asked for.
fn tags_up_to(total: i64) -> impl Fn(&(usize, Option<TagId>)) -> Result<Sidebar, FacadeError> {
    move |(top, open)| {
        let all: Vec<_> = (1..=total)
            .map(|id| tag(id, &format!("t{id}"), 3))
            .collect();
        let mut data = sidebar_data(vec![], all[..all.len().min(*top)].to_vec());
        data.tags_total = all.len();
        data.open_tag = all
            .iter()
            .find(|count| Some(count.tag.id) == *open)
            .cloned();
        Ok(data)
    }
}

/// The row is pressed, not entered: the mark goes back to the section on screen
/// at once, and does not wait on the row for the tags to come.
#[gtk::test]
fn the_section_on_screen_is_marked_while_all_the_tags_are_being_read() {
    let pane = open_undrawn_with(tags_up_to(9));
    pane.loaded();
    let before = pane.selected_title();
    assert!(before.is_some());
    let gate = pane.script.on.sidebar.hold();

    pane.click("Show All Tags (9)");

    assert!(!pane.titles().contains(&"t9".to_owned()), "not read yet");
    assert_eq!(pane.selected_title(), before);
    drop(gate);
}

#[gtk::test]
fn show_all_tags_opens_the_rest_in_place_and_show_fewer_tags_closes_it() {
    let pane = open_undrawn_with(tags_up_to(9));
    pane.loaded();
    assert_eq!(
        pane.script.on.sidebar.last_asked().map(|(top, _)| top),
        Some(TOP_TAGS)
    );

    pane.click("Show All Tags (9)");
    wait_until("all the tags", || pane.titles().contains(&"t9".to_owned()));
    let titles = pane.titles();
    assert_eq!(
        &titles[titles.len() - 10..],
        [
            "t1",
            "t2",
            "t3",
            "t4",
            "t5",
            "t6",
            "t7",
            "t8",
            "t9",
            "Show Fewer Tags"
        ]
    );
    // Nothing is said to the window, and the section on screen is the same.
    assert_eq!(pane.said(), Vec::<String>::new());
    assert_eq!(
        pane.script.on.sidebar.last_asked().map(|(top, _)| top),
        Some(usize::MAX)
    );

    pane.click("Show Fewer Tags");
    wait_until("five tags", || !pane.titles().contains(&"t9".to_owned()));
    let titles = pane.titles();
    assert_eq!(
        &titles[titles.len() - 6..],
        ["t1", "t2", "t3", "t4", "t5", "Show All Tags (9)"]
    );
    assert_eq!(pane.said(), Vec::<String>::new());
}

#[gtk::test]
fn the_keyboard_opens_and_closes_the_tags_from_the_same_row_that_keeps_the_focus() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        script.on.sidebar.answer_with(tags_up_to(9));
    });
    pane.loaded();
    let row = pane.row_widget("Show All Tags (9)");
    row.grab_focus();
    pane.tester.process_events();
    // Not painted from here on: see the note above.
    pane.window.set_visible(false);
    pane.tester.process_events();
    let before = pane.said();

    pane.sidebar()
        .emit_by_name::<()>("activated", &[&pane.index_of("Show All Tags (9)")]);
    wait_until("all the tags", || pane.titles().contains(&"t9".to_owned()));
    assert_eq!(
        pane.row_widget("Show Fewer Tags"),
        row,
        "the row is the same widget"
    );
    let focus = gtk::prelude::GtkWindowExt::focus(&pane.window).expect("a focus");
    assert!(
        focus == row || focus.is_ancestor(&row) || row.is_ancestor(&focus),
        "the focus stayed on the row"
    );

    pane.sidebar()
        .emit_by_name::<()>("activated", &[&pane.index_of("Show Fewer Tags")]);
    wait_until("five tags", || !pane.titles().contains(&"t9".to_owned()));
    assert_eq!(pane.row_widget("Show All Tags (9)"), row);
    assert_eq!(before, Vec::<String>::new());
    assert_eq!(pane.said(), Vec::<String>::new());
}

#[gtk::test]
fn the_rows_above_the_button_are_not_touched_when_the_tags_open_and_close() {
    let pane = open_undrawn_with(tags_up_to(40));
    pane.loaded();
    let rows = find_all_descendants_by_type::<gtk::ListBoxRow>(&pane.sidebar());
    let first_eight = rows[..8].to_vec();

    pane.click("Show All Tags (40)");
    wait_until("all the tags", || pane.titles().contains(&"t40".to_owned()));
    assert_eq!(
        find_all_descendants_by_type::<gtk::ListBoxRow>(&pane.sidebar())[..8],
        first_eight,
        "the three sections, the folders row and the first tags stay"
    );
    pane.click("Show Fewer Tags");
    wait_until("five tags", || !pane.titles().contains(&"t40".to_owned()));
    assert_eq!(
        find_all_descendants_by_type::<gtk::ListBoxRow>(&pane.sidebar())[..8],
        first_eight
    );
}

#[gtk::test]
fn the_tag_on_screen_stays_in_the_list_when_the_rest_closes() {
    let pane = open_undrawn_with(tags_up_to(9));
    pane.loaded();
    pane.click("Show All Tags (9)");
    wait_until("all the tags", || pane.titles().contains(&"t9".to_owned()));
    pane.click("t8");
    let _ = pane.said();

    pane.click("Show Fewer Tags");
    wait_until("five tags", || !pane.titles().contains(&"t9".to_owned()));
    let titles = pane.titles();
    // As in the mockup: the tag on screen is the sixth, before the button.
    assert_eq!(
        &titles[titles.len() - 7..],
        ["t1", "t2", "t3", "t4", "t5", "t8", "Show All Tags (9)"]
    );
    assert_eq!(
        pane.said(),
        Vec::<String>::new(),
        "and still the section on screen"
    );
}

#[gtk::test]
fn the_choice_is_kept_through_the_events_and_the_button_goes_with_five_tags_or_fewer() {
    let total = Arc::new(AtomicI64::new(9));
    let pane = open_undrawn_with({
        let total = Arc::clone(&total);
        move |asked: &(usize, Option<TagId>)| tags_up_to(total.load(Ordering::SeqCst))(asked)
    });
    pane.loaded();
    pane.click("Show All Tags (9)");
    wait_until("all the tags", || pane.titles().contains(&"t9".to_owned()));

    // A new tag: still all of them, now ten.
    total.store(10, Ordering::SeqCst);
    pane.send(Input::Core(Event::Tags));
    wait_until("ten", || pane.titles().contains(&"t10".to_owned()));
    assert_eq!(
        pane.titles().last().map(String::as_str),
        Some("Show Fewer Tags")
    );

    // Down to five: nothing to open or close.
    total.store(5, Ordering::SeqCst);
    pane.send(Input::Core(Event::Tags));
    wait_until("five", || !pane.titles().contains(&"t6".to_owned()));
    assert!(pane
        .titles()
        .iter()
        .all(|title| !title.starts_with("Show ")));

    // Up again: the person had asked for all of them.
    total.store(8, Ordering::SeqCst);
    pane.send(Input::Core(Event::Tags));
    wait_until("eight", || pane.titles().contains(&"t8".to_owned()));
    assert_eq!(
        pane.titles().last().map(String::as_str),
        Some("Show Fewer Tags")
    );
}

/// Three hundred tags: what the window does while they open, measured and not
/// asserted (`cargo test -- --nocapture` shows it).
#[gtk::test]
fn three_hundred_tags_open_and_close() {
    let pane = open_undrawn_with(tags_up_to(300));
    pane.loaded();
    let started = std::time::Instant::now();
    pane.click("Show All Tags (300)");
    wait_until("all the tags", || {
        pane.titles().contains(&"t300".to_owned())
    });
    let opened = started.elapsed();
    let started = std::time::Instant::now();
    pane.click("Show Fewer Tags");
    wait_until("five tags", || !pane.titles().contains(&"t300".to_owned()));
    eprintln!(
        "300 tags: opened in {opened:?}, closed in {:?}",
        started.elapsed()
    );
    assert_eq!(pane.titles().len(), 3 + 1 + 5 + 1);
}

// --- What a choice says -----------------------------------------------------

#[gtk::test]
fn a_click_chooses_the_section_and_enters_it_and_clicking_it_again_only_enters() {
    let pane = open(Fixture::with_library());
    pane.loaded();

    pane.click("Favorites");
    assert_eq!(pane.said(), ["view Liked Favorites", "entered"]);
    assert_eq!(pane.selected_title().as_deref(), Some("Favorites"));

    // Activating the row that is chosen already is not another choice, but the
    // person is done again: with the pane over the list it closes the pane,
    // and when narrow it goes to the list.
    pane.click("Favorites");
    assert_eq!(pane.said(), ["entered"]);

    pane.click(sample::WORK);
    let work = pane.folder(sample::WORK);
    assert_eq!(
        pane.said(),
        [format!("view folder {} Work", work.0), "entered".to_owned()]
    );
    assert_eq!(pane.tester.model().view(), View::Folder(work));
}

#[gtk::test]
fn the_selection_that_moves_by_a_key_is_a_choice_without_an_activation() {
    let pane = open(Fixture::with_library());
    pane.loaded();

    pane.sidebar().set_selected(pane.index_of("Archive"));
    pane.tester.process_events();

    assert_eq!(pane.said(), ["view Archive Archive"]);
}

#[gtk::test]
fn select_is_always_answered_also_for_the_section_on_screen() {
    let pane = open(Fixture::with_library());
    pane.loaded();

    pane.send(Input::Select(INBOX));
    assert_eq!(pane.said(), ["view Inbox Inbox"]);

    pane.send(Input::Select(View::Archive));
    assert_eq!(pane.said(), ["view Archive Archive"]);
    assert_eq!(pane.selected_title().as_deref(), Some("Archive"));
    // The count of the section was asked for: the next `Select` waits for that
    // answer to be as new as the events (the tests of the answer are below).
    pane.loaded();
    pane.send(Input::Select(View::Archive));
    assert_eq!(pane.said(), ["view Archive Archive"]);
}

#[gtk::test]
fn select_of_a_known_folder_is_answered_at_once_with_no_wait_for_the_core() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    // From here the core answers nothing: a question would wait for ever.
    let gate = pane.script.on.sidebar.hold();
    let work = pane.folder(sample::WORK);

    pane.send(Input::Select(View::Folder(work)));

    assert_eq!(pane.said(), [format!("view folder {} Work", work.0)]);
    assert_eq!(pane.selected_title().as_deref(), Some("Work"));
    drop(gate);
}

#[gtk::test]
fn select_of_a_section_that_is_gone_is_answered_with_inbox() {
    let pane = open(Fixture::with_library());
    pane.loaded();

    pane.send(Input::Select(View::Folder(FolderId(999))));
    let said = pane.said_at_least(1);

    assert_eq!(said, ["view Inbox Inbox"]);
    assert_eq!(pane.selected_title().as_deref(), Some("Inbox"));
    assert_eq!(pane.tester.model().view(), INBOX);
}

#[gtk::test]
fn select_of_a_tag_outside_the_most_used_asks_for_it_and_keeps_it_in_the_list() {
    let mut data = sidebar_data(vec![], vec![tag(1, "common", 9)]);
    data.tags_total = 40;
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        let known = data.clone();
        script.on.sidebar.answer_with(move |(_, open)| {
            let mut answer = known.clone();
            answer.open_tag = open.map(|id| tag(id.0, "obscure", 1));
            Ok(answer)
        });
    });
    pane.loaded();

    pane.send(Input::Select(View::Tag(TagId(30))));
    let said = pane.said_at_least(1);

    assert_eq!(said, ["view tag 30 obscure"]);
    assert_eq!(
        pane.script.on.sidebar.last_asked(),
        Some((TOP_TAGS, Some(TagId(30)))),
        "the question names the tag that is wanted"
    );
    wait_until("the tag in the list", || {
        pane.titles().contains(&"obscure".to_owned())
    });
    assert_eq!(pane.count_of("obscure"), "1");
    assert_eq!(pane.selected_title().as_deref(), Some("obscure"));

    // Leaving it, it leaves the list: it is not one of the most used.
    pane.click("Inbox");
    wait_until("the tag to leave", || {
        !pane.titles().contains(&"obscure".to_owned())
    });
}

// --- What changes while it is on screen --------------------------------------

#[gtk::test]
fn a_count_that_changes_is_read_again_and_the_rows_stay_where_they_are() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    pane.click("Favorites");
    pane.said();

    pane.script
        .on
        .sidebar
        .answer_with(|_| Ok(sidebar_data(vec![], vec![])));
    pane.send(Input::Core(Event::Articles(Articles::Changed {
        items: vec![ItemId(1)],
    })));
    wait_until("the new count", || pane.count_of("Inbox") == "7");

    // Same rows changed in place: this is the object that was there, and the
    // person's choice stays.
    assert_eq!(pane.selected_title().as_deref(), Some("Favorites"));
    // The folders went: the sidebar says so.
    assert!(!pane.titles().contains(&sample::WORK.to_owned()));
    assert_eq!(pane.said(), Vec::<String>::new());
}

#[gtk::test]
fn a_folder_that_disappears_while_it_is_on_screen_sends_the_person_to_inbox() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    pane.click(sample::WORK);
    pane.said();

    // Another device deleted it: the next answer has no such folder.
    let work = pane.folder(sample::WORK);
    pane.script.on.sidebar.answer_with(move |_| {
        Ok(sidebar_data(
            vec![folder(99, "Other", Residence::Instapaper, 0)],
            vec![],
        ))
    });
    pane.send(Input::Core(Event::Folders));
    let said = pane.said_at_least(1);

    assert_eq!(said, ["view Inbox Inbox"]);
    assert_eq!(pane.selected_title().as_deref(), Some("Inbox"));
    assert_ne!(pane.tester.model().view(), View::Folder(work));
}

#[gtk::test]
fn a_folder_that_is_gone_when_the_app_opens_is_inbox() {
    let missing = View::Folder(FolderId(4242));
    let pane = open_at(Fixture::with_library(), Area::ToRead, missing, |_| {});

    let said = pane.said_at_least(1);

    assert_eq!(said, ["view Inbox Inbox"]);
    assert_eq!(pane.tester.model().view(), INBOX);
}

#[gtk::test]
fn the_name_of_the_folder_that_is_open_comes_when_the_app_opens() {
    let probe = Fixture::with_library();
    let work = probe.folder(sample::WORK).id;
    let pane = open_at(probe, Area::ToRead, View::Folder(work), |_| {});

    let said = pane.said_at_least(1);

    // Only the title of the list: the selection and the page stay.
    assert_eq!(said, ["renamed Work"]);
    wait_until("the row to be selected", || {
        pane.selected_title().as_deref() == Some("Work")
    });
}

#[gtk::test]
fn a_folder_that_gets_another_name_says_it_and_does_not_choose_it_again() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    pane.click(sample::WORK);
    let work = pane.folder(sample::WORK);
    pane.said();

    pane.script.on.sidebar.answer_with(move |_| {
        Ok(sidebar_data(
            vec![folder(work.0, "Work, renamed", Residence::Instapaper, 1)],
            vec![],
        ))
    });
    pane.send(Input::Core(Event::Folders));
    let said = pane.said_at_least(1);

    assert_eq!(said, ["renamed Work, renamed"]);
    assert_eq!(pane.selected_title().as_deref(), Some("Work, renamed"));
    // And once is enough: the next answer with the same name says nothing.
    pane.send(Input::Core(Event::Folders));
    wait_until("the question", || pane.script.on.sidebar.times() >= 3);
    pane.tester.process_events();
    assert_eq!(pane.said(), Vec::<String>::new());
}

#[gtk::test]
fn the_tag_that_loses_its_last_article_stays_while_it_is_open() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        script.on.sidebar.answer_with(|(_, open)| {
            let mut data = sidebar_data(vec![], vec![tag(1, "common", 9)]);
            data.open_tag = open.map(|id| tag(id.0, "lonely", 0));
            Ok(data)
        });
    });
    pane.loaded();
    pane.send(Input::Select(View::Tag(TagId(5))));
    pane.said_at_least(1);

    pane.send(Input::Core(Event::Tags));
    pane.tester.process_events();

    wait_until("lonely", || pane.titles().contains(&"lonely".to_owned()));
    assert_eq!(pane.count_of("lonely"), "", "zero is not shown");
    assert_eq!(pane.selected_title().as_deref(), Some("lonely"));
}

// --- Asking the core --------------------------------------------------------

#[gtk::test]
fn a_burst_of_events_is_one_question_at_a_time() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    let gate = pane.script.on.sidebar.hold();
    let before = pane.script.on.sidebar.times();

    for _ in 0..10 {
        pane.send(Input::Core(Event::Articles(Articles::Changed {
            items: vec![ItemId(1)],
        })));
    }
    assert_eq!(gate.arrived(), 1, "one question is out");
    assert_eq!(pane.script.on.sidebar.times(), before + 1);

    // When it is answered, one more asks what changed meanwhile.
    gate.answer(sidebar_data(vec![], vec![]));
    wait_until("the next question", || gate.arrived() == 2);
    gate.answer(sidebar_data(vec![], vec![]));
    pane.tester.process_events();
    assert_eq!(gate.arrived(), 2, "and no more");
}

#[gtk::test]
fn an_answer_that_comes_late_is_dropped() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |_| {});
    let gate = pane.script.on.sidebar.hold();
    // The first question was asked before the hold: let the loading finish.
    pane.script.on.sidebar.unscript();
    pane.loaded();
    let gate = {
        drop(gate);
        pane.script.on.sidebar.hold()
    };

    // Two questions are out: the second replaces the first.
    pane.send(Input::Core(Event::Reload));
    pane.send(Input::Select(View::Tag(TagId(1))));
    assert_eq!(gate.arrived(), 2);

    gate.answer(sidebar_data(
        vec![folder(1, "Stale", Residence::Instapaper, 1)],
        vec![],
    ));
    pane.tester.process_events();
    assert!(
        !pane.titles().contains(&"Stale".to_owned()),
        "the answer of the question that was replaced is not shown"
    );

    gate.answer(sidebar_data(
        vec![folder(2, "Fresh", Residence::Instapaper, 1)],
        vec![],
    ));
    wait_until("the fresh answer", || {
        pane.titles().contains(&"Fresh".to_owned())
    });
}

#[gtk::test]
fn a_pull_that_brings_unlisted_articles_is_read_at_most_once_a_second() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    let before = pane.script.on.sidebar.times();

    for _ in 0..5 {
        pane.send(Input::Core(Event::Articles(Articles::Unknown)));
    }
    assert_eq!(
        pane.script.on.sidebar.times(),
        before,
        "nothing is asked at once"
    );
    wait_until("the second to go by", || {
        pane.script.on.sidebar.times() > before
    });
    // Timers that were let go one for each event would come in the same
    // moment, and their questions one after the other.
    crate::testing::display::run_for(Duration::from_millis(400));
    assert_eq!(
        pane.script.on.sidebar.times(),
        before + 1,
        "five events, one question"
    );
}

#[gtk::test]
fn a_failed_read_is_said_once_keeps_the_rows_and_is_said_again_after_a_good_one() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    let rows = pane.rows();

    for _ in 0..3 {
        pane.script.on.sidebar.fail(FacadeError::Offline);
        pane.send(Input::Core(Event::Folders));
        wait_until("the failed question", || {
            pane.script.on.sidebar.times() >= 2
        });
        pane.tester.process_events();
    }
    pane.notices.wait_for(1);
    pane.tester.process_events();
    assert_eq!(pane.notices.all().len(), 1, "once for the whole streak");
    assert_eq!(pane.rows(), rows, "a failure does not empty the sidebar");

    // One that works, and then another failure: said again.
    let before = pane.script.on.sidebar.times();
    pane.send(Input::Core(Event::Folders));
    wait_until("the good answer", || {
        pane.script.on.sidebar.times() > before
    });
    pane.tester.process_events();
    pane.script.on.sidebar.fail(FacadeError::Offline);
    pane.send(Input::Core(Event::Folders));
    pane.notices.wait_for(2);
}

#[gtk::test]
fn select_of_a_folder_when_the_core_fails_is_answered_with_inbox_and_a_toast() {
    let pane = open(Fixture::with_library());
    pane.loaded();

    pane.script.on.sidebar.fail(FacadeError::Offline);
    pane.send(Input::Select(View::Folder(FolderId(4242))));
    let said = pane.said_at_least(1);

    assert_eq!(
        said,
        ["view Inbox Inbox"],
        "the window never waits for ever"
    );
    pane.notices.wait_for(1);
}

// --- Menus and drops ----------------------------------------------------------

#[gtk::test]
fn the_menu_of_a_folder_says_which_folder_and_has_what_that_folder_has() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    pane.send(Input::Core(Event::Status(connected())));

    pane.long_press(sample::KEPT_HERE);

    let kept = pane.folder(sample::KEPT_HERE);
    assert_eq!(pane.said(), [format!("menu folder {}", kept.0)]);
    let popover = pane.popover().expect("the menu opened");
    assert!(popover.is_visible());
    let labels: Vec<String> = find_all_descendants_by_type::<gtk::Label>(&popover)
        .iter()
        .map(|label| label.text().to_string())
        .collect();
    for wanted in ["Only in Lectern", "Rename Folder…", "Delete Folder"] {
        assert!(
            labels.iter().any(|label| label == wanted),
            "{wanted} in {labels:?}"
        );
    }
    popover.popdown();
    wait_for_frames(&pane.window, 1);
    assert_eq!(pane.said(), Vec::<String>::new(), "closing says nothing");

    // The other folder, on Instapaper: no Rename, and another title.
    pane.long_press(sample::WORK);
    let work = pane.folder(sample::WORK);
    assert_eq!(pane.said(), [format!("menu folder {}", work.0)]);
    let popover = pane.popover().expect("the menu");
    let labels: Vec<String> = find_all_descendants_by_type::<gtk::Label>(&popover)
        .iter()
        .map(|label| label.text().to_string())
        .collect();
    assert!(
        labels.iter().any(|label| label == "On Instapaper"),
        "{labels:?}"
    );
    assert!(
        !labels.iter().any(|label| label == "Rename Folder…"),
        "{labels:?}"
    );
}

#[gtk::test]
fn the_menu_of_a_tag_says_which_tag_and_a_section_says_which_section() {
    let pane = open(Fixture::with_library());
    pane.loaded();

    pane.long_press(sample::ESSAYS);
    let essays = pane.script.on.sidebar.last_asked();
    assert!(essays.is_some());
    let said = pane.said();
    assert_eq!(said.len(), 1);
    assert!(said[0].starts_with("menu tag "), "{said:?}");
    let popover = pane.popover().expect("the menu");
    assert!(find_all_descendants_by_type::<gtk::Label>(&popover)
        .iter()
        .any(|label| label.text() == "Rename Tag…"));
    popover.popdown();
    wait_for_frames(&pane.window, 1);

    // Inbox has no menu to show, but the window is told, so that the actions
    // of the last folder do not stay aimed at it.
    pane.long_press("Inbox");
    assert_eq!(pane.said(), ["menu Inbox"]);
}

#[gtk::test]
fn an_article_dropped_on_inbox_the_archive_or_a_folder_is_handed_to_the_window() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    let drop_on = |title: &str, item: i64| -> bool {
        pane.sidebar().emit_by_name::<bool>(
            "drop",
            &[
                &pane.index_of(title),
                &glib::BoxedValue(item.to_value()),
                &gdk::DragAction::MOVE,
            ],
        )
    };

    assert!(drop_on("Archive", 42));
    assert!(drop_on("Inbox", 43));
    assert!(drop_on(sample::WORK, 44));
    let work = pane.folder(sample::WORK);
    assert_eq!(
        pane.said(),
        [
            "drop 42 on Archive".to_owned(),
            "drop 43 on Inbox".to_owned(),
            format!("drop 44 on Folder(FolderId({}))", work.0),
        ]
    );

    // Favorites and the tags are not places: they refuse, and say nothing.
    assert!(!drop_on("Favorites", 45));
    assert!(!drop_on(sample::ESSAYS, 46));
    assert_eq!(pane.said(), Vec::<String>::new());
    // The pointer says so too.
    let enter = |title: &str| -> gdk::DragAction {
        pane.sidebar()
            .emit_by_name::<gdk::DragAction>("drop-enter", &[&pane.index_of(title)])
    };
    assert_eq!(enter("Archive"), gdk::DragAction::MOVE);
    assert_eq!(enter("Favorites"), gdk::DragAction::empty());
}

#[gtk::test]
fn the_pointer_that_crosses_a_row_while_an_article_is_dragged_does_not_open_the_section() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    let sidebar = pane.sidebar();

    for at in 0..pane.rows().len() {
        let item = sidebar
            .item(u32::try_from(at).expect("an index"))
            .expect("a row");
        assert!(!item.is_drag_motion_activate(), "{:?}", item.title());
    }
}

// --- Areas and arrangements ---------------------------------------------------

#[gtk::test]
fn the_four_areas_are_the_four_keys_and_each_says_so_once() {
    let pane = open_undrawn(Fixture::with_library());
    pane.loaded();

    pane.send(Input::Action(Id::AreaDocuments));
    assert_eq!(pane.said(), ["area Documents"]);
    assert_eq!(
        pane.tester.model().stack.visible_child_name().as_deref(),
        Some("documents")
    );
    // The key of the area that is on screen says nothing.
    pane.send(Input::Action(Id::AreaDocuments));
    assert_eq!(pane.said(), Vec::<String>::new());

    // A frame between the keys: the sidebar maps and unmaps with the pages,
    // and Broadway goes down when it does so faster than it draws.
    for id in [Id::AreaBooks, Id::AreaDiscover, Id::AreaToRead] {
        pane.send(Input::Action(id));
        pane.tester.process_events();
    }
    assert_eq!(pane.said(), ["area Books", "area Discover", "area ToRead"]);
}

#[gtk::test]
fn the_window_changing_the_area_is_not_an_answer_and_a_click_on_the_switcher_is() {
    let pane = open_undrawn(Fixture::with_library());
    pane.loaded();

    pane.send(Input::Area(Area::Books));
    assert_eq!(pane.said(), Vec::<String>::new());
    assert_eq!(
        pane.tester.model().stack.visible_child_name().as_deref(),
        Some("books")
    );

    // The person presses a button of the switcher.
    pane.tester.model().stack.set_visible_child_name("to-read");
    pane.tester.process_events();
    assert_eq!(pane.said(), ["area ToRead"]);
}

#[gtk::test]
fn the_switcher_has_the_four_areas_with_their_keys_in_their_tooltips() {
    let pane = open_undrawn(Fixture::with_library());
    let buttons: Vec<gtk::ToggleButton> =
        find_all_descendants_by_type(&pane.tester.model().switcher);

    assert_eq!(buttons.len(), 4);
    let tips: Vec<String> = buttons
        .iter()
        .map(|button| button.tooltip_markup().expect("a tooltip").to_string())
        .collect();
    for (tip, wanted) in tips
        .iter()
        .zip(["Discover", "To Read", "My Documents", "Books"])
    {
        assert!(tip.starts_with(wanted), "{tip}");
    }
    assert!(
        tips[0].contains("Ctrl+1") && tips[3].contains("Ctrl+4"),
        "{tips:?}"
    );
    // The label of the button is the short name.
    // Each button has a label for each of its two shapes, one of them empty.
    let labels: Vec<String> = buttons
        .iter()
        .flat_map(find_all_descendants_by_type::<gtk::Label>)
        .map(|label| label.text().to_string())
        .filter(|text| !text.is_empty())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert_eq!(labels, ["Books", "Discover", "Documents", "To Read"]);
}

#[gtk::test]
fn a_narrow_window_makes_the_sidebar_a_page_and_moves_the_switcher_to_a_bar() {
    let pane = open_undrawn(Fixture::with_library());
    pane.loaded();
    let model_header = || pane.tester.model().header.title_widget();
    assert!(model_header().is_some_and(|widget| widget.is::<adw::ViewSwitcher>()));
    assert!(!pane.tester.model().bar.reveals());

    pane.send(Input::Layout(Layout::Pages));
    pane.tester.process_events();

    assert_eq!(pane.sidebar().mode(), adw::SidebarMode::Page);
    assert!(model_header().is_some_and(|widget| widget.is::<adw::WindowTitle>()));
    assert!(pane.tester.model().bar.reveals());
    assert_eq!(pane.tester.model().title.title(), "To Read");
    // The title follows the area.
    pane.send(Input::Area(Area::Documents));
    pane.tester.process_events();
    assert_eq!(pane.tester.model().title.title(), "My Documents");
    pane.send(Input::Area(Area::ToRead));
    // In page mode the row is activated by a tap, which says the section.
    pane.click("Archive");
    assert_eq!(pane.said(), ["view Archive Archive", "entered"]);

    pane.send(Input::Layout(Layout::Split));
    pane.tester.process_events();
    assert_eq!(pane.sidebar().mode(), adw::SidebarMode::Sidebar);
    assert!(model_header().is_some_and(|widget| widget.is::<adw::ViewSwitcher>()));
    assert!(!pane.tester.model().bar.reveals());
}

#[gtk::test]
fn the_pane_fits_its_296_and_scrolls_when_the_sidebar_is_taller_than_the_window() {
    let tags: Vec<_> = (1..=5).map(|id| tag(id, &format!("tag {id}"), 3)).collect();
    let folders: Vec<_> = (1..=30)
        .map(|id| folder(id, &format!("Folder {id}"), Residence::Instapaper, 1))
        .collect();
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, sidebar_data(folders, tags));
    });
    resize(&pane.window, 296, 400);
    pane.loaded();
    wait_for_frames(&pane.window, 2);

    assert_eq!(pane.tester.widget().width(), 296);
    assert!(
        find_descendant_by_type::<gtk::ScrolledWindow>(&pane.sidebar()).is_some(),
        "a sidebar that is taller than the pane scrolls"
    );
}

/// The colors of the buttons of the menu that is open, in order.
fn menu_colors(pane: &Pane) -> Vec<(String, gdk::RGBA)> {
    let popover = pane.popover().expect("the menu opened");
    crate::testing::widget_inspection::collect_all_descendants(&popover)
        .into_iter()
        .filter(|widget| widget.type_().name() == "GtkModelButton")
        .map(|widget| {
            let said = find_all_descendants_by_type::<gtk::Label>(&widget)
                .iter()
                .map(|label| label.text().to_string())
                .collect::<String>();
            (said, widget.color())
        })
        .collect()
}

/// The color that the style sheet calls destructive: that of a label with the
/// class `error`, which is the same variable.
fn destructive(pane: &Pane) -> gdk::RGBA {
    let probe = gtk::Label::new(Some("x"));
    probe.add_css_class("error");
    pane.window.set_child(Some(&probe));
    wait_for_frames(&pane.window, 2);
    probe.color()
}

#[gtk::test]
fn delete_folder_is_the_one_entry_of_the_menu_in_the_destructive_color_in_both_menus() {
    let pane = open(Fixture::with_library());
    pane.loaded();

    // The folder only in Lectern: Rename Folder… and, apart, Delete Folder.
    pane.long_press(sample::KEPT_HERE);
    wait_until("the menu", || {
        menu_colors(&pane)
            .iter()
            .any(|(name, _)| name == "Delete Folder")
    });
    let local = menu_colors(&pane);
    pane.popover().expect("it is open").popdown();
    wait_for_frames(&pane.window, 3);

    // The one on Instapaper: Delete Folder alone.
    pane.long_press(sample::WORK);
    wait_until("the other menu", || {
        let colors = menu_colors(&pane);
        colors.iter().any(|(name, _)| name == "Delete Folder")
            && colors.iter().all(|(name, _)| name != "Rename Folder…")
    });
    let instapaper = menu_colors(&pane);
    pane.popover().expect("it is open").popdown();
    wait_for_frames(&pane.window, 3);

    let red = destructive(&pane);
    let names = |menu: &[(String, gdk::RGBA)]| {
        menu.iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&local),
        ["Rename Folder…", "Move Up", "Move Down", "Delete Folder"]
    );
    assert_eq!(
        names(&instapaper),
        ["Move Up", "Move Down", "Delete Folder"]
    );
    assert_eq!(local[3].1, red, "Delete Folder is red");
    assert_ne!(local[0].1, red, "Rename Folder… is not");
    assert_ne!(local[1].1, red, "Move Up is not");
    assert_eq!(instapaper[2].1, red, "also in the folder on Instapaper");
}

#[gtk::test]
fn a_section_has_no_menu_to_show() {
    let pane = open(Fixture::with_library());
    pane.loaded();

    pane.long_press("Archive");
    wait_for_frames(&pane.window, 2);

    assert_eq!(pane.said(), ["menu Archive"]);
    assert!(
        pane.popover().is_none_or(|popover| !popover.is_visible()),
        "an empty popover would be a small white box"
    );
}

#[gtk::test]
fn the_arrows_choose_a_section_at_each_step_and_enter_is_what_enters_it() {
    use crate::testing::display::press;
    let pane = open(Fixture::with_library());
    pane.loaded();
    pane.row_widget("Inbox").grab_focus();
    pane.tester.process_events();

    // The arrows choose as they walk, and have not entered anything.
    press(gdk::Key::Down, gdk::ModifierType::empty());
    assert_eq!(pane.said(), ["view Liked Favorites"]);
    assert_eq!(pane.selected_title().as_deref(), Some("Favorites"));
    press(gdk::Key::Down, gdk::ModifierType::empty());
    assert_eq!(pane.said(), ["view Archive Archive"]);
    press(gdk::Key::Up, gdk::ModifierType::empty());
    assert_eq!(pane.said(), ["view Liked Favorites"]);

    press(gdk::Key::Return, gdk::ModifierType::empty());
    assert_eq!(pane.said(), ["entered"], "Enter on the chosen row");
}

#[gtk::test]
fn the_keyboard_reaches_show_all_tags_without_choosing_it() {
    use crate::testing::display::press;
    let tags: Vec<_> = (1..=9).map(|id| tag(id, &format!("t{id}"), 3)).collect();
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        let mut data = sidebar_data(vec![], tags[..5].to_vec());
        data.tags_total = 9;
        always(script, data);
    });
    pane.loaded();
    pane.click("t5");
    pane.row_widget("t5").grab_focus();
    pane.said();

    press(gdk::Key::Down, gdk::ModifierType::empty());
    assert_eq!(pane.said(), Vec::<String>::new());
    assert_eq!(pane.selected_title().as_deref(), Some("t5"));

    press(gdk::Key::Return, gdk::ModifierType::empty());
    assert_eq!(pane.said(), Vec::<String>::new());
    assert_eq!(pane.selected_title().as_deref(), Some("t5"));
}

#[gtk::test]
fn an_empty_folder_only_in_lectern_has_its_cloud_and_no_zero_beside_it() {
    let pane = launch(
        Fixture::new(),
        Area::ToRead,
        INBOX,
        |script| {
            always(
                script,
                sidebar_data(vec![folder(1, "Empty", Residence::Local, 0)], vec![]),
            );
        },
        false,
    );
    pane.loaded();
    pane.send(Input::Core(Event::Status(connected())));

    let item = pane.sidebar().item(pane.index_of("Empty")).expect("a row");
    let suffix = item.suffix().expect("the cloud");
    assert_eq!(pane.count_of("Empty"), "");
    assert!(find_descendant_by_type::<gtk::Image>(&suffix).is_some());
}

#[gtk::test]
fn the_name_of_a_folder_and_of_a_tag_changes_in_place_with_its_tooltip() {
    let first = |title: &'static str, tag_name: &'static str| {
        move |_: &(usize, Option<TagId>)| {
            Ok(sidebar_data(
                vec![
                    folder(1, title, Residence::Instapaper, 2),
                    folder(2, "Other", Residence::Instapaper, 1),
                ],
                vec![tag(1, tag_name, 2)],
            ))
        }
    };
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        script.on.sidebar.answer_with(first("Old name", "old-tag"));
    });
    pane.loaded();
    assert!(pane.titles().contains(&"Old name".to_owned()));

    pane.script
        .on
        .sidebar
        .answer_with(first("New name", "new-tag"));
    pane.send(Input::Core(Event::Reload));
    wait_until("the new names", || {
        pane.titles().contains(&"New name".to_owned())
    });

    assert!(pane.titles().contains(&"new-tag".to_owned()));
    let item = pane
        .sidebar()
        .item(pane.index_of("New name"))
        .expect("a row");
    assert_eq!(item.tooltip().as_deref(), Some("New name"));
}

#[gtk::test]
fn the_folders_section_has_a_button_to_make_a_folder() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(
            script,
            sidebar_data(vec![folder(1, "Work", Residence::Instapaper, 1)], vec![]),
        );
    });
    pane.loaded();

    let buttons = find_all_descendants_by_type::<gtk::Button>(&pane.sidebar());
    assert_eq!(buttons.len(), 1, "the plus of Folders, and no other");
    assert_eq!(
        buttons[0].tooltip_markup().as_deref().map(str::to_owned),
        Some(Id::NewFolder.tooltip_markup(false))
    );
    assert_eq!(buttons[0].action_name().as_deref(), Some("win.new-folder"));
}

/// What `AdwSidebar` does with a section that has no rows: it hides it, with
/// its title and its plus. The first folder is made from the catalog action
/// (the menu and the key), not from this header; the plan says so.
#[gtk::test]
fn a_section_with_no_rows_has_no_header_so_with_no_folder_there_is_no_plus() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, sidebar_data(vec![], vec![]));
    });
    pane.loaded();

    let plus = find_all_descendants_by_type::<gtk::Button>(&pane.sidebar());
    assert!(plus.iter().all(|button| !button.is_mapped()));
}

#[gtk::test]
fn a_selection_that_lands_on_the_section_on_screen_says_nothing() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    pane.said();

    pane.send(Input::Picked(Target::View(INBOX)));
    pane.tester.process_events();

    assert_eq!(pane.said(), Vec::<String>::new());
}

#[gtk::test]
fn each_event_that_changes_what_is_counted_makes_the_sidebar_read_again() {
    let pane = open(Fixture::with_library());
    pane.loaded();

    let events = [
        Event::Reload,
        Event::Folders,
        Event::Tags,
        Event::Articles(Articles::Changed {
            items: vec![ItemId(1)],
        }),
        Event::Articles(Articles::Removed {
            items: vec![ItemId(1)],
        }),
    ];
    for event in events {
        let before = pane.script.on.sidebar.times();
        pane.send(Input::Core(event.clone()));
        wait_until("the question", || pane.script.on.sidebar.times() > before);
        pane.tester.process_events();
    }
}

// --- The first folder -------------------------------------------------------

/// The action that the window owns: its count says how many times the row (or
/// the "+") fired it.
fn new_folder_action(pane: &Pane) -> std::rc::Rc<std::cell::Cell<u32>> {
    let fired = std::rc::Rc::new(std::cell::Cell::new(0));
    let action = gtk::gio::SimpleAction::new("new-folder", None);
    action.connect_activate({
        let fired = std::rc::Rc::clone(&fired);
        move |_, _| fired.set(fired.get() + 1)
    });
    let group = gtk::gio::SimpleActionGroup::new();
    group.add_action(&action);
    pane.window.insert_action_group("win", Some(&group));
    fired
}

fn with_no_folder() -> Pane {
    open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, sidebar_data(vec![], vec![tag(1, "t1", 2)]));
    })
}

#[gtk::test]
fn with_no_folder_the_section_keeps_its_title_and_has_one_row_to_make_one() {
    let pane = with_no_folder();
    pane.loaded();

    assert_eq!(
        pane.titles(),
        ["Inbox", "Favorites", "Archive", "New Folder…", "t1"]
    );
    let section = pane.sidebar().section(1).expect("the folders section");
    assert_eq!(section.title().as_deref(), Some("Folders"));
    // The row is the plus: the title has no other.
    assert!(find_all_descendants_by_type::<gtk::Button>(&pane.sidebar()).is_empty());
    let item = pane
        .sidebar()
        .item(pane.index_of("New Folder…"))
        .expect("the row");
    assert_eq!(
        item.tooltip().as_deref(),
        Some(Id::NewFolder.tooltip_markup(false).as_str())
    );
}

#[gtk::test]
fn a_click_on_the_row_that_makes_a_folder_fires_the_action_and_chooses_nothing() {
    let pane = with_no_folder();
    let fired = new_folder_action(&pane);
    pane.loaded();

    pane.click("New Folder…");

    assert_eq!(fired.get(), 1);
    assert_eq!(pane.said(), Vec::<String>::new());
    assert_eq!(pane.selected_title().as_deref(), Some("Inbox"));
    assert_eq!(pane.tester.model().view(), INBOX);
}

#[gtk::test]
fn the_arrows_reach_the_row_that_makes_a_folder_and_enter_fires_it_and_it_is_never_chosen() {
    use crate::testing::display::press;
    let pane = with_no_folder();
    let fired = new_folder_action(&pane);
    pane.loaded();
    pane.click("Archive");
    pane.said();
    pane.row_widget("Archive").grab_focus();
    pane.tester.process_events();

    press(gdk::Key::Down, gdk::ModifierType::empty());
    assert_eq!(fired.get(), 0, "reaching it is not pressing it");
    assert_eq!(pane.said(), Vec::<String>::new());
    assert_eq!(pane.selected_title().as_deref(), Some("Archive"));

    press(gdk::Key::Return, gdk::ModifierType::empty());
    assert_eq!(fired.get(), 1);
    assert_eq!(pane.said(), Vec::<String>::new());
    assert_eq!(pane.selected_title().as_deref(), Some("Archive"));
    assert_eq!(pane.tester.model().view(), View::Archive);
}

#[gtk::test]
fn the_first_folder_takes_the_place_of_the_row_and_the_plus_comes_back() {
    let pane = with_no_folder();
    pane.loaded();

    always(
        &pane.script,
        sidebar_data(
            vec![folder(1, "First", Residence::Local, 0)],
            vec![tag(1, "t1", 2)],
        ),
    );
    pane.send(Input::Core(Event::Folders));
    wait_until("the folder", || pane.titles().contains(&"First".to_owned()));

    assert!(!pane.titles().contains(&"New Folder…".to_owned()));
    assert_eq!(
        find_all_descendants_by_type::<gtk::Button>(&pane.sidebar()).len(),
        1
    );
}

// --- Choosing and entering --------------------------------------------------

#[gtk::test]
fn the_arrows_and_the_clicks_of_the_pane_are_told_apart_by_what_they_say() {
    // A click is a choice and an entry, and an arrow only a choice: the window
    // closes the pane over the list at the entry alone.
    let pane = open(Fixture::with_library());
    pane.loaded();

    pane.sidebar().set_selected(pane.index_of("Favorites"));
    pane.tester.process_events();
    assert_eq!(pane.said(), ["view Liked Favorites"]);

    pane.sidebar().set_selected(pane.index_of("Archive"));
    pane.tester.process_events();
    assert_eq!(pane.said(), ["view Archive Archive"]);

    pane.sidebar()
        .emit_by_name::<()>("activated", &[&pane.index_of("Archive")]);
    pane.tester.process_events();
    assert_eq!(pane.said(), ["entered"]);
}

// --- Answers that come after the person has gone on ------------------------

#[gtk::test]
fn a_tag_that_left_the_five_while_a_question_was_out_is_still_the_one_on_screen() {
    let mut all = sidebar_data(
        vec![],
        (1..=5).map(|id| tag(id, &format!("t{id}"), 3)).collect(),
    );
    all.tags_total = 9;
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, all.clone());
    });
    pane.loaded();
    let gate = pane.script.on.sidebar.hold();
    // The counts change: a question is out, about no tag.
    pane.send(Input::Core(Event::Tags));
    wait_until("the question", || gate.arrived() == 1);
    pane.click("t5");
    pane.said();

    // Its answer is the old one: t5 is out of the five, and was not asked for.
    let mut old = sidebar_data(
        vec![],
        [1, 2, 3, 4, 6]
            .iter()
            .map(|id| tag(*id, &format!("t{id}"), 3))
            .collect(),
    );
    old.tags_total = 9;
    gate.answer(old.clone());
    wait_until("the second question", || gate.arrived() == 2);
    assert_eq!(
        pane.script.on.sidebar.last_asked().map(|(_, open)| open),
        Some(Some(TagId(5))),
        "asked again, with the tag"
    );
    old.open_tag = Some(tag(5, "t5", 3));
    gate.answer(old);
    wait_until("the tag", || pane.titles().contains(&"t5".to_owned()));
    pane.tester.process_events();

    assert_eq!(pane.said(), Vec::<String>::new(), "it never went to Inbox");
    assert_eq!(pane.tester.model().view(), View::Tag(TagId(5)));
    assert_eq!(pane.selected_title().as_deref(), Some("t5"));
}

#[gtk::test]
fn a_select_that_waits_is_given_up_when_the_person_chooses_another_section() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, sidebar_data(vec![], vec![tag(1, "common", 3)]));
    });
    pane.loaded();
    let gate = pane.script.on.sidebar.hold();
    pane.send(Input::Select(View::Tag(TagId(30))));
    wait_until("the question", || gate.arrived() == 1);
    assert_eq!(pane.said(), Vec::<String>::new(), "it is not answered yet");

    pane.click("Archive");
    assert_eq!(
        pane.said(),
        ["gave up", "view Archive Archive", "entered"],
        "the one that waited first, and then the choice"
    );

    // The answer comes late and is nobody's: nothing more is said.
    let mut data = sidebar_data(vec![], vec![tag(1, "common", 3)]);
    data.open_tag = Some(tag(30, "obscure", 1));
    gate.open();
    always(&pane.script, data);
    pane.tester.process_events();
    crate::testing::display::run_for(std::time::Duration::from_millis(200));
    assert_eq!(pane.said(), Vec::<String>::new());
    assert_eq!(pane.tester.model().view(), View::Archive);
}

#[gtk::test]
fn a_select_that_waits_is_given_up_when_the_person_enters_the_section_on_screen() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, sidebar_data(vec![], vec![tag(1, "common", 3)]));
    });
    pane.loaded();
    let gate = pane.script.on.sidebar.hold();
    pane.send(Input::Select(View::Tag(TagId(30))));
    wait_until("the question", || gate.arrived() == 1);

    pane.click("Inbox");
    assert_eq!(pane.said(), ["gave up", "entered"], "the person stays here");

    let mut data = sidebar_data(vec![], vec![tag(1, "common", 3)]);
    data.open_tag = Some(tag(30, "obscure", 1));
    assert!(gate.answer(data), "the answer comes late");
    wait_until("the answer", || pane.tester.model().reads.out.is_none());
    assert_eq!(pane.said(), Vec::<String>::new(), "and takes nobody away");
    assert_eq!(pane.tester.model().view(), INBOX);
}

#[gtk::test]
fn select_of_one_of_the_three_sections_waits_for_no_question() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    let gate = pane.script.on.sidebar.hold();
    pane.send(Input::Core(Event::Tags));
    wait_until("the question", || gate.arrived() == 1);

    for (view, said) in [
        (View::Archive, "view Archive Archive"),
        (View::Liked, "view Liked Favorites"),
        (INBOX, "view Inbox Inbox"),
    ] {
        pane.send(Input::Select(view));
        assert_eq!(pane.said(), [said]);
    }
}

#[gtk::test]
fn a_select_of_a_folder_that_was_deleted_is_answered_once_and_with_inbox() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    let work = pane.folder(sample::WORK);
    let gate = pane.script.on.sidebar.hold();

    // The folder was deleted, and the core says so; the data here is old.
    pane.send(Input::Core(Event::Folders));
    wait_until("the question", || gate.arrived() == 1);
    pane.send(Input::Select(View::Folder(work)));
    assert_eq!(pane.said(), Vec::<String>::new(), "no answer from old data");

    // The question that was out is dropped for the one that `Select` made.
    wait_until("the second question", || gate.arrived() == 2);
    gate.answer(sidebar_data(vec![], vec![]));
    gate.answer(sidebar_data(vec![], vec![]));
    let said = pane.said_at_least(1);
    pane.tester.process_events();

    assert_eq!(said, ["view Inbox Inbox"]);
    assert_eq!(pane.said(), Vec::<String>::new(), "and not another");
}

// --- The pane stays where the person left it --------------------------------

fn rotating_tags(round: usize) -> Vec<TagCount> {
    let mut ids: Vec<i64> = (1..=5).collect();
    ids.rotate_left(round % 5);
    ids.iter()
        .map(|id| tag(*id, &format!("t{id}"), 9))
        .collect()
}

/// The library with `folders` folders, five tags of which the order is
/// `round`'s, and three hundred of them in all.
fn with_tags_in_order(folders: i64, round: usize) -> Sidebar {
    let folders: Vec<_> = (1..=folders)
        .map(|id| folder(id, &format!("Folder {id}"), Residence::Instapaper, 1))
        .collect();
    let mut data = sidebar_data(folders, rotating_tags(round));
    data.tags_total = 300;
    data
}

/// Ten new orders of the tags in a row, each waited for.
fn reorder_ten_times(pane: &Pane, folders: i64) {
    for round in 1..=10 {
        always(&pane.script, with_tags_in_order(folders, round));
        pane.send(Input::Core(Event::Tags));
        let first = format!("t{}", rotating_tags(round)[0].tag.id.0);
        let at = usize::try_from(folders).expect("small") + 3;
        wait_until("the new order", || pane.titles().get(at) == Some(&first));
    }
    wait_for_frames(&pane.window, 3);
}

// Broadway (`append_node_ops`, "reused_node->consumed") goes down now and then
// when a pane that scrolls is painted while its rows change, and a focused row
// does it every time. So these two proofs change the pane while its window is
// hidden: the scroll is proved with thirty folders, and the focus with a short
// pane. Neither is a thing that the display paints, but both are what the
// widgets hold (the adjustment, the focus of the window, the very rows).
#[gtk::test]
fn a_new_order_of_the_tags_ten_times_in_a_row_keeps_the_scroll() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, with_tags_in_order(30, 0));
    });
    resize(&pane.window, 296, 400);
    pane.loaded();
    wait_for_frames(&pane.window, 3);
    let scrolled: gtk::ScrolledWindow = find_descendant_by_type(&pane.sidebar()).expect("scroll");
    // Not painted from here on: see the note above.
    pane.window.set_visible(false);
    pane.tester.process_events();
    scrolled.vadjustment().set_value(400.0);
    let scroll = scrolled.vadjustment().value();
    assert!(scroll > 100.0, "there is a scroll to keep: {scroll}");

    reorder_ten_times(&pane, 30);

    assert_eq!(scrolled.vadjustment().value(), scroll, "the scroll stayed");
    assert_eq!(pane.said(), Vec::<String>::new());
}

#[gtk::test]
fn a_new_order_of_the_tags_ten_times_in_a_row_keeps_the_focus_and_every_row_and_section() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, with_tags_in_order(3, 0));
    });
    pane.loaded();
    pane.row_widget("Archive").grab_focus();
    pane.tester.process_events();
    // Not painted from here on: see the note above.
    pane.window.set_visible(false);
    pane.tester.process_events();
    let sections: Vec<_> = (0..3)
        .map(|at| pane.sidebar().section(at).expect("a section"))
        .collect();
    let rows = find_all_descendants_by_type::<gtk::ListBoxRow>(&pane.sidebar());

    reorder_ten_times(&pane, 3);

    let focus = gtk::prelude::GtkWindowExt::focus(&pane.window).expect("a focus");
    assert!(
        find_all_descendants_by_type::<gtk::Label>(&focus)
            .iter()
            .any(|label| label.text() == "Archive"),
        "the focus stayed on Archive"
    );
    for (at, section) in sections.iter().enumerate() {
        assert_eq!(
            pane.sidebar()
                .section(u32::try_from(at).expect("small"))
                .as_ref(),
            Some(section),
            "section {at} is the same object"
        );
    }
    // The three sections and the three folders: nothing of theirs was touched.
    // (`AdwSidebar` makes the rows of the tags again when their words change.)
    assert_eq!(
        find_all_descendants_by_type::<gtk::ListBoxRow>(&pane.sidebar())[..6],
        rows[..6],
        "no row outside the tags was made again"
    );
    assert_eq!(pane.said(), Vec::<String>::new());
}

#[gtk::test]
fn an_answer_that_changes_nothing_touches_nothing() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    let items: Vec<_> = (0..).map_while(|at| pane.sidebar().item(at)).collect();
    let rows = pane.rows();

    let before = pane.script.on.sidebar.times();
    pane.send(Input::Core(Event::Reload));
    wait_until("the question", || pane.script.on.sidebar.times() > before);
    pane.loaded();

    let after: Vec<_> = (0..).map_while(|at| pane.sidebar().item(at)).collect();
    assert_eq!(items, after, "the same items");
    assert_eq!(pane.rows(), rows);
}

// --- The first reading ------------------------------------------------------

#[gtk::test]
fn a_first_reading_that_fails_leaves_the_three_sections_with_no_counts() {
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        script.on.sidebar.fail(FacadeError::Offline);
    });
    pane.notices.wait_for(1);
    wait_until("the three sections", || pane.titles().len() == 3);

    assert_eq!(
        pane.rows(),
        [
            ("Inbox".to_owned(), String::new()),
            ("Favorites".to_owned(), String::new()),
            ("Archive".to_owned(), String::new())
        ]
    );
    assert_eq!(pane.selected_title().as_deref(), Some("Inbox"));
    // They can be chosen.
    pane.click("Archive");
    assert_eq!(pane.said(), ["view Archive Archive", "entered"]);

    // And the real ones come when the core can answer.
    always(&pane.script, sidebar_data(vec![], vec![]));
    pane.send(Input::Core(Event::Reload));
    pane.loaded();
    assert_eq!(pane.count_of("Inbox"), "7");
    assert_eq!(pane.selected_title().as_deref(), Some("Archive"));
}

// --- The account ------------------------------------------------------------

#[gtk::test]
fn a_reload_reads_the_account_again() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    assert!(!pane.tester.model().connected);

    *pane.script.status.lock().expect("a lock") = Some(connected());
    pane.send(Input::Core(Event::Reload));
    pane.loaded();

    assert!(pane.tester.model().connected);
    let item = pane
        .sidebar()
        .item(pane.index_of(sample::KEPT_HERE))
        .expect("a row");
    assert!(item.suffix().is_some_and(|suffix| {
        find_descendant_by_type::<gtk::Image>(&suffix)
            .is_some_and(|icon| icon.icon_name().as_deref() == Some("cloud-disabled-symbolic"))
    }));
}

// --- The bottom bar and the narrow title ------------------------------------

#[gtk::test]
fn the_bottom_bar_has_the_tooltips_of_the_switcher_and_an_area_touched_there_changes_the_title() {
    let pane = open_undrawn(Fixture::with_library());
    pane.loaded();
    pane.send(Input::Layout(Layout::Pages));
    let buttons =
        |root: &gtk::Widget| -> Vec<gtk::ToggleButton> { find_all_descendants_by_type(root) };
    let tips = |buttons: &[gtk::ToggleButton]| -> Vec<Option<String>> {
        buttons
            .iter()
            .map(|button| button.tooltip_markup().map(|tip| tip.to_string()))
            .collect()
    };
    let bar = buttons(pane.tester.model().bar.upcast_ref());
    let switcher = buttons(pane.tester.model().switcher.upcast_ref());
    assert_eq!(bar.len(), 4);
    assert_eq!(tips(&bar), tips(&switcher));
    let want: Vec<_> = Area::ALL
        .iter()
        .map(|area| Some(area_id(*area).tooltip_markup(false)))
        .collect();
    assert_eq!(tips(&bar), want);

    // Touching Documents in the bar: the area, and the title of the pane.
    bar[2].emit_by_name::<()>("clicked", &[]);
    pane.tester.process_events();

    assert_eq!(pane.said(), ["area Documents"]);
    assert_eq!(pane.tester.model().title.title(), "My Documents");
}

#[gtk::test]
fn the_row_of_show_all_tags_is_the_one_that_is_dimmed_also_after_the_tags_change() {
    let tags: Vec<_> = (1..=5).map(|id| tag(id, &format!("t{id}"), 3)).collect();
    let with = |tags: Vec<TagCount>| {
        let mut data = sidebar_data(vec![], tags);
        data.tags_total = 9;
        data
    };
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, with(tags.clone()));
    });
    pane.loaded();
    let dimmed = || -> Vec<String> {
        find_all_descendants_by_type::<gtk::ListBoxRow>(&pane.sidebar())
            .iter()
            .filter(|row| row.has_css_class("sections-more"))
            .flat_map(find_all_descendants_by_type::<gtk::Label>)
            .map(|label| label.text().to_string())
            .filter(|text| !text.is_empty())
            .collect()
    };
    wait_until("the dimmed row", || dimmed() == ["Show All Tags (9)"]);

    let mut other = tags;
    other.rotate_left(2);
    always(&pane.script, with(other));
    pane.send(Input::Core(Event::Tags));
    wait_until("the new order", || {
        pane.titles().get(4) == Some(&"t3".to_owned())
    });
    wait_until("still the one", || dimmed() == ["Show All Tags (9)"]);

    pane.send(Input::Layout(Layout::Pages));
    wait_until("also in a page", || dimmed() == ["Show All Tags (9)"]);
}

#[gtk::test]
fn a_tags_section_that_has_no_tag_left_goes_away_with_its_title() {
    let with =
        |tags: Vec<TagCount>| sidebar_data(vec![folder(1, "Work", Residence::Instapaper, 1)], tags);
    let pane = open_at(Fixture::new(), Area::ToRead, INBOX, |script| {
        always(script, with(vec![tag(1, "history", 2)]));
    });
    pane.loaded();
    pane.undrawn();
    assert_eq!(pane.sidebar().sections().n_items(), 3);

    always(&pane.script, with(vec![]));
    pane.send(Input::Core(Event::Tags));
    wait_until("the tags to go", || {
        pane.sidebar().sections().n_items() == 2
    });
    assert_eq!(pane.rows().len(), 4, "Inbox, Favorites, Archive and Work");
}

#[gtk::test]
fn the_sidebar_lets_its_selection_go_as_it_leaves_the_screen_and_has_it_back_at_once() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    assert_eq!(pane.selected_title().as_deref(), Some("Inbox"));

    pane.window.set_visible(false);
    assert_eq!(
        pane.selected_title(),
        None,
        "it leaves with nothing selected"
    );
    // Back before the main loop was idle: the selection comes with it.
    pane.window.set_visible(true);
    wait_until("the sidebar to come back", || pane.sidebar().is_mapped());
    assert_eq!(pane.selected_title().as_deref(), Some("Inbox"));

    pane.window.set_visible(false);
    wait_until("the selection, off the screen", || {
        pane.selected_title().as_deref() == Some("Inbox")
    });
    assert!(!pane.sidebar().is_mapped());

    // An answer while it is away: the row that is selected is still Inbox.
    always(
        &pane.script,
        sidebar_data(vec![folder(9, "Arrived", Residence::Instapaper, 1)], vec![]),
    );
    pane.send(Input::Core(Event::Folders));
    wait_until("the new row", || {
        pane.titles().contains(&"Arrived".to_owned())
    });
    pane.window.set_visible(true);
    wait_until("the sidebar to come back", || pane.sidebar().is_mapped());
    assert_eq!(pane.selected_title().as_deref(), Some("Inbox"));
    assert_eq!(
        pane.said(),
        Vec::<String>::new(),
        "and it says nothing of it"
    );
}

#[gtk::test]
fn an_activation_of_a_row_the_selection_did_not_reach_chooses_it_and_enters_it() {
    let pane = open(Fixture::with_library());
    pane.loaded();
    pane.undrawn();
    let _ = pane.said();

    pane.send(Input::Activated(Target::View(View::Archive)));
    assert_eq!(pane.said(), ["view Archive Archive", "entered"]);
}
