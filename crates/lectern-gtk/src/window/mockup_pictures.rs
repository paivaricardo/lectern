// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! TAR-077, part A: the whole window, with the real screens and the library of
//! the approved mockup (`Fixture::with_mockup_library`), in the state, the size
//! and the style of each approved picture of `design/screenshots/shell/`. A
//! picture is `_build/pictures/p077-<name of the approved one>.png`, and the
//! lead images of the rows come from `_build/mockup-art/` (the drawings of the
//! mockup, made once by the headless Firefox; a row has a flat tile without
//! them).
//!
//! They are not in git, and they assert one thing: that the picture is not
//! blank. What differs is for the eyes and for `plans/TAR-077-a.md`. So only
//! three run with the suite, the whole window at its widest and at its
//! narrowest and the Preferences over it, to keep the scene working; the rest
//! are made on request:
//! `make test TEST_ARGS='-p lectern-gtk mockup_pictures -- --ignored'`.

mod preferences;
mod store;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use lectern_core::content::images::CachedImage;
use lectern_core::facade::state::{Account, Activity, Network, Status, Token};
use relm4::{adw, gtk};

use super::tests::window_of;
use super::*;
use crate::contract::{Area, Destination, ItemId, Page, View};
use crate::testing::display::{
    draw_content, resize, run_for, settle_at_most, wait_for_frames, wait_until, Look,
};
use crate::testing::fixture::mockup;
use crate::testing::fixture::Fixture;
use crate::testing::picture::{self, Shot, MEDIUM, NARROW, WIDE};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_all_descendants_by_type,
};
use crate::testing::ComponentTester;

/// The status of an account that is connected and in sync, as the mockup says
/// ("Synced with Instapaper, 2 minutes ago").
fn in_sync() -> Status {
    Status {
        account: Account::Connected {
            username: None,
            sync: true,
            last_sync: Some(Timestamp::now() - SignedDuration::from_mins(2)),
            token: Token::Working,
        },
        activity: Activity::Idle,
        network: Network::Online,
        waiting: 0,
        problem: None,
    }
}

/// An account that is connected, with `change` made to its status.
fn status_with(change: impl FnOnce(&mut Status)) -> Status {
    let mut status = in_sync();
    change(&mut status);
    status
}

/// The window on a library.
struct Scene {
    shell: ComponentTester<Window>,
    window: adw::ApplicationWindow,
    script: Arc<Script>,
    rows: Vec<lectern_core::facade::row::Row>,
}

fn art_folder() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_build/mockup-art")
}

impl Scene {
    /// The window on the library of the mockup, on Inbox, with an account in
    /// sync.
    fn new() -> Self {
        Self::on(Fixture::with_mockup_library(), in_sync(), |_, _| {
            crate::contract::INBOX
        })
    }

    /// The window on `fixture`, with `status`, on the section that `prepare`
    /// answers after it has put the library as the picture wants it.
    fn on(
        fixture: Fixture,
        status: Status,
        prepare: impl FnOnce(&Fixture, &AppCore) -> View,
    ) -> Self {
        Self::sized(WIDE, fixture, status, prepare)
    }

    /// The same, in a window of `shot`'s size from the start.
    fn sized(
        shot: Shot,
        fixture: Fixture,
        status: Status,
        prepare: impl FnOnce(&Fixture, &AppCore) -> View,
    ) -> Self {
        let core = fixture.core();
        let view = prepare(&fixture, &core);
        let rows = fixture.rows();
        let (door, script) = fixture.scripted();
        forward_to_the_real_core(&script, &core);
        *script.status.lock().expect("a lock") = Some(status);
        script.on.image.answer_with(|address| {
            let name = address
                .rsplit('/')
                .next()
                .and_then(|file| file.strip_suffix(".png"))
                .unwrap_or_default();
            let path = art_folder().join(format!("{name}.png"));
            Ok(path.is_file().then_some(CachedImage {
                path,
                media_type: "image/png",
            }))
        });
        let shell = super::tests::open_in(door, fixture, view);
        let window = window_of(&shell);
        draw_content(&window, true);
        resize(&window, shot.width, shot.height);
        Self {
            shell,
            window,
            script,
            rows,
        }
    }

    fn id_of(&self, title: &str) -> ItemId {
        self.rows
            .iter()
            .find(|row| row.item.title.as_deref() == Some(title))
            .unwrap_or_else(|| panic!("no article {title}"))
            .item
            .id
    }

