// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The names of everything that a screen reader reaches (TAR-077, part C):
//! one walk over the whole tree of the window, and of each popover, menu and
//! dialog that opens from it, in each state that can be reached. It fails
//! when a button with only an icon has no accessible name or no tooltip, when
//! a field has no label, and when a tooltip names a key that is not the one
//! of the action in `catalog.rs`.

use relm4::{adw, gtk};

use super::stage_tests::{connected, offline, Stage, Width};
use super::*;
use crate::actions::catalog;
use crate::contract::INBOX;
use crate::testing::widget_inspection::collect_all_descendants;
use lectern_core::facade::state::{Account, Activity, Network, Problem, Status, Token};
use lectern_core::secrets::SecretError;

/// What one widget is, in a line, for a message.
fn describe(widget: &gtk::Widget) -> String {
    let mut path = Vec::new();
    let mut at = Some(widget.clone());
    while let Some(next) = at {
        let mut name = next.type_().name().to_string();
        if let Some(button) = next.downcast_ref::<gtk::Button>() {
            if let Some(icon) = button.icon_name() {
                name = format!("{name}[{icon}]");
            } else if let Some(label) = button.label() {
                name = format!("{name}[{label}]");
            }
        }
        if let Some(button) = next.downcast_ref::<gtk::MenuButton>() {
            if let Some(icon) = button.icon_name() {
                name = format!("{name}[{icon}]");
            } else if let Some(label) = button.label() {
                name = format!("{name}[{label}]");
            }
        }
        if let Some(class) = next.css_classes().first() {
            name = format!("{name}.{class}");
        }
        path.push(name);
        if path.len() >= 5 {
            break;
        }
        at = next.parent();
    }
    path.reverse();
    path.join(" > ")
}

/// Whether a screen reader has a name for the widget.
fn is_named(widget: &gtk::Widget) -> bool {
    gtk::test_accessible_has_property(widget, gtk::AccessibleProperty::Label)
        || gtk::test_accessible_has_relation(widget, gtk::AccessibleRelation::LabelledBy)
}

/// Whether the widget shows a word: a label of its own, or a label inside it
/// that is not in a popover.
fn shows_text(widget: &gtk::Widget) -> bool {
    if let Some(button) = widget.downcast_ref::<gtk::Button>() {
        if button.label().is_some_and(|label| !label.is_empty()) {
            return true;
        }
    }
    if let Some(button) = widget.downcast_ref::<gtk::MenuButton>() {
        if button.label().is_some_and(|label| !label.is_empty()) {
            return true;
        }
        return button.child().is_some_and(|child| shows_text(&child));
    }
    if let Some(label) = widget.downcast_ref::<gtk::Label>() {
        return !label.text().is_empty();
    }
    if widget.is::<gtk::Popover>() {
        return false;
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        if shows_text(&next) {
            return true;
        }
        child = next.next_sibling();
    }
    false
}

/// The tooltip of a widget, as plain text.
fn tooltip_of(widget: &gtk::Widget) -> Option<String> {
    widget
        .tooltip_markup()
        .map(|markup| {
            gtk::pango::parse_markup(&markup, '\0')
                .map_or_else(|_| markup.to_string(), |(_, text, _)| text.to_string())
        })
        .or_else(|| widget.tooltip_text().map(|text| text.to_string()))
        .filter(|text| !text.is_empty())
}

/// What a tooltip says about a key, against the catalog: the name that it
/// starts with is an action's, and what follows is that action's key.
fn tooltip_fault(text: &str) -> Option<String> {
    let mut best: Option<(&catalog::Def, bool, String)> = None;
    for def in catalog::ALL {
        for other in [false, true] {
            if other && def.alternate.is_none() {
                continue;
            }
            let name = def.id.name(other);
            if text == name || text.starts_with(&format!("{name} ")) {
                let longer = best
                    .as_ref()
                    .is_none_or(|(_, _, held)| name.len() > held.len());
                if longer {
                    best = Some((def, other, name));
                }
            }
        }
    }
    let looks_like_a_key = |rest: &str| {
        [
            "Ctrl+", "Alt+", "Shift+", "Esc", "Delete", "Enter", "F9", "F10",
        ]
        .iter()
        .any(|key| rest.contains(key))
    };
    match best {
        Some((def, _, name)) => {
            let rest = text[name.len()..].trim();
            match (def.id.shortcut_label(), rest.is_empty()) {
                (Some(keys), _) if rest == keys => None,
                (None, true) => None,
                (Some(keys), true) => Some(format!("\"{text}\" leaves out its key, {keys}")),
                (keys, false) => Some(format!(
                    "\"{text}\" names \"{rest}\", and the catalog has {keys:?} for {name}"
                )),
            }
        }
        None if looks_like_a_key(text) => Some(format!(
            "\"{text}\" names a key and no action of the catalog"
        )),
        None => None,
    }
}

