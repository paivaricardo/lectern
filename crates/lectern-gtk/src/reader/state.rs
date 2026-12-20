// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the modules of the reader know of the article that is open (TAR-090).
//!
//! The column lends its widgets once, when it is built, and the [`super::Reader`]
//! never talks to the modules again. This is how they hear of what changes
//! after that: one small state, shared by `Rc`, which the column and the window
//! lend to every module (`Column::state`, `Frame::state`). The reader keeps the
//! article and the layout up to date; a module sets what is its own (the
//! selection bar the selection, the find bar whether it is open, the progress
//! line the words of the place) and subscribes to what it needs of the others.
//! None of them edits `reader/mod.rs` for it.
//!
//! - The article that is open, or none, and the window's [`Layout`]: the reader's.
//! - The selection, as the page said it: the selection bar's.
//! - The words of the place ("Page 2 of 6"): the progress line's. While there
//!   are some, the reader shows them under the title in place of its own words.
//! - Whether the layout is paged, whether the find bar is open and whether Zen
//!   mode is on: what [`crate::actions::reader::Needs`] asks of the moment.
//!
//! The page itself is not here. The slot for the component that draws it,
//! `ReaderView`, is added to this state by TAR-100 and filled by TAR-101. The
//! tasks that only use it come after the slot: TAR-103 works beside TAR-101, and
//! TAR-104 and TAR-107 after it. No type stands in for it until then.
//!
//! # Notices
//!
//! A subscriber is called with the state, after a change, in the order in which
//! they subscribed, and may change the state in its own notice: no borrow is
//! held while it runs. A change made from inside a notice is not told in the
//! middle of the round. The round goes on, and then one more starts for what
//! changed, with every subscriber seeing the latest state, until nothing
//! changes. A subscriber that always changes something never ends the rounds:
//! it must change what it hears of only when that differs.
//!
//! The state belongs to the thread of the interface, and lives as long as the
//! reader: there is no way to unsubscribe. So a subscriber holds its widgets by
//! a weak reference: a button that keeps the state and is kept by a subscriber
//! is a cycle that is never let go.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::actions::reader::{Article, Moment};
use crate::contract::{Layout, OpenItem};
use crate::selection::SelectionState;
use crate::webview::view::ViewHandle;

/// What is known, all of it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a fact of its own that the screens subscribe to, not a state machine"
)]
pub struct Data {
    /// The article that is open, `None` when nothing is.
    pub article: Option<OpenItem>,
    /// How the window arranges its panes.
    pub layout: Layout,
    /// The text that is selected, as the page said it.
    pub selection: Option<SelectionState>,
    /// The words of the place, shown under the title.
    pub place: Option<String>,
    /// The reading layout is Paged or Two Columns.
    pub paged: bool,
    /// The find bar is open.
    pub find_open: bool,
    /// Zen mode is on.
    pub zen: bool,
    /// The reader's view is built and in the state: whoever needs the page
    /// can read it with [`State::view`].
    pub has_view: bool,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            article: None,
            layout: Layout::Split,
            selection: None,
            place: None,
            paged: false,
            find_open: false,
            zen: false,
            has_view: false,
        }
    }
}

type Subscriber = Rc<dyn Fn(&State)>;

/// The state, and who wants to hear of it.
#[derive(Default)]
pub struct State {
    data: RefCell<Data>,
    /// The view of the article: what the screens use to talk to the page. It is
    /// not in [`Data`], which is plain values that are compared; `has_view` is.
    view: RefCell<Option<ViewHandle>>,
    subscribers: RefCell<Vec<Subscriber>>,
    /// A round of notices is running.
    telling: Cell<bool>,
    /// Something changed while the round ran.
    changed: Cell<bool>,
}

impl State {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    /// What is known now.
    pub fn data(&self) -> Data {
        self.data.borrow().clone()
    }

    /// The view of the article, when the reader has made it: TAR-101 puts it
    /// here, and the screens of TAR-103, 104 and 107 only use it.
    pub fn view(&self) -> Option<ViewHandle> {
        self.view.borrow().clone()
    }

    /// The reader's: the view of the article is made, or gone.
    pub fn set_view(&self, view: Option<ViewHandle>) {
        let has_view = view.is_some();
        *self.view.borrow_mut() = view;
        self.change(|data| data.has_view = has_view);
    }

