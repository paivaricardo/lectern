// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The names of the reader's actions (TAR-090), as constants, and what each
//! one asks of the moment to be on.
//!
//! This is the contract of the reader's screens, as [`super::catalog`] is the
//! contract of the others: Reading Settings, Find in Article, Next Match,
//! Previous Match, Look Up, Search the Web, Copy Quote, Fullscreen, Zen Mode,
//! the page keys, the text size and Caret Browsing have each a name, a label as
//! the spec writes it, their keys and the [`Needs`] that make them active. The
//! task of each screen connects its action to its button and writes its body,
//! installing the action with [`install`]. TAR-104 owns this file after
//! TAR-090: the rows of its table are the other tasks' to ask for, and a change
//! to one goes through it.
//!
//! **Nothing here is installed, listed or shown by itself.** The catalog's
//! table is what the window installs, what the shortcuts window lists and what
//! the menus build from, and these actions are not in it: a key whose action
//! has no body yet is not on screen, nor does it answer. A task that gives an
//! action its body installs it with [`install`], and asks the manager to move
//! it into the catalog (with its section of the shortcuts window) when it has a
//! button or a menu item to show.
//!
//! The labels are `gettext` calls, as the catalog's are. This file goes into
//! `po/POTFILES.in`, which the manager regenerates at the merge.

use std::rc::Rc;

use gettextrs::gettext;
use relm4::gtk::{self, gio, prelude::*};

use super::catalog::Owner;
use crate::reader::state::State;

/// A reader action, in the order of [`ALL`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Id {
    NextPage,
    PreviousPage,
    NextScreen,
    PreviousScreen,
    Top,
    Bottom,
    FindInArticle,
    NextMatch,
    PreviousMatch,
    ReadingSettings,
    LargerText,
    SmallerText,
    ResetTextSize,
    CaretBrowsing,
    Fullscreen,
    Zen,
    LookUp,
    SearchTheWeb,
    CopyQuote,
}

/// What must be so for an action to be active. Every one of them needs an
/// article open: with none, no action is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    /// An article is open.
    Article,
    /// An article is open and Zen mode is not on: the keys that need the bars
    /// (R opens the settings from a button of the header, which Zen has not).
    Bars,
    /// An article is open, in Paged or Two Columns: where the arrows turn pages.
    PagedArticle,
    /// An article is open and some of its text is selected.
    Selection,
    /// An article is open and the find bar is open.
    FindBar,
}

/// The moment, as the reader knows it: what [`Needs`] is asked of.
/// [`State::moment`] gives it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moment {
    /// The article on the page, `None` when nothing is open.
    pub article: Option<Article>,
    /// Zen mode is on.
    pub zen: bool,
}

/// What is so of the article that is open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Article {
    /// The layout is Paged or Two Columns.
    pub paged: bool,
    /// Some text is selected.
    pub selection: bool,
    /// The find bar is open.
    pub find_open: bool,
}

impl Needs {
    /// Whether the moment gives what is needed.
    pub fn met(self, moment: &Moment) -> bool {
        moment.article.is_some_and(|article| match self {
            Self::Article => true,
            Self::Bars => !moment.zen,
            Self::PagedArticle => article.paged,
            Self::Selection => article.selection,
            Self::FindBar => article.find_open,
        })
    }
}

/// One action.
#[derive(Debug, Clone, Copy)]
pub struct Def {
    pub id: Id,
    /// The name in the window's group, as `gio` has it: `find-in-article` in
    /// `win.find-in-article`.
    pub name: &'static str,
    /// The name as `preferences.md`, "Keyboard shortcuts", writes it, in header
    /// capitalization, translated.
    pub label: fn() -> String,
    /// The accelerators, in GTK's syntax; none when the action has no key. A
    /// key of the page (arrows, Space, letters) acts only with the focus in the
    /// page (`reader.md`, "Keyboard shortcuts"): the screen that owns it
    /// delivers it so.
    pub keys: &'static [&'static str],
    pub needs: Needs,
    /// The screen that answers it.
    pub owner: Owner,
}

