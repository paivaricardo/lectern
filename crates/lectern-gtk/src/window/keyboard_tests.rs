// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The app with the keyboard alone (TAR-077, part C): keys typed on the
//! display, in the whole window, at the three widths. The keyboard is never on
//! nothing, never on what is not on screen, and when something that had it
//! goes away or closes it goes back to where the person was.

use gtk::gdk::{Key, ModifierType};
use relm4::{adw, gtk};

use super::stage_tests::{connected, now, Stage, Width, CTRL, NONE};
use super::*;
use crate::contract::Destination;
use crate::testing::display::wait_until;
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_all_descendants_by_type,
};

/// Where the keyboard is, in words, for a message.
fn where_is_the_keyboard(stage: &Stage) -> String {
    let Some(focus) = stage.focus() else {
        return "nowhere".into();
    };
    let mut chain = Vec::new();
    let mut at = Some(focus);
    while let Some(widget) = at {
        chain.push(widget.type_().name().to_string());
        if chain.len() >= 6 {
            break;
        }
        at = widget.parent();
    }
    chain.join(" < ")
}

/// Whether the keyboard is on a row of the list.
fn on_a_row(stage: &Stage) -> bool {
    stage.focus().is_some_and(|focus| {
        focus.is_mapped()
            && (!find_all_descendants_by_css_class(&focus, "list-row").is_empty()
                || focus.has_css_class("list-row")
                || focus.ancestor(gtk::ListView::static_type()).is_some())
    })
}

/// Enter on the row that has the keyboard: the article opens and the keyboard
/// goes to it.
fn enter_the_first_article(stage: &Stage) {
    stage.key(Key::Return, NONE);
    stage.wait("an article to be open", |it| it.open().is_some());
    stage.rest();
    stage.rest();
}

/// What a person does to the article that is open, with the keys.
#[derive(Debug, Clone, Copy)]
enum Do {
    Archive,
    Delete,
    Favorite,
    /// Archive, and Ctrl+Z at once after.
    ArchiveAndUndo,
    /// Move to Folder…, from More Actions, to Work.
    Move,
}

fn do_it(stage: &Stage, what: Do) {
    let item = stage.open().expect("an article is open");
    let row = || now(stage.core.item(item));
    let archived = || row().is_ok_and(|row| row.item.archived);
    match what {
        Do::Favorite => {
            stage.key(Key::l, NONE);
            stage.wait("the star", |_| row().is_ok_and(|row| row.item.liked));
        }
        Do::Archive => {
            stage.key(Key::a, NONE);
            stage.wait("the archive", |_| archived());
        }
        Do::Delete => {
            stage.key(Key::Delete, NONE);
            stage.wait("the delete", |_| row().is_err());
        }
        Do::Move => {
            move_to_work(stage);
            let work = Destination::Folder(stage.work_folder);
            stage.wait("the move", |_| {
                now(stage.core.move_choices(item)).is_ok_and(|choices| choices.current == work)
            });
        }
        Do::ArchiveAndUndo => {
            stage.key(Key::a, NONE);
            stage.wait("the archive", |_| archived());
            stage.rest();
            stage.key(Key::z, CTRL);
            stage.wait("the undo", |_| !archived());
        }
    }
    stage.rest();
    stage.rest();
}

/// Move to Folder…, by the keyboard, from More Actions, to the folder Work.
fn move_to_work(stage: &Stage) {
    let more = stage.menu_button("view-more-symbolic");
    // As a person does: the keyboard to the button, and Enter.
    assert!(more.first_child().expect("the toggle").grab_focus());
    stage.key(Key::Return, NONE);
    let menu = more.popover().expect("the menu");
    stage.wait("the menu", |_| menu.is_mapped());
    let line = find_all_descendants_by_type::<gtk::Label>(&menu)
        .into_iter()
        .find(|label| label.text() == "Move to Folder…")
        .expect("the line")
        .ancestor(gtk::glib::Type::from_name("GtkModelButton").expect("the buttons of a menu"))
        .expect("its button");
    assert!(line.grab_focus());
    stage.key(Key::Return, NONE);
    let folders = || {
        find_all_descendants_by_type::<gtk::ListBox>(&stage.reader())
            .into_iter()
            .find(|list| list.is_mapped() && list.ancestor(gtk::Popover::static_type()).is_some())
    };
    stage.wait("the folders", |_| folders().is_some());
    stage.rest();
    let row = find_all_descendants_by_type::<gtk::ListBoxRow>(&folders().expect("the folders"))
        .into_iter()
        .find(|row| {
            find_all_descendants_by_type::<gtk::Label>(row)
                .iter()
                .any(|label| label.text() == "Work")
        })
        .expect("the line");
    assert!(row.grab_focus());
    stage.key(Key::Return, NONE);
}