    /// Opens an article in the reader.
    fn open_article(&self, title: &str) {
        self.shell
            .model()
            .list
            .emit(list::Input::Select(self.id_of(title)));
    }

    fn titles(&self) -> Vec<String> {
        find_all_descendants_by_css_class(self.shell.model().list.widget(), "list-title")
            .into_iter()
            .filter_map(|title| title.downcast::<gtk::Label>().ok())
            .map(|title| title.label().to_string())
            .collect()
    }

    /// Waits for the rows.
    fn wait_for_the_list(&self) {
        wait_until("the rows", || {
            self.shell.process_events();
            !self.titles().is_empty()
        });
        self.quiet();
    }

    fn wait_for_the_article(&self) {
        wait_until("the article", || {
            self.shell.process_events();
            self.shell.model().item.is_some()
        });
        // The page says where it is: it is drawn, with its style.
        wait_until("the page of the article to be drawn", || {
            self.shell.process_events();
            self.shell.model().reader.model().place().is_some()
        });
        // The thumbnails come by the loop.
        run_for(Duration::from_millis(400));
        wait_for_frames(&self.window, 3);
    }

    fn quiet(&self) {
        settle_at_most(Duration::from_millis(500));
        run_for(Duration::from_millis(400));
        self.shell.process_events();
    }

    fn at(&self, shot: Shot) {
        resize(&self.window, shot.width, shot.height);
        self.quiet();
    }

    /// The window opens the article of the mockup.
    fn reading(&self) {
        self.wait_for_the_list();
        self.open_article(mockup::OPEN);
        self.wait_for_the_article();
        self.quiet();
    }

    /// Scrolls the article, from 0 to 1.
    fn scroll_article(&self, fraction: f64) {
        let reader = self.shell.model().reader.widget().clone();
        let scrolled = find_all_descendants_by_type::<gtk::ScrolledWindow>(&reader)
            .into_iter()
            .max_by(|a, b| a.vadjustment().upper().total_cmp(&b.vadjustment().upper()))
            .expect("a scrolled window");
        let adjustment = scrolled.vadjustment();
        adjustment.set_value(fraction * (adjustment.upper() - adjustment.page_size()));
        self.quiet();
    }

    /// Takes the window as it is, in each of `looks`: `p077-<name>-<look>`.
    fn shoot(&self, name: &str, looks: &[Look]) {
        for look in looks {
            look.apply();
            wait_for_frames(&self.window, 3);
            let name = format!("p077-{name}-{}", look.name());
            let picture = picture::save(&self.window, &name);
            assert!(picture.colors > 5, "{name}: a blank picture");
        }
    }
}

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
    let core = real();
    on.search
        .answer_with(move |(scope, typed)| now(core.search(*scope, typed.clone())));
    let core = real();
    on.search_page.answer_with(move |(search, start, limit)| {
        now(core.search_page(search.clone(), *start, *limit))
    });
}

fn now<T>(answer: impl std::future::Future<Output = T>) -> T {
    relm4::tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime")
        .block_on(answer)
}

const BOTH: [Look; 2] = [Look::Light, Look::Dark];
const LIGHT: [Look; 1] = [Look::Light];
const DARK: [Look; 1] = [Look::Dark];

