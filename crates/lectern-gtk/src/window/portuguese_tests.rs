// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The app in Portuguese (TAR-077, part C): a picture of every screen at the
//! narrow width, and of the main window at the wide one, in
//! `_build/pictures-077/`, to be looked at. The catalog of the repository is
//! compiled into `_build/locale/` by hand (`msgfmt -o
//! _build/locale/pt_BR/LC_MESSAGES/lectern.mo po/pt_BR.po`, inside the SDK):
//! without it these tests have nothing to do and pass.

use std::path::{Path, PathBuf};

use gtk::gdk::Key;
use lectern_core::facade::notice::{Change, Notice as SyncNotice, Reason};
use lectern_core::facade::state::{Account, Status, Token};
use lectern_core::facade::Event;
use relm4::gtk;

use super::stage_tests::{connected, offline, Stage, Width, NONE};
use super::*;
use crate::testing::display::{draw_content, wait_for_frames, Look};
use crate::testing::picture;
use crate::testing::widget_inspection::collect_all_descendants;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Turns the app into Portuguese, when the run asks for it and the catalog is
/// compiled.
///
/// The environment of a test cannot be changed from inside it (no `unsafe`),
/// and the sandbox has no `pt_BR` locale, so the run asks for a locale that the
/// SDK has, `en_GB.utf8`, whose language list is `en_GB:en`, and the catalog of
/// `pt_BR` is compiled as if it were `en_GB`:
///
/// ```text
/// msgfmt -o _build/locale/en_GB/LC_MESSAGES/lectern.mo po/pt_BR.po
/// make test TEST_ARGS="-p lectern-gtk window::portuguese_tests \
///     --config 'env.LC_ALL=\"en_GB.utf8\"'"
/// ```
///
/// What the toolkit says by itself stays in English. Without the two, the tests
/// do nothing and pass.
fn in_portuguese() -> bool {
    let locale = root().join("_build/locale");
    if std::env::var("LC_ALL").as_deref() != Ok("en_GB.utf8")
        || !locale.join("en_GB/LC_MESSAGES/lectern.mo").is_file()
    {
        return false;
    }
    crate::testing::display::start_application();
    gettextrs::bindtextdomain("lectern", locale).expect("the catalog is found");
    gettextrs::bind_textdomain_codeset("lectern", "UTF-8").expect("the codeset");
    gettextrs::textdomain("lectern").expect("the domain");
    true
}

/// Writes the picture of `widget` as `_build/pictures-077/<name>.png`.
fn shoot(widget: &impl IsA<gtk::Widget>, name: &str) {
    let dir = root().join("_build/pictures-077");
    std::fs::create_dir_all(&dir).expect("the folder");
    picture::save(widget, &format!("../pictures-077/{name}"));
}

/// What a scene needs: the window, and a way to look at it.
struct Scene<'a> {
    stage: &'a Stage,
    width: &'static str,
}

impl Scene<'_> {
    fn window(&self, name: &str) {
        draw_content(&self.stage.window, true);
        self.stage.rest();
        wait_for_frames(&self.stage.window, 3);
        shoot(&self.stage.window, &format!("pt-{}-{name}", self.width));
    }

    /// A popover that is open, on its own.
    fn popover(&self, name: &str) {
        draw_content(&self.stage.window, true);
        self.stage.rest();
        let popover = collect_all_descendants(&self.stage.window)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Popover>().ok())
            .find(gtk::prelude::WidgetExt::is_mapped)
            .expect("a popover is open");
        wait_for_frames(&popover, 3);
        shoot(&popover, &format!("pt-{}-{name}", self.width));
        // And over the window, where it sits.
        self.window(&format!("{name}-in-the-window"));
    }

    fn escape(&self) {
        self.stage.key(Key::Escape, NONE);
        self.stage.rest();
    }

    fn act(&self, id: Id) {
        self.stage.shell.send_input(Msg::Action(id));
        self.stage.rest();
    }
}

fn the_narrow_window_in_portuguese(status: Option<Status>, tag: &str) {
    if !in_portuguese() {
        return;
    }
    Look::Light.apply();
    let stage = Stage::with(Width::Narrow, status);
    let scene = Scene {
        stage: &stage,
        width: "narrow",
    };
    let show = |page| {
        stage.shell.send_input(Msg::ShowPage(page));
        stage.rest();
    };
    let name = |what: &str| format!("{what}-{tag}");

    show(Page::Sections);
    scene.window(&name("sections"));
    show(Page::List);
    scene.window(&name("list"));

    scene.act(Id::MainMenu);
    scene.popover(&name("main-menu"));
    scene.escape();
    scene.act(Id::SaveArticle);
    scene.popover(&name("save"));
    scene.escape();
    scene.act(Id::KeyboardShortcuts);
    scene.window(&name("shortcuts"));
    scene.escape();
    scene.act(Id::About);
    scene.window(&name("about"));
    scene.escape();
    scene.act(Id::Preferences);
    scene.window(&name("preferences"));
    scene.act(Id::ConnectInstapaper);
    scene.window(&name("connect"));
    scene.escape();
    scene.escape();
    scene.act(Id::NewFolder);
    scene.window(&name("new-folder"));
    scene.escape();

    scene.act(Id::Search);
    stage.search_entry().set_text("slow");
    stage.wait("the results", |it| it.titles().len() == 2);
    scene.window(&name("search"));
    stage.search_entry().set_text("nothing like this");
    stage.wait("no results", |it| it.titles().is_empty());
    scene.window(&name("search-empty"));
    scene.escape();

    for (what, view) in [
        ("favorites", View::Liked),
        ("archive", View::Archive),
        ("folder", View::Folder(stage.work_folder)),
        ("tag", View::Tag(stage.garden)),
        ("tag-empty", View::Tag(stage.unused)),
    ] {
        stage
            .shell
            .model()
            .sections
            .emit(sections::Input::Select(view));
        stage.rest();
        scene.window(&name(what));
    }
    for (what, id) in [
        ("discover", Id::AreaDiscover),
        ("documents", Id::AreaDocuments),
        ("books", Id::AreaBooks),
    ] {
        scene.act(id);
        stage.rest();
        scene.window(&name(what));
    }
    scene.act(Id::AreaToRead);
}