/// The action of the catalog that the widget fires.
fn action_of(widget: &gtk::Widget) -> Option<Id> {
    let name = widget
        .downcast_ref::<gtk::Actionable>()
        .and_then(gtk::prelude::ActionableExt::action_name)?;
    Id::from_detailed_name(&name)
}

/// Whether a person can come to the widget: it and everything above it is
/// shown, and no revealer holds it back. (A pane of another page is not
/// mapped, and is looked at all the same.)
fn can_be_seen(widget: &gtk::Widget) -> bool {
    let mut at = Some(widget.clone());
    while let Some(next) = at {
        if !next.is_visible() || !next.is_child_visible() {
            return false;
        }
        if let Some(parent) = next.parent() {
            if let Some(revealer) = parent.downcast_ref::<gtk::Revealer>() {
                if !revealer.reveals_child() {
                    return false;
                }
            }
        }
        at = next.parent();
    }
    true
}

/// A control that libadwaita or GTK brings, and not the app: the back button
/// of a page, the close button of a dialog, the buttons of the window, the
/// eye of a password row and the search of a preferences dialog. The toolkit
/// gives them a tooltip or a name, and GTK reads the tooltip as the name when
/// there is none, so for these one of the two is enough.
fn is_the_toolkits_own(widget: &gtk::Widget) -> bool {
    let mut at = widget.parent();
    let under = std::iter::from_fn(|| {
        let now = at.take()?;
        at = now.parent();
        Some(now.type_().name().to_string())
    })
    .any(|name| {
        [
            "AdwBackButton",
            "AdwSheetControls",
            "GtkWindowControls",
            "AdwPasswordEntryRow",
            "AdwToastWidget",
        ]
        .contains(&name.as_str())
    });
    under
        || (widget.is::<gtk::ToggleButton>()
            && widget
                .ancestor(adw::PreferencesDialog::static_type())
                .is_some()
            && widget
                .downcast_ref::<gtk::ToggleButton>()
                .is_some_and(|button| button.icon_name().as_deref() == Some("edit-find-symbolic")))
}

/// Every fault in the tree under `root`, one line each.
pub(super) fn faults_under(root: &gtk::Widget, context: &str) -> Vec<String> {
    let mut faults = Vec::new();
    let mut fault = |widget: &gtk::Widget, what: String| {
        faults.push(format!("{context}: {} -- {what}", describe(widget)));
    };
    let mut every = vec![root.clone()];
    every.extend(collect_all_descendants(root));
    for widget in &every {
        if !can_be_seen(widget) {
            continue;
        }
        if is_the_toolkits_own(widget) {
            let alone = widget.is::<gtk::Button>() || widget.is::<gtk::ToggleButton>();
            if alone && !shows_text(widget) && !is_named(widget) && tooltip_of(widget).is_none() {
                fault(
                    widget,
                    "the toolkit's own, with no name and no tooltip".into(),
                );
            }
            continue;
        }
        // The toggle inside a menu button is looked at with its button.
        let inside_a_menu_button = widget.is::<gtk::ToggleButton>()
            && widget
                .parent()
                .is_some_and(|parent| parent.is::<gtk::MenuButton>());
        let a_button =
            (widget.is::<gtk::Button>() || widget.is::<gtk::MenuButton>()) && !inside_a_menu_button;
        if a_button {
            let text = shows_text(widget);
            if !text {
                if !is_named(widget) {
                    fault(widget, "an icon and no accessible name".into());
                }
                if let Some(menu) = widget.downcast_ref::<gtk::MenuButton>() {
                    if let Some(inner) = menu.first_child() {
                        if !is_named(&inner) {
                            fault(&inner, "the toggle inside has no accessible name".into());
                        }
                    }
                }
                match tooltip_of(widget) {
                    None => fault(widget, "an icon and no tooltip".into()),
                    Some(tip) => {
                        if let Some(id) = action_of(widget) {
                            let names = [id.name(false), id.name(true)];
                            let expected: Vec<String> = [false, true]
                                .into_iter()
                                .map(|other| match id.shortcut_label() {
                                    Some(keys) => format!("{} {keys}", id.name(other)),
                                    None => id.name(other),
                                })
                                .collect();
                            if !expected.contains(&tip) {
                                fault(
                                    widget,
                                    format!("its tooltip is \"{tip}\", and its action says {names:?} and {:?}", id.shortcut_label()),
                                );
                            }
                        }
                    }
                }
            }
        }
        if let Some(tip) = tooltip_of(widget) {
            if let Some(what) = tooltip_fault(&tip) {
                fault(widget, what);
            }
        }
        // A field.
        let field = widget.is::<gtk::Editable>() && !widget.is::<gtk::Text>()
            || widget.is::<gtk::Switch>()
            || widget.is::<gtk::DropDown>()
            || widget.is::<gtk::Scale>()
            || widget.is::<gtk::SpinButton>();
        let inside_a_row = widget
            .ancestor(adw::PreferencesRow::static_type())
            .and_then(|row| row.downcast::<adw::PreferencesRow>().ok());
        if field {
            match inside_a_row {
                Some(row) if !row.title().is_empty() => {}
                _ if is_named(widget) => {}
                _ => fault(widget, "a field with no label".into()),
            }
        }
        // A text that is the inside of a field is the field's.
        if widget.is::<gtk::Text>()
            && widget.ancestor(gtk::Editable::static_type()).is_none()
            && !is_named(widget)
        {
            fault(widget, "a text with no label".into());
        }
        if let Some(check) = widget.downcast_ref::<gtk::CheckButton>() {
            let labelled = check.label().is_some_and(|label| !label.is_empty())
                || shows_text(widget)
                || is_named(widget);
            if !labelled {
                fault(widget, "a check button with no label".into());
            }
        }
    }
    faults
}