/// Esc in the article of the narrow window goes back to the list, and the
/// keyboard is on a row, whatever was done to the article before.
#[gtk::test]
fn esc_in_the_article_of_the_narrow_window_goes_back_to_a_row_after_each_key() {
    for what in [
        Do::Favorite,
        Do::Archive,
        Do::Delete,
        Do::ArchiveAndUndo,
        Do::Move,
    ] {
        let stage = Stage::with(Width::Narrow, Some(connected()));
        enter_the_first_article(&stage);
        assert_eq!(stage.shell.model().page, Page::Reader, "{what:?}");
        do_it(&stage, what);

        stage.key(Key::Escape, NONE);
        wait_until("the list page", || {
            stage.shell.process_events();
            stage.shell.model().page == Page::List
        });
        stage.rest();
        stage.rest();

        assert!(
            on_a_row(&stage),
            "{what:?}: after Esc the keyboard is on {}",
            where_is_the_keyboard(&stage)
        );
    }
}

/// Where the keyboard may be after a key on the article, in the arrangements
/// that show the list and the article together: on a row, or in the article.
/// Never on the buttons of a header, never nowhere.
#[gtk::test]
fn after_each_key_on_the_article_the_keyboard_is_on_a_row_or_in_the_article_at_every_width() {
    for width in [Width::Medium, Width::Wide] {
        for what in [
            Do::Favorite,
            Do::Archive,
            Do::Delete,
            Do::ArchiveAndUndo,
            Do::Move,
        ] {
            let stage = Stage::with(width, Some(connected()));
            enter_the_first_article(&stage);
            do_it(&stage, what);
            // The article, or the page that says there is nothing to read
            // (an article with no text): the scrolled area of the reader; the page of the
            // article is the view.
            let reader = stage.reader();
            let focus = stage.focus();
            assert!(
                on_a_row(&stage)
                    // After Move to Folder… the keyboard is where the person
                    // put it to open the menu: on its button.
                    || (matches!(what, Do::Move)
                        && focus.as_ref().is_some_and(|focus| {
                            focus.is_mapped() && focus.is_ancestor(&stage.menu_button("view-more-symbolic"))
                        }))
                    || focus.as_ref().is_some_and(|focus| focus.is_mapped()
                        && (focus.is::<gtk::ScrolledWindow>() || focus.is::<webkit6::WebView>())
                        && focus.is_ancestor(&reader)),
                "{width:?}, {what:?}: the keyboard is on {}; open: {:?}, rows: {:?}",
                where_is_the_keyboard(&stage),
                stage.open(),
                stage.titles()
            );
        }
    }
}

// --- What opens and closes ------------------------------------------------------

/// Whether a popover or a dialog is open over the window.
fn something_is_open(stage: &Stage) -> bool {
    stage.window.visible_dialog().is_some()
        || crate::testing::widget_inspection::collect_all_descendants(&stage.window)
            .iter()
            .any(|widget| widget.is::<gtk::Popover>() && widget.is_mapped())
}

/// Whether the keyboard is where it was, or on something inside it (a row
/// holds the keyboard in the widget of its item).
fn is_back(stage: &Stage, before: &gtk::Widget) -> bool {
    stage
        .focus()
        .is_some_and(|now| now == *before || now.is_ancestor(before) || before.is_ancestor(&now))
}

/// What a person does to open something, from the keyboard on a row of the
/// list or in the article, and how it is left.
struct Opening {
    name: &'static str,
    /// The keys that open it.
    /// It answers where the keyboard is to come back to, when that is not
    /// where it was before the keys (the button that was reached first).
    open: fn(&Stage) -> Option<gtk::Widget>,
    /// Where the person is when they open it.
    from: From,
}

#[derive(Debug, Clone, Copy)]
enum From {
    /// On a row of the list, nothing open.
    TheList,
    /// In the article, with it open.
    TheArticle,
}

const SHIFT: ModifierType = ModifierType::SHIFT_MASK;