    /// What [`crate::actions::reader::Needs`] asks of.
    pub fn moment(&self) -> Moment {
        let data = self.data.borrow();
        Moment {
            article: data.article.map(|_| Article {
                paged: data.paged,
                selection: data.selection.is_some(),
                find_open: data.find_open,
            }),
            zen: data.zen,
        }
    }

    /// Calls `subscriber` with the state after every change, for as long as
    /// the state lives. It is not called for what the state was when it
    /// subscribed: it reads that with [`Self::data`].
    pub fn subscribe(&self, subscriber: impl Fn(&State) + 'static) {
        self.subscribers.borrow_mut().push(Rc::new(subscriber));
    }

    /// The reader's: the article that is open. Another article, or none,
    /// takes the selection and the words of the place of the one before.
    pub fn set_article(&self, article: Option<OpenItem>) {
        self.change(|data| {
            if data.article.map(|open| open.id) != article.map(|open| open.id) {
                data.selection = None;
                data.place = None;
            }
            data.article = article;
        });
    }

    /// The reader's: how the window arranges its panes.
    pub fn set_layout(&self, layout: Layout) {
        self.change(|data| data.layout = layout);
    }

    /// The selection bar's: the text that is selected, `None` when none is.
    pub fn set_selection(&self, selection: Option<SelectionState>) {
        self.change(|data| data.selection = selection);
    }

    /// The progress line's: the words of the place, `None` to give the title's
    /// line back to the reader.
    pub fn set_place(&self, place: Option<String>) {
        self.change(|data| data.place = place);
    }

    /// The reading settings': the layout is Paged or Two Columns.
    pub fn set_paged(&self, paged: bool) {
        self.change(|data| data.paged = paged);
    }

    /// The find bar's: whether it is open.
    pub fn set_find_open(&self, open: bool) {
        self.change(|data| data.find_open = open);
    }

    /// Zen mode's: whether it is on.
    pub fn set_zen(&self, zen: bool) {
        self.change(|data| data.zen = zen);
    }

    /// Applies `edit`, and tells the subscribers if it changed anything.
    fn change(&self, edit: impl FnOnce(&mut Data)) {
        {
            let mut data = self.data.borrow_mut();
            let before = data.clone();
            edit(&mut data);
            if *data == before {
                return;
            }
        }
        self.changed.set(true);
        if self.telling.replace(true) {
            // Told in the round that is running, after its last notice.
            return;
        }
        while self.changed.replace(false) {
            // A copy, so that a notice that subscribes does not borrow.
            let subscribers: Vec<Subscriber> = self.subscribers.borrow().clone();
            for subscriber in subscribers {
                subscriber(self);
            }
        }
        self.telling.set(false);
    }
}

#[cfg(test)]
mod tests {
    use lectern_core::library::types::ItemId;
    use relm4::gtk;
    use relm4::gtk::gdk;

    use super::*;

    fn open(id: i64) -> OpenItem {
        OpenItem {
            id: ItemId(id),
            archived: false,
            liked: false,
        }
    }

    fn selected(text: &str) -> SelectionState {
        SelectionState {
            text: text.to_owned(),
            rect: gdk::Rectangle::new(1, 2, 3, 4),
            language: None,
        }
    }

    /// A subscriber that writes what it heard in a list.
    fn heard(state: &State) -> Rc<RefCell<Vec<Data>>> {
        let list = Rc::new(RefCell::new(Vec::new()));
        let writer = Rc::clone(&list);
        state.subscribe(move |state| writer.borrow_mut().push(state.data()));
        list
    }

    #[gtk::test]
    fn the_view_has_its_place_and_a_subscriber_hears_that_it_came() {
        let state = State::new();
        let list = heard(&state);
        assert!(state.view().is_none());
        state.set_view(Some(ViewHandle::detached()));
        assert!(state.view().is_some());
        assert!(state.data().has_view);
        // The same article state, after it: the view is not lost to an article.
        state.set_article(Some(open(1)));
        assert!(state.view().is_some());
        state.set_view(None);
        assert!(state.view().is_none());
        let list = list.borrow();
        assert_eq!(
            list.iter().map(|data| data.has_view).collect::<Vec<_>>(),
            [true, true, false]
        );
    }