fn report(faults: Vec<String>) {
    let mut unique = faults;
    unique.sort();
    unique.dedup();
    assert!(
        unique.is_empty(),
        "{} fault(s):\n{}",
        unique.len(),
        unique.join("\n")
    );
}

/// The tree of the window, and of the dialog that is over it, in a state.
fn look(stage: &Stage, scene: &str, faults: &mut Vec<String>) {
    faults.extend(faults_under(stage.window.upcast_ref(), scene));
    if let Some(dialog) = stage.window.visible_dialog() {
        faults.extend(faults_under(dialog.upcast_ref(), scene));
    }
}

/// Opens what an action opens, looks, and closes it with Esc.
fn look_at_what_opens(stage: &Stage, id: Id, faults: &mut Vec<String>) {
    stage.shell.send_input(Msg::Action(id));
    stage.rest();
    assert!(
        stage.window.visible_dialog().is_some()
            || collect_all_descendants(&stage.window)
                .iter()
                .any(|widget| widget.is::<gtk::Popover>() && widget.is_mapped()),
        "{id:?} opens something"
    );
    look(stage, &format!("{id:?} open"), faults);
    stage.key(gtk::gdk::Key::Escape, super::stage_tests::NONE);
    stage.rest();
}

/// Goes to a section by the sidebar, and waits for its list.
fn go_to(stage: &Stage, view: View) {
    stage
        .shell
        .model()
        .sections
        .emit(sections::Input::Select(view));
    stage.rest();
    stage.rest();
}

/// Opens a dialog of the folders or of the tags by the menu of a row, looks
/// at it, and closes it.
fn look_at_the_menu_of(stage: &Stage, view: View, id: Id, faults: &mut Vec<String>) {
    stage
        .shell
        .send_input(Msg::Sections(sections::Output::MenuOpened(view)));
    stage.shell.process_events();
    look_at_what_opens(stage, id, faults);
    stage
        .shell
        .send_input(Msg::Sections(sections::Output::MenuOpened(INBOX)));
    stage.rest();
}