/// Every action, in the order of the shortcuts table and of [`Id`].
pub const ALL: &[Def] = &[
    def(
        Id::NextPage,
        "next-page",
        || gettext("Next Page"),
        &["Right"],
        Needs::PagedArticle,
    ),
    def(
        Id::PreviousPage,
        "previous-page",
        || gettext("Previous Page"),
        &["Left"],
        Needs::PagedArticle,
    ),
    def(
        Id::NextScreen,
        "next-screen",
        || gettext("Next Screen or Page"),
        &["space", "Page_Down"],
        Needs::Article,
    ),
    def(
        Id::PreviousScreen,
        "previous-screen",
        || gettext("Previous Screen or Page"),
        &["<Shift>space", "Page_Up"],
        Needs::Article,
    ),
    def(
        Id::Top,
        "top",
        || gettext("Start of the Article"),
        &["Home"],
        Needs::Article,
    ),
    def(
        Id::Bottom,
        "bottom",
        || gettext("End of the Article"),
        &["End"],
        Needs::Article,
    ),
    def(
        Id::FindInArticle,
        "find-in-article",
        || gettext("Find in Article"),
        &["<Control>f"],
        Needs::Article,
    ),
    def(
        Id::NextMatch,
        "next-match",
        || gettext("Next Match"),
        &["<Control>g"],
        Needs::FindBar,
    ),
    def(
        Id::PreviousMatch,
        "previous-match",
        || gettext("Previous Match"),
        &["<Shift><Control>g"],
        Needs::FindBar,
    ),
    def(
        Id::ReadingSettings,
        "reading-settings",
        || gettext("Reading Settings"),
        &["r"],
        Needs::Bars,
    ),
    def(
        Id::LargerText,
        "larger-text",
        || gettext("Larger Text"),
        &["<Control>equal"],
        Needs::Article,
    ),
    def(
        Id::SmallerText,
        "smaller-text",
        || gettext("Smaller Text"),
        &["<Control>minus"],
        Needs::Article,
    ),
    def(
        Id::ResetTextSize,
        "reset-text-size",
        || gettext("Reset Text Size"),
        &["<Control>0"],
        Needs::Article,
    ),
    def(
        Id::CaretBrowsing,
        "caret-browsing",
        || gettext("Caret Browsing"),
        &["F7"],
        Needs::Article,
    ),
    def(
        Id::Fullscreen,
        "fullscreen",
        || gettext("Fullscreen"),
        &["F11"],
        Needs::Article,
    ),
    def(
        Id::Zen,
        "zen",
        || gettext("Zen Mode"),
        &["z"],
        Needs::Article,
    ),
    def(
        Id::LookUp,
        "look-up",
        || gettext("Look Up"),
        &["d"],
        Needs::Selection,
    ),
    def(
        Id::SearchTheWeb,
        "search-the-web",
        || gettext("Search the Web"),
        &[],
        Needs::Selection,
    ),
    def(
        Id::CopyQuote,
        "copy-quote",
        || gettext("Copy Quote"),
        &["<Shift><Control>c"],
        Needs::Selection,
    ),
];

const fn def(
    id: Id,
    name: &'static str,
    label: fn() -> String,
    keys: &'static [&'static str],
    needs: Needs,
) -> Def {
    Def {
        id,
        name,
        label,
        keys,
        needs,
        owner: Owner::Reader,
    }
}

/// A key that a reader action shares with an action of the catalog, because the
/// focus decides which one answers (`preferences.md`, "The same key twice").
#[derive(Debug, Clone, Copy)]
pub struct Shared {
    /// The accelerator.
    pub accel: &'static str,
    /// The names of the actions that may hold it, the catalog's and the
    /// reader's: any other that takes it is a collision.
    pub who: &'static [&'static str],
    pub reason: &'static str,
}