fn openings() -> Vec<Opening> {
    vec![
        Opening {
            name: "Main Menu, F10",
            open: |stage| {
                stage.key(Key::F10, NONE);
                None
            },
            from: From::TheList,
        },
        Opening {
            name: "Save an Article, Ctrl+N",
            open: |stage| {
                stage.key(Key::n, CTRL);
                None
            },
            from: From::TheList,
        },
        Opening {
            name: "Search, Ctrl+F",
            open: |stage| {
                stage.key(Key::f, CTRL);
                None
            },
            from: From::TheList,
        },
        Opening {
            name: "Keyboard Shortcuts",
            open: |stage| {
                // The key itself, Ctrl+?, cannot be typed on the display: Broadway
                // sends no shifted key. The action is the same.
                stage.shell.send_input(Msg::Action(Id::KeyboardShortcuts));
                None
            },
            from: From::TheList,
        },
        Opening {
            name: "Preferences, Ctrl+,",
            open: |stage| {
                stage.key(Key::comma, CTRL);
                None
            },
            from: From::TheList,
        },
        Opening {
            name: "New Folder, Ctrl+Shift+N",
            open: |stage| {
                stage.key(Key::N, CTRL | SHIFT);
                None
            },
            from: From::TheList,
        },
        Opening {
            name: "Edit Tags, T, from the article",
            open: |stage| {
                stage.key(Key::t, NONE);
                None
            },
            from: From::TheArticle,
        },
        Opening {
            name: "More Actions, Tab to its button and Enter",
            open: |stage| {
                let more = stage.menu_button("view-more-symbolic");
                let toggle = more.first_child().expect("the toggle");
                assert!(toggle.grab_focus());
                stage.key(Key::Return, NONE);
                Some(toggle)
            },
            from: From::TheArticle,
        },
    ]
}

