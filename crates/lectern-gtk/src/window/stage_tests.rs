// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The whole window on the library of the sample, with the real core, for the
//! tests of the keyboard and of the names (TAR-077, part C): a stage where
//! the person is at one of the three widths and the tests play the parts.
//!
//! Nothing here is a test.

use std::future::Future;

use gtk::gdk::{Key, ModifierType};
use lectern_core::facade::state::{Account, Status, Token};
use relm4::{adw, gtk};

use super::tests::{open_on, window_of};
use super::*;
use crate::contract::{FolderId, ItemId, TagId, View};
use crate::testing::display::{press, resize, settle_at_most, wait_for_frames, wait_until};
use crate::testing::fixture::{sample, Fixture};
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_all_descendants_by_type, find_descendant_by_type,
};
use crate::testing::ComponentTester;

pub(super) const NONE: ModifierType = ModifierType::empty();
pub(super) const CTRL: ModifierType = ModifierType::CONTROL_MASK;

/// The three widths of the design.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Width {
    Wide,
    Medium,
    Narrow,
}

impl Width {
    pub(super) const ALL: [Self; 3] = [Self::Wide, Self::Medium, Self::Narrow];

    pub(super) fn size(self) -> (i32, i32) {
        match self {
            Self::Wide => (1400, 900),
            Self::Medium => (1024, 768),
            Self::Narrow => (400, 800),
        }
    }
}

/// The window, open at one width, with the rows of Inbox on screen.
pub(super) struct Stage {
    pub(super) shell: ComponentTester<Window>,
    pub(super) window: adw::ApplicationWindow,
    /// The real core behind the door, to ask what a key did.
    pub(super) core: AppCore,
    /// Every article of the library: where it is, its id and its title.
    pub(super) articles: Vec<(View, ItemId, String)>,
    pub(super) plain: ItemId,
    pub(super) work_folder: FolderId,
    pub(super) garden: TagId,
    pub(super) unused: TagId,
}

/// Waits for an answer of the core away from the loop of the window.
pub(super) fn now<T>(answer: impl Future<Output = T>) -> T {
    relm4::tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime")
        .block_on(answer)
}

impl Stage {
    /// The same, with the sync in the state `status` says (an account, a
    /// token that stopped, no network).
    pub(super) fn with(width: Width, status: Option<Status>) -> Self {
        let fixture = Fixture::with_library();
        let plain = fixture.row(sample::PLAIN).item.id;
        let work_folder = fixture.folder(sample::WORK).id;
        let (garden, unused) = (
            fixture.tag(sample::GARDEN).id,
            fixture.tag(sample::UNUSED).id,
        );
        let kept_here = fixture.folder(sample::KEPT_HERE).id;
        let articles = fixture
            .rows()
            .into_iter()
            .map(|row| {
                let view = match (row.item.archived, row.folder.as_deref()) {
                    (true, _) => View::Archive,
                    (_, Some(title)) if title == sample::WORK => View::Folder(work_folder),
                    (_, Some(_)) => View::Folder(kept_here),
                    _ => View::Inbox,
                };
                (
                    view,
                    row.item.id,
                    row.item.title.clone().unwrap_or_default(),
                )
            })
            .collect();
        let real = fixture.core();
        let (core, script) = fixture.scripted();
        forward_to_the_real_core(&script, &real);
        *script.status.lock().expect("a lock") = status;
        let shell = open_on(core, fixture);
        let window = window_of(&shell);
        let (w, h) = width.size();
        resize(&window, w, h);
        let stage = Self {
            shell,
            window,
            core: real,
            articles,
            plain,
            work_folder,
            garden,
            unused,
        };
        stage.wait("the rows of Inbox", |it| it.titles().len() > 2);
        stage.shell.model().list.emit(list::Input::Focus);
        stage.rest();
        stage
    }

    pub(super) fn wait(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        wait_until(what, || {
            self.shell.process_events();
            condition(self)
        });
    }

    /// Lets what was just done play out.
    pub(super) fn rest(&self) {
        self.shell.process_events();
        wait_for_frames(&self.window, 2);
        self.shell.process_events();
        // A spinner keeps the loop awake: what is wanted is only that what
        // was done has played out.
        settle_at_most(std::time::Duration::from_secs(1));
    }

    pub(super) fn list(&self) -> adw::ToolbarView {
        self.shell.model().list.widget().clone()
    }

    pub(super) fn reader(&self) -> adw::ToolbarView {
        self.shell.model().reader.widget().clone()
    }

    /// The titles of the rows on screen.
    pub(super) fn titles(&self) -> Vec<String> {
        find_all_descendants_by_css_class(&self.list(), "list-title")
            .into_iter()
            .filter(WidgetExt::is_mapped)
            .filter_map(|title| title.downcast::<gtk::Label>().ok())
            .map(|title| title.label().to_string())
            .collect()
    }

    /// The article that the window says is open.
    pub(super) fn open(&self) -> Option<ItemId> {
        self.shell.model().item.map(|item| item.id)
    }

    /// Opens an article of the list, and waits until the page holds it.
    pub(super) fn open_article(&self, item: ItemId) {
        self.shell.model().list.emit(list::Input::Select(item));
        self.wait("the article on the page", |it| {
            it.open() == Some(item) && it.shell.model().reader.model().shown() == Some(item)
        });
        self.rest();
        if self.shell.model().layout == Layout::Pages {
            self.shell.send_input(Msg::ShowPage(Page::Reader));
            self.rest();
        }
    }

    /// The button of the header with this icon, wherever it is in the
    /// window (the buttons of the article are in the bar at the bottom when
    /// the window is narrow).
    pub(super) fn menu_button(&self, icon: &str) -> gtk::MenuButton {
        find_all_descendants_by_type::<gtk::MenuButton>(&self.window)
            .into_iter()
            .find(|button| button.icon_name().as_deref() == Some(icon) && button.is_mapped())
            .unwrap_or_else(|| panic!("a menu button with {icon} on screen"))
    }

    /// The entry of the search, when it is built.
    pub(super) fn search_entry(&self) -> gtk::SearchEntry {
        find_descendant_by_type(&self.list()).expect("the search entry")
    }

    /// Whether the search bar of the list is open.
    pub(super) fn search_is_open(&self) -> bool {
        find_descendant_by_type::<gtk::SearchBar>(&self.list())
            .is_some_and(|bar| bar.is_search_mode())
    }

    /// Where the keyboard is.
    pub(super) fn focus(&self) -> Option<gtk::Widget> {
        GtkWindowExt::focus(&self.window)
    }

    /// Types a key and lets it play out.
    pub(super) fn key(&self, key: Key, state: ModifierType) {
        press(key, state);
        self.shell.process_events();
    }
}

/// A connected account whose token works.
pub(super) fn connected() -> Status {
    Status {
        account: Account::Connected {
            username: None,
            sync: true,
            last_sync: None,
            token: Token::Working,
        },
        ..Status::nothing()
    }
}

/// A connected account with no network.
pub(super) fn offline() -> Status {
    Status {
        network: lectern_core::facade::state::Network::Offline,
        waiting: 2,
        problem: Some(lectern_core::facade::state::Problem::Offline),
        ..connected()
    }
}

/// The script serves the lists of the library and keeps an Undo of its own:
/// here they are the real core's, so that a key does what it does.
fn forward_to_the_real_core(script: &crate::testing::scripted::Script, core: &AppCore) {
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