fn the_names_at(width: Width) {
    let stage = Stage::with(width, Some(connected()));
    let mut faults = Vec::new();
    look(&stage, "Inbox, nothing open", &mut faults);
    stage.open_article(stage.plain);
    look(&stage, "an article open", &mut faults);
    // More Actions has no key: it is reached with the keyboard on its button.
    stage.menu_button("view-more-symbolic").popup();
    stage.rest();
    look(&stage, "More Actions open", &mut faults);
    stage.key(gtk::gdk::Key::Escape, super::stage_tests::NONE);
    stage.rest();
    for id in [
        Id::MainMenu,
        Id::SaveArticle,
        Id::EditTags,
        Id::MoveToFolder,
        Id::KeyboardShortcuts,
        Id::About,
        Id::Preferences,
        Id::NewFolder,
    ] {
        look_at_what_opens(&stage, id, &mut faults);
    }
    let (work, garden) = (stage.work_folder, stage.garden);
    look_at_the_menu_of(&stage, View::Folder(work), Id::RenameFolder, &mut faults);
    look_at_the_menu_of(&stage, View::Tag(garden), Id::RenameTag, &mut faults);
    stage.shell.send_input(Msg::Action(Id::Search));
    stage.rest();
    look(&stage, "the search open", &mut faults);
    stage.search_entry().set_text("slow");
    stage.wait("the results", |it| it.titles().len() == 2);
    look(&stage, "the results of a search", &mut faults);
    stage
        .search_entry()
        .set_text("no such thing in the library");
    stage.rest();
    look(&stage, "a search with no results", &mut faults);
    stage.key(gtk::gdk::Key::Escape, super::stage_tests::NONE);
    stage.rest();
    for (name, view) in [
        ("Favorites", View::Liked),
        ("the Archive", View::Archive),
        ("a folder", View::Folder(work)),
        ("a tag", View::Tag(garden)),
        ("a tag with no articles", View::Tag(stage.unused)),
    ] {
        go_to(&stage, view);
        look(&stage, name, &mut faults);
    }
    for (id, area) in [
        (Id::AreaDiscover, Area::Discover),
        (Id::AreaDocuments, Area::Documents),
        (Id::AreaBooks, Area::Books),
    ] {
        stage.shell.send_input(Msg::Action(id));
        stage.rest();
        stage.rest();
        look(&stage, &format!("{area:?}"), &mut faults);
    }
    // Delete Folder asks nothing: a toast with Undo says it.
    stage
        .shell
        .send_input(Msg::Sections(sections::Output::MenuOpened(View::Folder(
            work,
        ))));
    stage.shell.send_input(Msg::Action(Id::DeleteFolder));
    stage.wait("the toast", |it| it.shell.model().showing.is_some());
    look(&stage, "a toast with Undo", &mut faults);
    report(faults);
}

/// Every state of the sync that has its own words, buttons or banner.
fn the_states_of_the_sync() -> Vec<(&'static str, Option<Status>)> {
    let connected_with = |token, sync, network, problem, activity, waiting| Status {
        account: Account::Connected {
            username: Some("someone".into()),
            sync,
            last_sync: Some(jiff::Timestamp::from_second(1_700_000_000).expect("a time")),
            token,
        },
        activity,
        network,
        waiting,
        problem,
    };
    let working = |network, problem, activity, waiting| {
        connected_with(Token::Working, true, network, problem, activity, waiting)
    };
    vec![
        ("no account", None),
        (
            "the sync is off",
            Some(connected_with(
                Token::Working,
                false,
                Network::Online,
                None,
                Activity::Idle,
                0,
            )),
        ),
        (
            "a token that stopped",
            Some(connected_with(
                Token::Refused,
                true,
                Network::Online,
                Some(Problem::TokenRefused),
                Activity::Idle,
                2,
            )),
        ),
        (
            "a keyring that cannot be read",
            Some(connected_with(
                Token::Unreadable(SecretError::Locked),
                true,
                Network::Online,
                None,
                Activity::Idle,
                0,
            )),
        ),
        (
            "no network",
            Some(working(
                Network::Offline,
                Some(Problem::Offline),
                Activity::Idle,
                3,
            )),
        ),
        (
            "receiving",
            Some(working(
                Network::Online,
                None,
                Activity::Receiving { read: 3, total: 40 },
                0,
            )),
        ),
        (
            "a server that fails",
            Some(working(
                Network::Online,
                Some(Problem::ServerFailing),
                Activity::Idle,
                0,
            )),
        ),
        (
            "a connection that was closed",
            Some(Status {
                account: Account::Disconnected {
                    username: Some("someone".into()),
                    waiting: 2,
                },
                ..Status::nothing()
            }),
        ),
    ]
}

fn the_names_in_the_states_of_the_sync(width: Width) {
    let mut faults = Vec::new();
    for (name, status) in the_states_of_the_sync() {
        let stage = Stage::with(width, status);
        look(&stage, name, &mut faults);
        stage.shell.send_input(Msg::ShowPage(Page::Sections));
        stage.rest();
        look(&stage, &format!("{name}, the sections"), &mut faults);
        for id in [
            Id::SaveArticle,
            Id::Preferences,
            Id::ConnectInstapaper,
            Id::ConnectInstapaperAgain,
        ] {
            stage.shell.send_input(Msg::Action(id));
            stage.rest();
            look(&stage, &format!("{name}, {id:?}"), &mut faults);
            stage.key(gtk::gdk::Key::Escape, super::stage_tests::NONE);
            stage.rest();
        }
    }
    report(faults);
}