/// Each thing that opens leaves the keyboard where it was, with Esc, at each
/// width.
#[gtk::test]
fn esc_gives_the_keyboard_back_to_where_each_popover_and_dialog_took_it_from() {
    let mut faults = Vec::new();
    for width in Width::ALL {
        for opening in openings() {
            let stage = Stage::with(width, Some(connected()));
            match opening.from {
                From::TheList => {}
                From::TheArticle => {
                    stage.key(Key::Return, NONE);
                    stage.wait("an article to be open", |it| it.open().is_some());
                    stage.rest();
                    stage.rest();
                }
            }
            let Some(before) = stage.focus() else {
                faults.push(format!(
                    "{width:?}, {}: no keyboard to begin with",
                    opening.name
                ));
                continue;
            };
            let before = (opening.open)(&stage).unwrap_or(before);
            stage.rest();
            stage.rest();
            if !something_is_open(&stage) && !stage.search_is_open() {
                faults.push(format!("{width:?}, {}: nothing opened", opening.name));
                continue;
            }
            stage.key(Key::Escape, NONE);
            stage.rest();
            stage.rest();
            if !is_back(&stage, &before) {
                faults.push(format!(
                    "{width:?}, {}: the keyboard was on {} and is on {}",
                    opening.name,
                    describe_widget(&before),
                    where_is_the_keyboard(&stage)
                ));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

fn describe_widget(widget: &gtk::Widget) -> String {
    let mut chain = Vec::new();
    let mut at = Some(widget.clone());
    while let Some(next) = at {
        chain.push(next.type_().name().to_string());
        if chain.len() >= 4 {
            break;
        }
        at = next.parent();
    }
    chain.join(" < ")
}

// --- Tab reaches everything --------------------------------------------------------

/// Every stop of Tab, from where the keyboard is, until it comes round.
fn tab_stops(stage: &Stage) -> Vec<gtk::Widget> {
    let mut stops: Vec<gtk::Widget> = Vec::new();
    for _ in 0..120 {
        stage.key(Key::Tab, NONE);
        let Some(focus) = stage.focus() else {
            break;
        };
        if stops.first() == Some(&focus) {
            break;
        }
        stops.push(focus);
    }
    stops
}

/// What a person would try to reach with Tab: a control that is on screen
/// and in use.
fn controls_on_screen(stage: &Stage) -> Vec<gtk::Widget> {
    crate::testing::widget_inspection::collect_all_descendants(&stage.window)
        .into_iter()
        .filter(|widget| {
            let a_control = widget.is::<gtk::Button>()
                || widget.is::<gtk::Switch>()
                || widget.is::<gtk::SearchEntry>()
                || widget.is::<gtk::Entry>()
                || widget.is::<gtk::ListView>()
                || widget.is::<adw::Sidebar>();
            // Which controls Tab leaves alone, and why:
            // - the buttons of the window's own controls (close), which the
            //   toolkit leaves to the pointer;
            // - the four buttons of the switcher of the areas: one stop, and the
            //   arrows go from one to the next (`the_arrows_walk_the_areas`);
            // - the "+" beside Folders, whose key is Ctrl+Shift+N (`catalog.rs`
            //   says so: it is out of the reach of Tab).
            let left_alone = widget
                .ancestor(gtk::WindowControls::static_type())
                .is_some()
                || widget.type_().name() == "AdwViewSwitcherButton"
                || widget.downcast_ref::<gtk::Button>().is_some_and(|button| {
                    button.icon_name().as_deref() == Some("list-add-symbolic")
                });
            a_control
                && widget.is_mapped()
                && widget.is_sensitive()
                && widget.is_focusable()
                && widget.can_target()
                && !left_alone
        })
        .collect()
}

fn name_of(widget: &gtk::Widget) -> String {
    if let Some(button) = widget.downcast_ref::<gtk::Button>() {
        if let Some(icon) = button.icon_name() {
            return format!("{} [{icon}]", widget.type_().name());
        }
        if let Some(label) = button.label() {
            return format!("{} \"{label}\"", widget.type_().name());
        }
    }
    describe_widget(widget)
}

/// With Tab alone every control that is on screen is reached, at each width,
/// with nothing open and with an article open.
#[gtk::test]
fn tab_reaches_every_control_on_screen_at_each_width() {
    let mut faults = Vec::new();
    for width in Width::ALL {
        for article in [false, true] {
            let stage = Stage::with(width, Some(connected()));
            if article {
                stage.key(Key::Return, NONE);
                stage.wait("an article to be open", |it| it.open().is_some());
                stage.rest();
            }
            let stops = tab_stops(&stage);
            let state = if article {
                "an article open"
            } else {
                "no article"
            };
            eprintln!(
                "TABS {width:?}, {state}: {}",
                stops.iter().map(name_of).collect::<Vec<_>>().join(" | ")
            );
            for control in controls_on_screen(&stage) {
                let reached = stops.iter().any(|stop| {
                    *stop == control || stop.is_ancestor(&control) || control.is_ancestor(stop)
                });
                if !reached {
                    faults.push(format!(
                        "{width:?}, {state}: Tab never reaches {}",
                        name_of(&control)
                    ));
                }
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The areas are one stop of Tab, and the arrows go from one to the next.
#[gtk::test]
fn the_arrows_walk_the_areas_when_the_keyboard_is_on_their_switcher() {
    let stage = Stage::with(Width::Wide, Some(connected()));
    let buttons: Vec<gtk::Widget> =
        crate::testing::widget_inspection::collect_all_descendants(&stage.window)
            .into_iter()
            .filter(|widget| widget.type_().name() == "AdwViewSwitcherButton" && widget.is_mapped())
            .collect();
    assert_eq!(buttons.len(), 4, "the four areas");
    // From the first area, Right goes through the four, and Left comes back.
    assert!(buttons[0].grab_focus());
    stage.rest();
    let mut seen = vec![buttons[0].clone()];

    for _ in 0..3 {
        stage.key(Key::Right, NONE);
        let now = stage.focus().expect("the keyboard");
        assert!(
            buttons.contains(&now),
            "the arrow stays in the switcher: {}",
            where_is_the_keyboard(&stage)
        );
        assert!(!seen.contains(&now), "and goes to another area");
        seen.push(now);
    }
}

// --- What appears by itself is said once -------------------------------------------

/// What a screen reader was told, each sentence with the times it was told.
fn told() -> Vec<(String, usize)> {
    let mut count: Vec<(String, usize)> = Vec::new();
    for (text, _) in crate::status::announce::said() {
        match count.iter_mut().find(|(said, _)| *said == text) {
            Some((_, times)) => *times += 1,
            None => count.push((text, 1)),
        }
    }
    count
}

/// A short toast is said by the toolkit, which announces its title, and the app
/// must not say it again.
#[gtk::test]
fn a_toast_is_an_alert_for_the_screen_reader_and_the_app_does_not_say_it_again() {
    let stage = Stage::with(Width::Wide, Some(connected()));
    stage
        .shell
        .send_input(Msg::Notice(crate::contract::Notice::plain(
            "Article archived".to_string(),
        )));
    stage.wait("the toast", |it| it.shell.model().showing.is_some());
    stage.rest();

    let toast = crate::testing::widget_inspection::collect_all_descendants(&stage.window)
        .into_iter()
        .find(|widget| widget.type_().name() == "AdwToastWidget")
        .expect("the toast on screen");
    assert_eq!(
        gtk::prelude::AccessibleExt::accessible_role(&toast),
        gtk::AccessibleRole::Alert
    );
    assert_eq!(told(), [], "nothing is said by the app on top of it");
}

/// A long one has a label in place of its title, and the toolkit then says only
/// "A toast appeared": the app says the sentence, once, over the window and over
/// the Preferences.
#[gtk::test]
fn a_long_toast_is_said_once_by_the_app_in_the_window_and_in_the_preferences() {
    let sentence = "Instapaper did not take a saved article. Instapaper does not accept it.";
    for in_preferences in [false, true] {
        let stage = Stage::with(Width::Wide, Some(connected()));
        if in_preferences {
            stage.key(Key::comma, CTRL);
            stage.wait("the Preferences", |it| it.shell.model().in_preferences);
        }
        let before = told().iter().map(|(_, times)| times).sum::<usize>();
        stage
            .shell
            .send_input(Msg::Notice(crate::contract::Notice::plain(sentence)));
        stage.wait("the toast", |it| it.shell.model().showing.is_some());
        stage.rest();
        let said = crate::status::announce::said();
        let new: Vec<&str> = said[before..]
            .iter()
            .map(|(text, _)| text.as_str())
            .collect();
        assert_eq!(new, [sentence], "in the Preferences: {in_preferences}");
    }
}

#[gtk::test]
fn the_results_of_a_search_are_counted_aloud_once_and_nothing_is_said_twice() {
    let stage = Stage::with(Width::Wide, Some(connected()));
    stage.key(Key::f, CTRL);
    stage.rest();
    stage.search_entry().set_text("slow");
    stage.wait("the results", |it| it.titles().len() == 2);
    crate::testing::display::run_for(std::time::Duration::from_secs(1));
    stage.rest();
    assert_eq!(
        told()
            .iter()
            .filter(|(text, _)| text == "2 results")
            .map(|(_, times)| *times)
            .collect::<Vec<_>>(),
        [1],
        "{:?}",
        told()
    );

    // Opening an article with the keys adds nothing that is said twice.
    stage.key(Key::Return, NONE);
    stage.key(Key::Down, NONE);
    crate::testing::display::run_for(std::time::Duration::from_secs(1));
    stage.rest();
    assert!(told().iter().all(|(_, times)| *times == 1), "{:?}", told());
}

/// A sentence of the sync is two sentences long, and a toast of the toolkit
/// keeps to one line and cuts the rest with an ellipsis: at 400 sp the person
/// would read "Instapaper did not take a move. ..." and never why. A toast says
/// all of it, in as many lines as it takes.
#[gtk::test]
fn a_long_toast_is_read_in_full_in_the_narrow_window() {
    let stage = Stage::with(Width::Narrow, Some(connected()));
    let sentence = "Instapaper did not take a saved article. Instapaper does not accept it. \
                    A change that was waiting could not be read.";
    stage
        .shell
        .send_input(Msg::Notice(crate::contract::Notice::plain(sentence)));
    stage.wait("the toast", |it| it.shell.model().showing.is_some());
    stage.rest();

    let cut: Vec<String> =
        crate::testing::widget_inspection::collect_all_descendants(&stage.window)
            .into_iter()
            .filter(gtk::prelude::WidgetExt::is_mapped)
            .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
            .filter(|label| label.text().contains("Instapaper did not take"))
            .filter(|label| label.layout().is_ellipsized())
            .map(|label| label.text().to_string())
            .collect();
    assert_eq!(cut, Vec::<String>::new(), "cut by an ellipsis");
    let said = stage
        .shell
        .model()
        .showing
        .as_ref()
        .map(|showing| showing.said.clone());
    assert_eq!(
        said.as_deref(),
        Some(sentence),
        "what it says is the whole sentence"
    );
}

// --- The menu of a folder and its dialogs, with the keys ---------------------------

/// Gives the keyboard to the row of the sections pane that says `name`.
fn focus_the_row_named(stage: &Stage, name: &str) {
    let label = crate::testing::widget_inspection::collect_all_descendants(&stage.window)
        .into_iter()
        .filter(gtk::prelude::WidgetExt::is_mapped)
        .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
        .find(|label| label.text() == name)
        .unwrap_or_else(|| panic!("a row named {name} on screen"));
    let row = label
        .ancestor(gtk::ListBoxRow::static_type())
        .unwrap_or_else(|| panic!("{name} is in a row"));
    row.grab_focus();
    stage.rest();
    assert_eq!(
        stage.focus().as_ref(),
        Some(&row),
        "the keyboard is on {name}"
    );
}

/// Walks with Down, from the first row, to the row of the sections pane that says
/// `name`, and answers it.
fn walk_to_the_row_named(stage: &Stage, name: &str) -> gtk::Widget {
    let first = find_all_descendants_by_type::<adw::Sidebar>(&stage.window)
        .into_iter()
        .find(gtk::prelude::WidgetExt::is_mapped)
        .and_then(|pane| {
            find_all_descendants_by_type::<gtk::ListBoxRow>(&pane)
                .into_iter()
                .next()
        })
        .expect("the first row of the pane");
    assert!(first.grab_focus());
    stage.rest();
    let says = |widget: &gtk::Widget| {
        find_all_descendants_by_type::<gtk::Label>(widget)
            .iter()
            .any(|label| label.text() == name)
    };
    for _ in 0..12 {
        let focus = stage.focus().expect("the keyboard");
        if says(&focus) {
            return focus;
        }
        stage.key(Key::Down, NONE);
        stage.rest();
    }
    panic!("the arrows never reach {name}");
}

/// The line of a menu that has the keyboard, if a menu has it.
fn line_in_focus(stage: &Stage) -> Option<String> {
    let focus = stage.focus()?;
    focus.ancestor(gtk::PopoverMenu::static_type())?;
    find_all_descendants_by_type::<gtk::Label>(&focus)
        .first()
        .map(|label| label.text().to_string())
}

/// The menu of a row opens with Menu and with Shift+F10, on the row that the
/// person walked to, and the keyboard is in it: on its first line that can be
/// used. Work is the first folder, so Move Up is not for it.
#[gtk::test]
fn the_menu_of_a_row_opens_with_its_two_keys_and_has_the_keyboard_at_each_width() {
    for width in Width::ALL {
        for (key, state) in [(Key::Menu, NONE), (Key::F10, SHIFT)] {
            let stage = Stage::with(width, Some(connected()));
            match width {
                Width::Narrow => stage.shell.send_input(Msg::ShowPage(Page::Sections)),
                Width::Medium => stage.key(Key::F9, NONE),
                Width::Wide => {}
            }
            stage.rest();
            for (name, first) in [
                ("Work", "Move Down"),
                ("Kept here", "Rename Folder…"),
                ("garden", "Rename Tag…"),
            ] {
                let row = walk_to_the_row_named(&stage, name);
                stage.key(key, state);
                stage.rest();
                assert_eq!(
                    line_in_focus(&stage).as_deref(),
                    Some(first),
                    "{width:?} {key:?} {name}: the keyboard is on {}",
                    where_is_the_keyboard(&stage)
                );
                stage.key(Key::Escape, NONE);
                stage.rest();
                assert_eq!(
                    stage.focus().as_ref(),
                    Some(&row),
                    "{width:?} {key:?} {name}: Esc gives the keyboard back to the row"
                );
            }
        }
    }
}

/// A folder is deleted and renamed with the keys alone.
#[gtk::test]
fn the_lines_of_the_menu_of_a_row_are_used_with_the_keys() {
    for width in [Width::Wide, Width::Narrow] {
        let stage = Stage::with(width, Some(connected()));
        if width == Width::Narrow {
            stage.shell.send_input(Msg::ShowPage(Page::Sections));
            stage.rest();
        }
        let row = walk_to_the_row_named(&stage, "Kept here");
        stage.key(Key::Menu, NONE);
        stage.rest();
        stage.key(Key::Return, NONE);
        stage.wait("the dialog of Rename Folder…", |it| {
            it.window.visible_dialog().is_some()
        });
        stage.rest();
        stage.key(Key::Escape, NONE);
        stage.wait("the dialog to close", |it| {
            it.window.visible_dialog().is_none()
        });
        stage.rest();
        assert_eq!(stage.focus(), Some(row), "{width:?}: back on the folder");

        walk_to_the_row_named(&stage, "Work");
        stage.key(Key::Menu, NONE);
        stage.rest();
        stage.key(Key::Down, NONE);
        assert_eq!(line_in_focus(&stage).as_deref(), Some("Delete Folder"));
        stage.key(Key::Return, NONE);
        stage.wait("the toast of the folder", |it| {
            (it.shell.model().showing.as_ref()).is_some_and(|it| it.said.contains("Work"))
        });
    }
}

/// The dialogs of a folder and of a tag give the keyboard back to the row that
/// they were opened from.
#[gtk::test]
fn esc_on_the_dialog_of_a_folder_or_a_tag_gives_the_keyboard_back_to_its_row() {
    for width in [Width::Wide, Width::Narrow] {
        let stage = Stage::with(width, Some(connected()));
        if width == Width::Narrow {
            stage.shell.send_input(Msg::ShowPage(Page::Sections));
            stage.rest();
        }
        for (row_name, view, id) in [
            ("Work", View::Folder(stage.work_folder), Id::RenameFolder),
            ("garden", View::Tag(stage.garden), Id::RenameTag),
        ] {
            focus_the_row_named(&stage, row_name);
            let row = stage.focus().expect("a row");
            stage
                .shell
                .send_input(Msg::Sections(sections::Output::MenuOpened(view)));
            stage.shell.send_input(Msg::Action(id));
            stage.wait("the dialog", |it| it.window.visible_dialog().is_some());
            let in_the_dialog = stage
                .window
                .visible_dialog()
                .and_then(|dialog| dialog.focus());
            assert!(
                in_the_dialog
                    .as_ref()
                    .is_some_and(gtk::prelude::ObjectExt::is::<gtk::Editable>),
                "{width:?} {row_name}: the keyboard is in the name: {in_the_dialog:?}",
            );
            stage.rest();
            stage.rest();
            stage.key(Key::Escape, NONE);
            stage.wait("the dialog to close", |it| {
                it.window.visible_dialog().is_none()
            });
            stage.rest();
            assert_eq!(
                stage.focus().as_ref(),
                Some(&row),
                "{width:?} {row_name}: Esc on the dialog: {}",
                where_is_the_keyboard(&stage)
            );
        }
    }
}

// --- What the main menu and a toast leave behind ------------------------------------

/// F10 in the middle of a search: Esc puts the cursor back in the entry and
/// selects nothing, or the next letter would replace what was typed.
#[gtk::test]
fn esc_on_the_main_menu_gives_the_search_back_as_it_was_typed() {
    let stage = Stage::with(Width::Wide, Some(connected()));
    stage.key(Key::f, CTRL);
    stage.rest();
    stage.key(Key::s, NONE);
    stage.key(Key::l, NONE);
    stage.key(Key::F10, NONE);
    stage.rest();
    stage.key(Key::Escape, NONE);
    stage.rest();
    stage.key(Key::o, NONE);
    assert_eq!(stage.search_entry().text(), "slo");
}

/// Preferences and About opened from the main menu by the keys: when the
/// dialog closes the keyboard is where it was before F10, not on the button.
#[gtk::test]
fn a_dialog_opened_from_the_main_menu_gives_the_keyboard_back_to_where_f10_took_it_from() {
    for downs in [2, 4] {
        let stage = Stage::with(Width::Wide, Some(connected()));
        let before = stage.focus().expect("a row");
        stage.key(Key::F10, NONE);
        stage.rest();
        for _ in 0..downs {
            stage.key(Key::Down, NONE);
        }
        stage.key(Key::Return, NONE);
        stage.wait("the dialog", |it| it.window.visible_dialog().is_some());
        stage.rest();
        stage.key(Key::Escape, NONE);
        stage.wait("the dialog to close", |it| {
            it.window.visible_dialog().is_none()
        });
        stage.rest();
        assert!(
            is_back(&stage, &before),
            "line {downs}: the keyboard is on {}",
            where_is_the_keyboard(&stage)
        );
    }
}

/// Close on a toast, with the keys: the keyboard goes back to the stop of Tab
/// that it came from, and not to the first button of the window.
#[gtk::test]
fn closing_a_toast_with_the_keys_gives_the_keyboard_back_at_each_width() {
    for width in Width::ALL {
        let stage = Stage::with(width, Some(connected()));
        stage.key(Key::Down, NONE);
        stage.rest();
        stage.key(Key::a, NONE);
        stage.wait("the toast", |it| it.shell.model().showing.is_some());
        stage.rest();
        let in_the_toast = |focus: &gtk::Widget| {
            let toast = gtk::glib::Type::from_name("AdwToastWidget").expect("a toast");
            focus.ancestor(toast).is_some()
        };
        let mut before = stage.focus().expect("a row");
        for _ in 0..20 {
            stage.key(Key::Tab, NONE);
            let now = stage.focus().expect("the keyboard");
            if in_the_toast(&now) {
                break;
            }
            before = now;
        }
        // From Undo to Close.
        stage.key(Key::Tab, NONE);
        assert!(stage.focus().is_some_and(|focus| in_the_toast(&focus)));
        stage.key(Key::Return, NONE);
        stage.wait("the toast to go", |it| it.shell.model().showing.is_none());
        stage.rest();
        assert!(
            is_back(&stage, &before),
            "{width:?}: the keyboard is on {}",
            where_is_the_keyboard(&stage)
        );
    }
}

/// In the narrow window the buttons of the article are in a bar at the bottom,
/// and a toast does not cover them.
#[gtk::test]
fn a_toast_is_over_the_bar_of_the_article_and_not_on_it() {
    let stage = Stage::with(Width::Narrow, Some(connected()));
    enter_the_first_article(&stage);
    stage.key(Key::a, NONE);
    stage.wait("the toast", |it| it.shell.model().showing.is_some());
    stage.rest();
    stage.rest();
    let toast = crate::testing::widget_inspection::collect_all_descendants(&stage.window)
        .into_iter()
        .find(|widget| widget.type_().name() == "AdwToastWidget" && widget.is_mapped())
        .expect("the toast");
    let tags = stage.menu_button("tag-symbolic");
    let bounds = |widget: &gtk::Widget| widget.compute_bounds(&stage.window).expect("a place");
    let (toast, tags) = (bounds(&toast), bounds(tags.upcast_ref()));
    assert!(
        toast.y() + toast.height() <= tags.y(),
        "the toast ends at {} and the buttons begin at {}",
        toast.y() + toast.height(),
        tags.y()
    );
}

/// The page that says that an area comes later is called by the area, and not
/// by the section where To Read was, with its count.
#[gtk::test]
fn the_list_of_an_area_that_comes_later_is_called_by_the_area() {
    let stage = Stage::with(Width::Narrow, Some(connected()));
    let title = || {
        let title = find_all_descendants_by_type::<adw::WindowTitle>(&stage.list())
            .into_iter()
            .next()
            .expect("the title");
        (title.title().to_string(), title.subtitle().to_string())
    };
    stage.wait("the count", |_| {
        title() == ("Inbox".into(), "4 articles".into())
    });
    for (key, name) in [
        (Key::_1, "Discover"),
        (Key::_3, "My Documents"),
        (Key::_4, "Books"),
    ] {
        stage.key(key, CTRL);
        stage.rest();
        assert_eq!(title(), (name.to_string(), String::new()));
    }
    stage.key(Key::_2, CTRL);
    stage.rest();
    assert_eq!(title(), ("Inbox".into(), "4 articles".into()));
}

/// F9 at 1024: the pane of the sections opens over the list with the keyboard
/// in it, and F9 and Esc close it and give the keyboard back.
#[gtk::test]
fn f9_opens_the_sections_over_the_list_and_f9_and_esc_give_the_keyboard_back() {
    for article in [false, true] {
        for close in [Key::F9, Key::Escape] {
            let stage = Stage::with(Width::Medium, Some(connected()));
            if article {
                enter_the_first_article(&stage);
            }
            let before = stage.focus().expect("the keyboard");
            let sections = stage.shell.model().sections.widget().clone();
            assert!(!sections.is_mapped() || !sections.is_child_visible());

            stage.key(Key::F9, NONE);
            stage.rest();
            assert!(
                stage.focus().is_some_and(|it| it.is_ancestor(&sections)),
                "the keyboard is on {}",
                where_is_the_keyboard(&stage)
            );
            stage.key(close, NONE);
            stage.rest();
            assert!(
                is_back(&stage, &before),
                "{close:?}, article {article}: the keyboard is on {}",
                where_is_the_keyboard(&stage)
            );
        }
    }
}