/// The keys that are shared on purpose.
pub const SHARED_WITH_CATALOG: &[Shared] = &[Shared {
    accel: "<Control>f",
    who: &["search", "find-in-article"],
    reason: "Search in the list and Find in Article: the focus decides (reader.md, question 1)",
}];

impl Id {
    /// The definition of this action.
    pub fn def(self) -> &'static Def {
        // The enum and the table are in the same order, and a test says so.
        &ALL[self as usize]
    }

    /// The name as buttons and menu items take it: `win.find-in-article`.
    pub fn detailed_name(self) -> String {
        format!("win.{}", self.def().name)
    }

    /// The label, translated.
    pub fn label(self) -> String {
        (self.def().label)()
    }

    /// Whether the action is active at this moment.
    pub fn active(self, moment: &Moment) -> bool {
        self.def().needs.met(moment)
    }
}

/// Installs the action `id` in the window that `widget` is in, or will be in,
/// and keeps it enabled while [`Id::active`] says so of the `state`.
///
/// An `attach` runs when the column is built, and the column is not in a window
/// yet: a `win` group on the pane would not be found from the window either.
/// So the action is added to the window when `widget` gets its root, as
/// `status` finds the window for Sync Now, and again if the widget changes
/// window. `on_activate` runs when a button, a menu item or a key fires it.
///
/// It installs the action and nothing else: no key (how a key reaches it is
/// the screen's, see [`Def::keys`]), no button, no row in the shortcuts window.
pub fn install(
    widget: &impl IsA<gtk::Widget>,
    state: &Rc<State>,
    id: Id,
    on_activate: impl Fn() + 'static,
) {
    let action = gio::SimpleAction::new(id.def().name, None);
    action.set_enabled(id.active(&state.moment()));
    action.connect_activate(move |_, _| on_activate());
    // The state does not keep the action alive: the window does.
    let weak = action.downgrade();
    state.subscribe(move |state| {
        if let Some(action) = weak.upgrade() {
            action.set_enabled(id.active(&state.moment()));
        }
    });

    let add = Rc::new(move |widget: &gtk::Widget| {
        let map = widget
            .root()
            .and_then(|root| root.dynamic_cast::<gio::ActionMap>().ok());
        if let Some(map) = map {
            // The same action once, if the widget is rooted again.
            if map.lookup_action(id.def().name).is_none() {
                map.add_action(&action);
            }
        }
    });
    let widget = widget.upcast_ref::<gtk::Widget>();
    add(widget);
    widget.connect_root_notify(move |widget| add(widget));
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::super::catalog;
    use super::*;
    use crate::contract::OpenItem;
    use crate::testing::display::start_application;
    use lectern_core::library::types::ItemId;

    /// An accelerator as one canonical string, so that `<Shift><Control>g` and
    /// `<Control><Shift>g` are one key. A key that GTK cannot read is itself.
    fn canonical(accel: &str) -> String {
        gtk::accelerator_parse(accel).map_or_else(
            || accel.to_owned(),
            |(key, modifiers)| gtk::accelerator_name(key, modifiers).to_string(),
        )
    }

    /// The keys that more than one of the entries use, each line saying who has
    /// it first and who has it again. A key in `shared` may be used by the
    /// actions that it names and by no other.
    fn collisions(entries: &[(String, Vec<String>)], shared: &[Shared]) -> Vec<String> {
        let mut seen: Vec<(String, &str)> = Vec::new();
        let mut found = Vec::new();
        for (who, keys) in entries {
            for key in keys.iter().map(|key| canonical(key)) {
                if let Some(shared) = shared.iter().find(|shared| canonical(shared.accel) == key) {
                    if !shared.who.contains(&who.as_str()) {
                        found.push(format!("{key}: {who} is not one of {:?}", shared.who));
                    }
                } else if let Some((_, first)) = seen.iter().find(|(seen, _)| *seen == key) {
                    found.push(format!("{key}: {first} and {who}"));
                } else {
                    seen.push((key, who));
                }
            }
        }
        found
    }

    /// Every key of the catalog, the reader's last, as the collision checker
    /// takes them.
    fn every_key() -> Vec<(String, Vec<String>)> {
        let owned = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect();
        let mut entries: Vec<(String, Vec<String>)> = catalog::ALL
            .iter()
            .map(|def| (def.name.to_owned(), owned(def.id.accels())))
            .collect();
        entries.extend(
            catalog::NATIVE_KEYS
                .iter()
                .map(|native| ((native.label)(), owned(native.keys))),
        );
        entries.extend(ALL.iter().map(|def| (def.name.to_owned(), owned(def.keys))));
        entries
    }

    #[gtk::test]
    fn no_key_of_the_reader_is_a_key_of_the_catalog_or_of_another_reader_action() {
        assert_eq!(
            collisions(&every_key(), SHARED_WITH_CATALOG),
            Vec::<String>::new()
        );
    }

    #[gtk::test]
    fn the_checker_finds_a_collision_with_the_catalog_and_one_between_the_readers() {
        // `a` is Archive's, and a spelling of Ctrl+Shift+G that the table does
        // not use is the Previous Match's.
        let mut entries = every_key();
        entries.push(("a-new-action".to_owned(), vec!["a".to_owned()]));
        entries.push((
            "another-new-action".to_owned(),
            vec!["<Control><Shift>g".to_owned()],
        ));
        let found = collisions(&entries, SHARED_WITH_CATALOG);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("archive") && found[0].contains("a-new-action"));
        assert!(found[1].contains("previous-match") && found[1].contains("another-new-action"));
        // Without the list, Ctrl+F is a collision.
        assert!(!collisions(&every_key(), &[]).is_empty());
    }

    #[gtk::test]
    fn a_third_use_of_ctrl_f_is_a_collision() {
        let mut entries = every_key();
        entries.push(("a-third-action".to_owned(), vec!["<Control>f".to_owned()]));
        let found = collisions(&entries, SHARED_WITH_CATALOG);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("a-third-action"), "{found:?}");
    }

    #[test]
    fn the_names_are_said_once_and_are_not_the_catalogs() {
        let mut names: Vec<&str> = ALL.iter().map(|def| def.name).collect();
        names.extend(catalog::ALL.iter().map(|def| def.name));
        let total = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), total, "a name is said twice");
    }

    #[test]
    fn the_table_is_in_the_order_of_the_ids() {
        for (index, def) in ALL.iter().enumerate() {
            assert_eq!(def.id as usize, index, "{}", def.name);
            assert_eq!(def.id.def().name, def.name);
            assert_eq!(def.id.detailed_name(), format!("win.{}", def.name));
        }
        // Nineteen, one for each of the `Id`s: a new one is in the table.
        assert_eq!(ALL.len(), 19);
        assert_eq!(Id::CopyQuote as usize, 18);
    }

    #[test]
    fn the_labels_are_the_specs_and_come_through_gettext() {
        assert_eq!(Id::FindInArticle.label(), "Find in Article");
        assert_eq!(Id::Zen.label(), "Zen Mode");
        assert_eq!(Id::NextScreen.label(), "Next Screen or Page");
    }

    #[gtk::test]
    fn the_keys_are_the_specs() {
        // `reader.md`, "Keyboard shortcuts", and `preferences.md`.
        let table: &[(Id, &[&str])] = &[
            (Id::NextPage, &["Right"]),
            (Id::PreviousPage, &["Left"]),
            (Id::NextScreen, &["space", "Page_Down"]),
            (Id::PreviousScreen, &["<Shift>space", "Page_Up"]),
            (Id::Top, &["Home"]),
            (Id::Bottom, &["End"]),
            (Id::FindInArticle, &["<Control>f"]),
            (Id::NextMatch, &["<Control>g"]),
            (Id::PreviousMatch, &["<Shift><Control>g"]),
            (Id::ReadingSettings, &["r"]),
            (Id::LargerText, &["<Control>equal"]),
            (Id::SmallerText, &["<Control>minus"]),
            (Id::ResetTextSize, &["<Control>0"]),
            (Id::CaretBrowsing, &["F7"]),
            (Id::Fullscreen, &["F11"]),
            (Id::Zen, &["z"]),
            (Id::LookUp, &["d"]),
            (Id::CopyQuote, &["<Shift><Control>c"]),
        ];
        for (id, keys) in table {
            assert_eq!(id.def().keys, *keys, "{id:?}");
            for key in *keys {
                assert!(gtk::accelerator_parse(*key).is_some(), "{key} parses");
            }
        }
        // Every other one has none, by decision.
        for def in ALL {
            if !table.iter().any(|(id, _)| *id == def.id) {
                assert!(def.keys.is_empty(), "{}", def.name);
            }
        }
    }

    /// The labels of the `Reading` section of the shortcuts table of
    /// `preferences.md`, and the rows of the `Annotations` section that the
    /// page answers, which are the ones `ANNOTATIONS_OF_THE_PAGE` names.
    fn the_design_table() -> Vec<String> {
        const SPEC: &str = include_str!("../../../../design/spec/preferences.md");
        const ANNOTATIONS_OF_THE_PAGE: &[&str] = &["Look Up", "Copy", "Copy Quote"];
        let mut section = String::new();
        let mut labels = Vec::new();
        for line in SPEC
            .lines()
            .skip_while(|line| !line.starts_with("| Section "))
            .take_while(|line| line.starts_with('|') || line.is_empty())
        {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            if cells.len() < 4 || cells[2].is_empty() {
                continue;
            }
            if !cells[1].is_empty() {
                section = cells[1].to_owned();
            }
            if section == "Reading"
                || (section == "Annotations" && ANNOTATIONS_OF_THE_PAGE.contains(&cells[2]))
            {
                labels.push(cells[2].to_owned());
            }
        }
        labels
    }

    #[gtk::test]
    fn every_action_of_the_designs_shortcuts_table_has_a_name_here() {
        // What the table lists and no action of this file answers, and why.
        const NOT_HERE: &[(&str, &str)] = &[
            ("Scroll", "the page scrolls by itself"),
            (
                "More Actions",
                "catalog::Id::MoreActions, F10 in fullscreen",
            ),
            ("Copy", "the page's own Ctrl+C, which copies the selection"),
        ];
        let table = the_design_table();
        assert!(table.len() >= 20, "the table was read: {table:?}");
        for label in &table {
            let here = ALL.iter().any(|def| def.id.label() == *label);
            let elsewhere = NOT_HERE.iter().any(|(not_here, _)| not_here == label);
            assert!(
                here ^ elsewhere,
                "{label}: here {here}, elsewhere {elsewhere}"
            );
        }
        for (label, _) in NOT_HERE {
            assert!(
                table.iter().any(|row| row == label),
                "{label} is in the table"
            );
        }
        // And the other way: no action here that the table does not list. Search
        // the Web is the one that has no key, and so no row.
        for def in ALL {
            assert!(
                table.iter().any(|label| *label == def.id.label()) || def.id == Id::SearchTheWeb,
                "{} is not in the table",
                def.id.label()
            );
        }
    }

    fn item(id: i64) -> OpenItem {
        OpenItem {
            id: ItemId(id),
            archived: false,
            liked: false,
        }
    }

    #[test]
    fn what_each_one_asks_of_the_moment() {
        let closed = Moment::default();
        let open = |article: Article| Moment {
            article: Some(article),
            zen: false,
        };
        let article = open(Article::default());
        let paged = open(Article {
            paged: true,
            ..Article::default()
        });
        let selected = open(Article {
            selection: true,
            ..Article::default()
        });
        let finding = open(Article {
            find_open: true,
            ..Article::default()
        });
        let zen = Moment {
            zen: true,
            ..article
        };
        for def in ALL {
            assert!(!def.id.active(&closed), "{}: nothing is open", def.name);
        }
        assert!(Id::FindInArticle.active(&article));
        assert!(Id::Fullscreen.active(&article));
        assert!(!Id::NextPage.active(&article), "scrolled: no page to turn");
        assert!(Id::NextPage.active(&paged));
        assert!(!Id::LookUp.active(&article) && Id::LookUp.active(&selected));
        assert!(!Id::CopyQuote.active(&article) && Id::CopyQuote.active(&selected));
        assert!(!Id::NextMatch.active(&article) && Id::NextMatch.active(&finding));
        // Zen has no bars, so R opens nothing there; the rest goes on.
        assert!(Id::ReadingSettings.active(&article) && !Id::ReadingSettings.active(&zen));
        assert!(Id::Zen.active(&zen) && Id::FindInArticle.active(&zen));
    }

    #[gtk::test]
    fn an_action_installed_before_the_window_exists_is_in_it_when_it_comes() {
        let app = start_application();
        let state = State::new();
        let pane = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let heard = Rc::new(Cell::new(0));
        let counter = Rc::clone(&heard);
        // The column is built and its modules attached: no window yet.
        install(&pane, &state, Id::FindInArticle, move || {
            counter.set(counter.get() + 1);
        });
        assert!(pane.root().is_none());
        // The same action for another module is a second action, not the same.
        install(&pane, &state, Id::ReadingSettings, || {});

        let window = gtk::ApplicationWindow::new(&app);
        window.set_child(Some(&pane));
        let name = Id::FindInArticle.def().name;
        let action = window
            .lookup_action(name)
            .expect("the action is in the window");
        assert!(window
            .lookup_action(Id::ReadingSettings.def().name)
            .is_some());
        // No article is open: it is there, and off. The pane finds it by its
        // detailed name, as a button of the pane would.
        assert!(!action.is_enabled());
        let _ = pane.activate_action(&Id::FindInArticle.detailed_name(), None);
        assert_eq!(heard.get(), 0, "an action that is off does not run");

        state.set_article(Some(item(1)));
        assert!(action.is_enabled());
        pane.activate_action(&Id::FindInArticle.detailed_name(), None)
            .expect("the pane reaches the window's action");
        assert_eq!(heard.get(), 1);
        // Zen takes R away and not Find.
        state.set_zen(true);
        assert!(!window
            .lookup_action("reading-settings")
            .expect("there")
            .is_enabled());
        assert!(action.is_enabled());
        window.destroy();
    }

    #[gtk::test]
    fn an_action_installed_in_a_pane_that_has_a_window_is_there_at_once_and_once() {
        let app = start_application();
        let state = State::new();
        state.set_article(Some(item(1)));
        let window = gtk::ApplicationWindow::new(&app);
        let pane = gtk::Box::new(gtk::Orientation::Vertical, 0);
        window.set_child(Some(&pane));
        install(&pane, &state, Id::Fullscreen, || {});
        assert!(window
            .lookup_action("fullscreen")
            .expect("there")
            .is_enabled());
        // The pane moves to another window, and the window that had it keeps its
        // action: only the one that gets it is told.
        let other = gtk::ApplicationWindow::new(&app);
        window.set_child(None::<&gtk::Widget>);
        other.set_child(Some(&pane));
        assert!(other.lookup_action("fullscreen").is_some());
        window.destroy();
        other.destroy();
    }

    #[gtk::test]
    fn nothing_here_reaches_the_shortcuts_window_or_the_menus() {
        let listed: Vec<String> = catalog::shortcut_rows()
            .into_iter()
            .flat_map(|(_, rows)| rows)
            .map(|row| row.label)
            .collect();
        for def in ALL {
            let label = def.id.label();
            assert!(!listed.contains(&label), "{label}");
            // Nor does the window have an action by its name.
            assert!(catalog::Id::from_detailed_name(&def.id.detailed_name()).is_none());
        }
    }
}