/// Each article of the sample on the page, with the sync online and offline:
/// the reader's own states (no text, not downloaded, finished).
fn the_names_in_every_article(width: Width) {
    let mut faults = Vec::new();
    for (name, status) in [("online", connected()), ("offline", offline())] {
        let stage = Stage::with(width, Some(status));
        for (view, item, title) in stage.articles.clone() {
            stage.shell.send_input(Msg::GoTo { view, item });
            stage.wait(&format!("{title} to be open"), |it| it.open() == Some(item));
            stage.rest();
            if stage.shell.model().layout == Layout::Pages {
                stage.shell.send_input(Msg::ShowPage(Page::Reader));
            }
            stage.rest();
            look(&stage, &format!("{name}, {title}"), &mut faults);
        }
    }
    report(faults);
}

#[gtk::test]
fn the_names_in_every_article_wide() {
    the_names_in_every_article(Width::Wide);
}

#[gtk::test]
fn the_names_in_every_article_narrow() {
    the_names_in_every_article(Width::Narrow);
}

#[gtk::test]
fn the_names_in_the_states_of_the_sync_wide() {
    the_names_in_the_states_of_the_sync(Width::Wide);
}

#[gtk::test]
fn the_names_in_the_states_of_the_sync_narrow() {
    the_names_in_the_states_of_the_sync(Width::Narrow);
}

#[gtk::test]
fn the_names_of_the_window_wide() {
    the_names_at(Width::Wide);
}

#[gtk::test]
fn the_names_of_the_window_medium() {
    the_names_at(Width::Medium);
}

#[gtk::test]
fn the_names_of_the_window_narrow() {
    the_names_at(Width::Narrow);
}

/// The walk is only worth what it notices: each fault that it is for, made on
/// purpose.
#[gtk::test]
fn the_walk_notices_a_name_a_tooltip_a_label_and_a_key_that_are_missing_or_wrong() {
    crate::testing::display::start_application();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);

    let nameless = gtk::Button::from_icon_name("edit-find-symbolic");
    nameless.set_tooltip_text(Some("Search"));
    let untipped = gtk::Button::from_icon_name("edit-find-symbolic");
    untipped.update_property(&[gtk::accessible::Property::Label("Search")]);
    let misquoted = gtk::Button::from_icon_name("edit-find-symbolic");
    misquoted.update_property(&[gtk::accessible::Property::Label("Search")]);
    misquoted.set_tooltip_markup(Some("Search <span alpha=\"60%\">Ctrl+K</span>"));
    let keyless = gtk::Button::from_icon_name("edit-find-symbolic");
    keyless.update_property(&[gtk::accessible::Property::Label("Search")]);
    keyless.set_tooltip_text(Some("Search"));
    keyless.set_action_name(Some(&Id::Search.detailed_name()));
    let unlabelled = gtk::Entry::new();
    unlabelled.set_placeholder_text(Some("Link"));
    let good = gtk::Button::from_icon_name("edit-find-symbolic");
    good.update_property(&[gtk::accessible::Property::Label("Search")]);
    good.set_tooltip_markup(Some(&Id::Search.tooltip_markup(false)));
    good.set_action_name(Some(&Id::Search.detailed_name()));
    let labelled = gtk::Entry::new();
    labelled.update_property(&[gtk::accessible::Property::Label("Link")]);
    for widget in [
        nameless.upcast_ref::<gtk::Widget>(),
        untipped.upcast_ref(),
        misquoted.upcast_ref(),
        keyless.upcast_ref(),
        unlabelled.upcast_ref(),
        good.upcast_ref(),
        labelled.upcast_ref(),
    ] {
        row.append(widget);
    }

    let faults = faults_under(row.upcast_ref(), "made on purpose");

    for what in [
        "an icon and no accessible name",
        "an icon and no tooltip",
        "names \"Ctrl+K\"",
        "leaves out its key",
        "its tooltip is",
        "a field with no label",
    ] {
        assert!(
            faults.iter().any(|fault| fault.contains(what)),
            "{what}: {faults:#?}"
        );
    }
    // And what is right is left alone.
    assert_eq!(
        faults_under(good.upcast_ref(), "right"),
        Vec::<String>::new()
    );
    assert_eq!(
        faults_under(labelled.upcast_ref(), "right"),
        Vec::<String>::new()
    );
}