#[gtk::test]
fn shell_wide() {
    let scene = Scene::new();
    scene.reading();
    scene.shoot("shell-wide", &BOTH);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_medium() {
    let scene = Scene::new();
    scene.reading();
    scene.at(MEDIUM);
    scene.shoot("shell-medium", &LIGHT);
    scene
        .shell
        .model()
        .layouts
        .outer_split
        .set_show_sidebar(true);
    scene.quiet();
    scene.shoot("shell-medium-sidebar", &DARK);
}

#[gtk::test]
fn shell_narrow_pages() {
    let scene = Scene::new();
    scene.reading();
    scene.at(NARROW);
    for (name, page) in [
        ("shell-narrow-sections", Page::Sections),
        ("shell-narrow-list", Page::List),
    ] {
        scene.shell.send_input(Msg::ShowPage(page));
        scene.quiet();
        scene.shoot(name, &BOTH);
    }
    scene.shell.send_input(Msg::ShowPage(Page::Reader));
    scene.quiet();
    scene.shoot("shell-narrow-reader", &LIGHT);
    scene.scroll_article(0.3);
    scene.shoot("shell-narrow-reader", &DARK);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_narrow_with_the_three_buttons() {
    let scene = Scene::new();
    scene.reading();
    scene.at(NARROW);
    let settings = gtk::Settings::default().expect("settings");
    settings.set_gtk_decoration_layout(Some(":minimize,maximize,close"));
    scene.shell.send_input(Msg::ShowPage(Page::List));
    scene.quiet();
    scene.shoot("shell-narrow-buttons-list", &LIGHT);
    scene.shell.send_input(Msg::ShowPage(Page::Reader));
    scene.quiet();
    scene.shoot("shell-narrow-buttons-reader", &DARK);
    settings.set_gtk_decoration_layout(Some(":close"));
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_empty_first_run() {
    let scene = Scene::on(Fixture::new(), Status::nothing(), |_, _| {
        crate::contract::INBOX
    });
    scene.quiet();
    scene.shoot("shell-empty", &LIGHT);
}

/// Each section after its last article left, as the mockup's `emptied=`.
#[gtk::test]
#[ignore = "a picture on request"]
fn shell_empty_sections() {
    let scene = Scene::on(
        Fixture::with_mockup_library(),
        in_sync(),
        |fixture, core| {
            for row in fixture
                .rows()
                .iter()
                .filter(|row| !row.item.archived && row.folder.is_none())
            {
                fixture
                    .run(core.move_to(row.item.id, Destination::Archive))
                    .expect("moved");
            }
            crate::contract::INBOX
        },
    );
    scene.quiet();
    scene.shoot("shell-empty-inbox", &LIGHT);
    drop(scene);

    let scene = Scene::on(
        Fixture::with_mockup_library(),
        in_sync(),
        |fixture, core| {
            for row in fixture.rows().iter().filter(|row| row.item.liked) {
                fixture
                    .run(core.set_liked(row.item.id, false))
                    .expect("liked");
            }
            View::Liked
        },
    );
    scene.quiet();
    scene.shoot("shell-empty-favorites", &DARK);
    drop(scene);

    let scene = Scene::on(
        Fixture::with_mockup_library(),
        in_sync(),
        |fixture, core| {
            for row in fixture.rows().iter().filter(|row| row.item.archived) {
                fixture
                    .run(core.move_to(row.item.id, Destination::Inbox))
                    .expect("moved");
            }
            View::Archive
        },
    );
    scene.quiet();
    scene.shoot("shell-empty-archive", &LIGHT);
    drop(scene);

    let scene = Scene::on(Fixture::with_mockup_library(), in_sync(), |fixture, _| {
        View::Folder(fixture.folder(mockup::SOMEDAY).id)
    });
    scene.quiet();
    scene.shoot("shell-empty-folder", &DARK);
    drop(scene);

    let scene = Scene::on(
        Fixture::with_mockup_library(),
        in_sync(),
        |fixture, core| {
            let name = lectern_core::facade::input::Name::new("reading").expect("a name");
            let tag = fixture.run(core.create_tag(name)).expect("a tag");
            View::Tag(tag.id)
        },
    );
    scene.quiet();
    scene.shoot("shell-empty-tag", &DARK);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_the_areas_that_come_later() {
    for (area, name, looks) in [
        (Area::Discover, "shell-discover", LIGHT),
        (Area::Documents, "shell-documents", DARK),
        (Area::Books, "shell-books", LIGHT),
    ] {
        let scene = Scene::new();
        scene.wait_for_the_list();
        scene
            .shell
            .model()
            .sections
            .emit(crate::sections::Input::Area(area));
        scene.quiet();
        scene.shoot(name, &looks);
    }
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_archive_offline() {
    let scene = Scene::on(
        Fixture::with_mockup_library(),
        status_with(|status| status.network = Network::Offline),
        |_, _| View::Archive,
    );
    scene.wait_for_the_list();
    scene.open_article("Walking the Old Post Roads");
    scene.wait_for_the_article();
    scene.shoot("shell-archive-offline", &LIGHT);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_expired_token() {
    let expired = status_with(|status| {
        if let Account::Connected { token, .. } = &mut status.account {
            *token = Token::Refused;
        }
        status.waiting = 5;
    });
    let scene = Scene::on(Fixture::with_mockup_library(), expired, |_, _| {
        crate::contract::INBOX
    });
    scene.reading();
    scene.shoot("shell-token", &LIGHT);
    scene.at(NARROW);
    scene.shell.send_input(Msg::ShowPage(Page::Sections));
    scene.quiet();
    scene.shoot("shell-narrow-token", &DARK);
}

// --- The popovers ------------------------------------------------------------------
//
// A popover is a surface of its own: the picture of the window does not hold
// it. It is photographed by itself (`-pop0`) with the place it has in the window
// (`-pop0.txt`, "x y"), and the pictures are put together outside the tests.

impl Scene {
    /// The popovers that are open and drawn.
    fn open_popovers(&self) -> Vec<gtk::Popover> {
        find_all_descendants_by_type::<gtk::Popover>(&self.window)
            .into_iter()
            .filter(|popover| popover.is_mapped() && popover.width() > 0)
            .collect()
    }

    /// The window and the open popovers, as `p077-<name>-<look>[-popN]`.
    fn shoot_open(&self, name: &str, looks: &[Look]) {
        for look in looks {
            look.apply();
            wait_for_frames(&self.window, 3);
            let popovers = self.open_popovers();
            assert!(!popovers.is_empty(), "{name}: no popover is open");
            for popover in &popovers {
                wait_for_frames(popover, 3);
            }
            self.shoot(name, &[*look]);
            for (at, popover) in popovers.iter().enumerate() {
                let file = format!("p077-{name}-{}-pop{at}", look.name());
                let picture = picture::save(popover, &file);
                assert!(picture.colors > 3, "{file}: a blank picture");
                let place = popover
                    .surface()
                    .and_then(|surface| surface.downcast::<gtk::gdk::Popup>().ok())
                    .map_or((0, 0), |popup| (popup.position_x(), popup.position_y()));
                std::fs::write(
                    picture::pictures_dir().join(format!("{file}.txt")),
                    format!("{} {}\n", place.0, place.1),
                )
                .expect("the place is written");
            }
        }
    }

    fn close_popovers(&self) {
        for popover in self.open_popovers() {
            popover.popdown();
        }
        wait_for_frames(&self.window, 2);
    }

    /// The button of the headers with this icon.
    fn menu_button(&self, icon: &str) -> gtk::MenuButton {
        find_all_descendants_by_type::<gtk::MenuButton>(&self.window)
            .into_iter()
            .find(|button| button.icon_name().as_deref() == Some(icon))
            .unwrap_or_else(|| panic!("the button {icon}"))
    }

    /// Opens the menu of the folder `title` of the sidebar, as a long press.
    fn open_folder_menu(&self, title: &str) {
        let row = find_all_descendants_by_type::<gtk::ListBoxRow>(&self.window)
            .into_iter()
            .find(|row| {
                find_all_descendants_by_type::<gtk::Label>(row)
                    .iter()
                    .any(|label| label.text() == title)
            })
            .expect("the row of the folder");
        let press = row
            .observe_controllers()
            .iter::<gtk::glib::Object>()
            .filter_map(Result::ok)
            .find_map(|controller| controller.downcast::<gtk::GestureLongPress>().ok())
            .expect("a long press");
        press.emit_by_name::<()>("pressed", &[&10.0_f64, &10.0_f64]);
        wait_until("the menu", || !self.open_popovers().is_empty());
        self.quiet();
    }
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_main_menu() {
    let scene = Scene::new();
    scene.reading();
    scene.menu_button("open-menu-symbolic").popup();
    scene.quiet();
    scene.shoot_open("shell-menu", &DARK);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_save() {
    let scene = Scene::new();
    scene.reading();
    scene
        .shell
        .send_input(Msg::Action(crate::actions::catalog::Id::SaveArticle));
    wait_until("the popover", || !scene.open_popovers().is_empty());
    scene.quiet();
    scene.shoot_open("shell-save", &LIGHT);
    // With an address typed, Save is on, as the mockup draws it.
    let entry = find_all_descendants_by_type::<gtk::Entry>(&scene.window)
        .into_iter()
        .find(gtk::prelude::WidgetExt::is_mapped)
        .expect("the entry");
    entry.set_text("https://fieldnotes.example/a-post");
    scene.quiet();
    scene.shoot_open("shell-save-typed", &LIGHT);
    entry.set_text("");
    scene.quiet();
    // The arrow of the split button, open.
    let split = find_all_descendants_by_type::<adw::SplitButton>(&scene.window)
        .into_iter()
        .find(gtk::prelude::WidgetExt::is_mapped)
        .expect("the split button");
    split.popup();
    wait_until("the menu", || scene.open_popovers().len() == 2);
    scene.quiet();
    scene.shoot_open("shell-save-menu", &LIGHT);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_move_to_folder() {
    let scene = Scene::new();
    scene.reading();
    scene.menu_button("view-more-symbolic").popup();
    scene.quiet();
    scene.shoot_open("shell-more", &LIGHT);
    scene.close_popovers();
    scene
        .shell
        .send_input(Msg::Action(crate::actions::catalog::Id::MoveToFolder));
    wait_until("the folders", || !scene.open_popovers().is_empty());
    scene.quiet();
    scene.shoot_open("shell-folder-move", &LIGHT);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_folder_menus() {
    let scene = Scene::new();
    scene.wait_for_the_list();
    scene.open_folder_menu("Someday");
    scene.shoot_open("shell-folder-local", &LIGHT);
    scene.close_popovers();
    scene.open_folder_menu("Long Reads");
    scene.shoot_open("shell-folder-instapaper", &DARK);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_states() {
    let scene = Scene::on(
        Fixture::with_mockup_library(),
        status_with(|status| status.network = Network::Offline),
        |_, _| crate::contract::INBOX,
    );
    scene.reading();
    let undo = scene
        .script
        .entry(lectern_core::facade::undo::UndoKind::Move(
            crate::contract::Destination::Archive,
        ));
    scene.script.on.can_undo.answer_with(|_| true);
    scene
        .shell
        .send_input(Msg::Notice(crate::contract::Notice::with_undo(
            "Article archived",
            undo,
        )));
    scene.quiet();
    scene.shoot("shell-states", &LIGHT);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_search() {
    let scene = Scene::new();
    scene.reading();
    resize(&scene.window, 1024, 768);
    scene.quiet();
    scene
        .shell
        .send_input(Msg::Action(crate::actions::catalog::Id::Search));
    scene.quiet();
    let entry = find_all_descendants_by_type::<gtk::SearchEntry>(&scene.window)
        .into_iter()
        .find(gtk::prelude::WidgetExt::is_mapped)
        .expect("the search entry");
    entry.set_text("carvalho");
    run_for(Duration::from_millis(1500));
    scene.quiet();
    scene.shoot("shell-search", &DARK);
}

// --- The system's own settings -----------------------------------------------------
//
// Each test is a process of its own (`build-aux/shard-tests.py`), so libadwaita
// reads its debug variables when the test starts the application, and takes the
// contrast and the accent of them as it would of the system's.

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_high_contrast() {
    std::env::set_var("ADW_DEBUG_HIGH_CONTRAST", "1");
    crate::testing::display::start_application();
    assert!(adw::StyleManager::default().is_high_contrast());
    let scene = Scene::new();
    scene.reading();
    scene.shoot("shell-high-contrast", &BOTH);
}

// Alone it passes every time; in the whole suite Broadway sometimes stops on
// the big window (GTK's `append_node_ops` assertion), and a test that takes
// the display down is worse than a picture on request:
// `make test TEST_ARGS='-p lectern-gtk -- --ignored shell_large_text'`.
#[gtk::test]
#[ignore = "a picture on request: it can take the shared Broadway display down"]
fn shell_large_text() {
    // Before the window: Broadway draws a window again badly after the text
    // changed under it (and it stops on the overlay arrangement, which a
    // window opens in when its first width is under 1180 sp).
    crate::testing::display::start_application();
    let settings = gtk::Settings::default().expect("the settings");
    // 96 dpi in 1024ths, and one and a half times that: the text of GNOME at
    // 150 %.
    settings.set_gtk_xft_dpi(96 * 1024 * 3 / 2);
    // 1400 sp is 2100 px at this size.
    let wide = Shot {
        name: "wide",
        width: 2100,
        height: 1350,
    };
    let scene = Scene::sized(wide, Fixture::with_mockup_library(), in_sync(), |_, _| {
        crate::contract::INBOX
    });
    scene.reading();
    scene.shoot("shell-large-text", &LIGHT);
    settings.set_gtk_xft_dpi(96 * 1024);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_accent() {
    std::env::set_var("ADW_DEBUG_ACCENT_COLOR", "teal");
    crate::testing::display::start_application();
    assert_eq!(
        adw::StyleManager::default().accent_color(),
        adw::AccentColor::Teal
    );
    let scene = Scene::new();
    scene.reading();
    scene.shoot("shell-accent-teal", &LIGHT);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn shell_archived_article_in_favorites() {
    let scene = Scene::on(Fixture::with_mockup_library(), in_sync(), |_, _| {
        View::Liked
    });
    scene.wait_for_the_list();
    scene.open_article("A Short History of the Index");
    scene.wait_for_the_article();
    scene.quiet();
    scene.shoot("shell-archived", &LIGHT);
}

// --- TAR-101: the article, in the window -------------------------------------------------

impl Scene {
    /// Changes the settings of the reader, as the popover does, and waits for the
    /// page to be told.
    fn change_the_reading(
        &self,
        change: impl FnOnce(&mut lectern_core::reader::settings::ReaderSettings) + Send + 'static,
        done: impl Fn(&Reader) -> bool,
    ) {
        use lectern_core::facade::ReaderDoor;
        let core = self.shell.model().core.clone();
        let task = core.change_reader_settings(Box::new(change));
        relm4::tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime")
            .block_on(task)
            .expect("the settings");
        wait_until("the page to be told", || {
            self.shell.process_events();
            done(&self.shell.model().reader.model())
        });
        self.quiet();
    }
}

#[gtk::test]
#[ignore = "a picture on request"]
fn reading_wide_and_narrow() {
    let scene = Scene::new();
    scene.reading();
    scene.shoot("reading-wide", &BOTH);
    scene.at(NARROW);
    scene.shell.send_input(Msg::ShowPage(Page::Reader));
    scene.quiet();
    scene.shoot("reading-narrow", &BOTH);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn reading_on_sepia() {
    use lectern_core::reader::settings::Background;
    let scene = Scene::new();
    scene.reading();
    scene.change_the_reading(
        |settings| settings.background = Background::Sepia,
        |reader| {
            reader
                .style_attrs()
                .is_some_and(|attrs| attrs.background == Background::Sepia)
        },
    );
    scene.shoot("reading-wide-sepia", &LIGHT);
    scene.at(NARROW);
    scene.shell.send_input(Msg::ShowPage(Page::Reader));
    scene.quiet();
    scene.shoot("reading-narrow-sepia", &LIGHT);
}

/// The darkest background inside the light style: the header and the bar go
/// with the page, and the rest of the window stays light.
#[gtk::test]
#[ignore = "a picture on request"]
fn reading_on_black_in_the_light_style() {
    use lectern_core::reader::settings::Background;
    let scene = Scene::new();
    scene.reading();
    scene.change_the_reading(
        |settings| settings.background = Background::Black,
        |reader| {
            reader
                .style_attrs()
                .is_some_and(|attrs| attrs.background == Background::Black)
        },
    );
    scene.shoot("reading-wide-black", &LIGHT);
    scene.at(NARROW);
    scene.shell.send_input(Msg::ShowPage(Page::Reader));
    scene.quiet();
    scene.shoot("reading-narrow-black", &LIGHT);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn reading_with_the_popover_open() {
    let scene = Scene::new();
    scene.reading();
    let button =
        crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::MenuButton>(
            scene.shell.model().reader.widget(),
        )
        .into_iter()
        .find(|button| button.icon_name().as_deref() == Some("font-x-generic-symbolic"))
        .expect("the button of the reading settings");
    button.popup();
    wait_until("the popover", || {
        scene.shell.process_events();
        button.popover().is_some_and(|popover| popover.is_mapped())
    });
    scene.quiet();
    scene.shoot_open("reading-popover", &BOTH);
    button.popdown();
}

#[gtk::test]
#[ignore = "a picture on request"]
fn reading_in_each_font() {
    use lectern_core::reader::settings::TextFont;
    let scene = Scene::new();
    scene.reading();
    for (name, file, font) in [
        ("atkinson", "Atkinson", TextFont::Atkinson),
        ("lexend", "Lexend", TextFont::Lexend),
        ("inter", "Inter", TextFont::Inter),
    ] {
        let chosen = font.clone();
        scene.change_the_reading(move |settings| settings.text_font = chosen, |_| true);
        wait_until("the page to ask for the font", || {
            scene.shell.process_events();
            crate::webview::testing::fonts_asked()
                .iter()
                .any(|address| address.contains(file))
        });
        // The face loads and the page is laid out again with it.
        run_for(Duration::from_millis(1500));
        scene.quiet();
        scene.shoot(&format!("reading-{name}"), &LIGHT);
    }
}