    #[test]
    fn a_subscriber_hears_each_change_and_not_what_did_not_change() {
        let state = State::new();
        let list = heard(&state);
        state.set_article(Some(open(1)));
        state.set_article(Some(open(1)));
        state.set_layout(Layout::Split);
        state.set_place(Some("Page 2 of 6".to_owned()));
        state.set_zen(true);
        let list = list.borrow();
        assert_eq!(list.len(), 3, "the repeats say nothing");
        assert_eq!(list[0].article, Some(open(1)));
        assert_eq!(list[1].place.as_deref(), Some("Page 2 of 6"));
        assert!(list[2].zen);
    }

    #[test]
    fn another_article_takes_the_selection_and_the_place_of_the_one_before() {
        let state = State::new();
        state.set_article(Some(open(1)));
        state.set_selection(Some(selected("words")));
        state.set_place(Some("Page 2 of 6".to_owned()));
        // The same article, its row refreshed (favorited): all stays.
        state.set_article(Some(OpenItem {
            liked: true,
            ..open(1)
        }));
        assert!(state.data().selection.is_some() && state.data().place.is_some());
        state.set_article(Some(open(2)));
        assert!(state.data().selection.is_none() && state.data().place.is_none());
        state.set_selection(Some(selected("more")));
        state.set_article(None);
        assert!(state.data().selection.is_none());
    }

    #[test]
    fn a_subscriber_that_changes_the_state_in_its_own_notice_does_not_panic() {
        let state = State::new();
        // The first one answers a selection by taking the place's words from it
        // (a borrow of the state's data, held, would panic here), and reads
        // the state while it does.
        state.subscribe(|state| {
            let data = state.data();
            if let Some(selection) = data.selection {
                state.set_place(Some(selection.text));
            }
        });
        let list = heard(&state);
        state.set_article(Some(open(1)));
        state.set_selection(Some(selected("words")));
        let list = list.borrow();
        // The last one heard the latest state, once for each round.
        assert_eq!(
            list.last().and_then(|data| data.place.clone()).as_deref(),
            Some("words")
        );
        assert_eq!(state.data().place.as_deref(), Some("words"));
        assert!(list.len() <= 3, "a round for each change: {}", list.len());
    }

    #[test]
    fn a_change_from_inside_a_notice_is_told_after_the_round_and_a_notice_may_subscribe() {
        let state = State::new();
        let order = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&order);
        state.subscribe(move |state| {
            log.borrow_mut()
                .push(format!("first sees zen {}", state.data().zen));
            if !state.data().zen {
                state.set_zen(true);
            }
        });
        let log = Rc::clone(&order);
        let late = Rc::new(Cell::new(false));
        let was_late = Rc::clone(&late);
        state.subscribe(move |state| {
            log.borrow_mut()
                .push(format!("second sees zen {}", state.data().zen));
            // Subscribing while the subscribers are being called.
            if !was_late.replace(true) {
                state.subscribe(|_| {});
            }
        });
        state.set_find_open(true);
        // The second one never saw the state before the first one changed it
        // and was told of it: it hears the latest, and the round starts again.
        assert_eq!(
            *order.borrow(),
            [
                "first sees zen false",
                "second sees zen true",
                "first sees zen true",
                "second sees zen true",
            ]
        );
        assert_eq!(state.subscribers.borrow().len(), 3);
    }

    #[test]
    fn the_moment_follows_the_article_and_what_the_modules_set() {
        let state = State::new();
        state.set_selection(Some(selected("words")));
        state.set_paged(true);
        assert_eq!(state.moment().article, None, "nothing is open");
        state.set_article(Some(open(1)));
        // Opening the article cleared the selection that was of no article.
        assert_eq!(
            state.moment(),
            Moment {
                article: Some(Article {
                    paged: true,
                    selection: false,
                    find_open: false
                }),
                zen: false
            }
        );
        state.set_selection(Some(selected("words")));
        state.set_find_open(true);
        state.set_zen(true);
        let moment = state.moment();
        assert!(moment.zen);
        let article = moment.article.expect("an article");
        assert!(article.selection && article.find_open && article.paged);
    }
}