fn the_article_in_portuguese(status: Option<Status>, tag: &str) {
    if !in_portuguese() {
        return;
    }
    Look::Light.apply();
    let stage = Stage::with(Width::Narrow, status);
    let scene = Scene {
        stage: &stage,
        width: "narrow",
    };
    let name = |what: &str| format!("{what}-{tag}");
    for (view, item, title) in stage.articles.clone() {
        stage.shell.send_input(Msg::GoTo { view, item });
        stage.wait("the article", |it| it.open() == Some(item));
        stage.rest();
        stage.shell.send_input(Msg::ShowPage(Page::Reader));
        stage.rest();
        let short: String = title
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(14)
            .collect();
        scene.window(&name(&format!("article-{short}")));
    }
    stage.open_article(stage.plain);
    scene.act(Id::EditTags);
    scene.popover(&name("tags"));
    scene.escape();
    let more = stage.menu_button("view-more-symbolic");
    more.popup();
    scene.popover(&name("more"));
    scene.escape();
    scene.act(Id::MoveToFolder);
    scene.popover(&name("move"));
    scene.escape();
    // The toast of an action with Undo.
    stage.key(Key::a, NONE);
    stage.wait("the toast", |it| it.shell.model().showing.is_some());
    scene.window(&name("toast-undo"));
}

/// What the sync tells by a toast, one window for each as only one is shown at a
/// time.
#[gtk::test]
fn the_notices_of_the_sync_in_portuguese() {
    if !in_portuguese() {
        return;
    }
    Look::Light.apply();
    let reason = Reason::NotAccepted;
    let notices = [
        (
            "refused-save",
            SyncNotice::Refused {
                change: Change::Save,
                item: None,
                reason,
            },
        ),
        (
            "refused-move",
            SyncNotice::Refused {
                change: Change::Move,
                item: None,
                reason,
            },
        ),
        (
            "refused-delete",
            SyncNotice::Refused {
                change: Change::Delete,
                item: None,
                reason,
            },
        ),
        (
            "refused-tag",
            SyncNotice::Refused {
                change: Change::AddTag,
                item: None,
                reason,
            },
        ),
        (
            "refused-folder",
            SyncNotice::Refused {
                change: Change::CreateFolder,
                item: None,
                reason,
            },
        ),
        ("unreadable", SyncNotice::Unreadable),
    ];
    for (what, notice) in notices {
        for (width, name) in [(Width::Narrow, "narrow"), (Width::Wide, "wide")] {
            let stage = Stage::with(width, Some(connected()));
            let scene = Scene {
                stage: &stage,
                width: name,
            };
            stage.shell.send_input(Msg::Core(Event::Notice(notice)));
            stage.wait("the toast", |it| it.shell.model().showing.is_some());
            scene.window(&format!("notice-{what}"));
        }
    }
}

#[gtk::test]
fn the_screens_in_portuguese_with_an_account() {
    the_narrow_window_in_portuguese(Some(connected()), "account");
}

#[gtk::test]
fn the_screens_in_portuguese_with_no_account() {
    the_narrow_window_in_portuguese(None, "none");
}

#[gtk::test]
fn the_screens_in_portuguese_with_no_network() {
    the_narrow_window_in_portuguese(Some(offline()), "offline");
}

#[gtk::test]
fn the_screens_in_portuguese_with_a_token_that_stopped() {
    let mut status = connected();
    status.account = Account::Connected {
        username: Some("someone".into()),
        sync: true,
        last_sync: None,
        token: Token::Refused,
    };
    the_narrow_window_in_portuguese(Some(status), "token");
}

#[gtk::test]
fn the_articles_in_portuguese() {
    the_article_in_portuguese(Some(connected()), "online");
}

#[gtk::test]
fn the_articles_in_portuguese_with_no_network() {
    the_article_in_portuguese(Some(offline()), "offline");
}

#[gtk::test]
fn the_wide_window_in_portuguese() {
    if !in_portuguese() {
        return;
    }
    Look::Light.apply();
    let stage = Stage::with(Width::Wide, Some(connected()));
    let scene = Scene {
        stage: &stage,
        width: "wide",
    };
    scene.window("inbox");
    stage.open_article(stage.plain);
    scene.window("article");
}
