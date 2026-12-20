// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The proofs of the popover: each button writes the setting that is its own,
//! what the core says is what is shown, two quick presses are two steps, a
//! change that is refused goes back, and Esc goes back one page and then
//! closes. The core is the fake one of `testing::scripted_reader`.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use lectern_core::facade::{Event, FacadeError};
use lectern_core::reader::settings::{Background, Layout, ReaderSettings, TextFont, TextSize};
use relm4::gtk::{gdk, gio};
use relm4::{adw, gtk};

use super::*;
use crate::contract::OpenItem;
use crate::reader::state::State;
use crate::testing::display::{
    press, resize, start_application, wait_for_frames, wait_until, CloseWindows,
};
use crate::testing::fixture::{Fixture, Notices};
use crate::testing::scripted_reader::ReaderScript;
use crate::testing::widget_inspection::{find_all_descendants_by_type, find_descendant_by_type};

/// What a test of the popover, or of its pages, stands on: the popover in a
/// window, the fake core behind it, and what was said to the person.
pub(crate) struct Scene {
    pub reader: Arc<ReaderScript>,
    pub notices: Notices,
    pub state: Rc<State>,
    pub live: Rc<Live>,
    pub window: adw::ApplicationWindow,
    pub pane: gtk::Overlay,
    pub popover: gtk::Popover,
    /// How many times each action of the window was activated.
    pub activated: Rc<std::cell::RefCell<Vec<String>>>,
    _windows: CloseWindows,
    _fixture: Fixture,
}

impl Scene {
    pub fn new() -> Self {
        Self::with(ReaderSettings::default())
    }

    /// The popover when `stored` is what the core has, with every row that
    /// the popover can have.
    pub fn with(stored: ReaderSettings) -> Self {
        Self::build(stored, true, true)
    }

    /// The popover as the build ships it: with the rows that it turns on.
    pub fn shipped(stored: ReaderSettings) -> Self {
        Self::build(stored, FONT_ROW, MODES)
    }

    fn build(stored: ReaderSettings, font_row: bool, modes: bool) -> Self {
        let app = start_application();
        let windows = CloseWindows;
        let fixture = Fixture::with_library();
        let (core, _library, reader) = fixture.scripted_reader();
        *reader.settings.lock().expect("the settings") = stored;
        let (toasts, notices) = Notices::collect();
        let services = Services {
            core: core.clone(),
            toasts,
        };
        let live = Live::new(&services);
        let state = State::new();
        let pane = gtk::Overlay::new();
        let button = gtk::MenuButton::new();
        pane.set_child(Some(&button));
        let popover = popover(&Parts {
            live: &live,
            services: &services,
            state: &state,
            pane: pane.upcast_ref(),
            font_row,
            modes,
        });
        button.set_popover(Some(&popover));
        let window = adw::ApplicationWindow::new(&app);
        window.set_default_size(1400, 800);
        window.set_content(Some(&pane));
        let activated = Rc::new(std::cell::RefCell::new(Vec::new()));
        for name in ["fullscreen", "zen", "preferences"] {
            let action = gio::SimpleAction::new(name, None);
            let (log, name) = (Rc::clone(&activated), name.to_owned());
            action.connect_activate(move |_, _| log.borrow_mut().push(name.clone()));
            window.add_action(&action);
        }
        window.present();
        wait_until("the pane", || pane.width() > 0);
        resize(&window, 1400, 800);
        wait_until("the size of the window", || pane.width() >= 1400);
        let scene = Self {
            reader,
            notices,
            state,
            live,
            window,
            pane,
            popover,
            activated,
            _windows: windows,
            _fixture: fixture,
        };
        scene.until(|_| true);
        scene
    }

    /// Runs the main loop until what is shown satisfies `condition`.
    pub fn until(&self, condition: impl Fn(&ReaderSettings) -> bool) {
        let live = Rc::clone(&self.live);
        wait_until("the settings that were expected", move || {
            condition(&live.settings())
        });
    }

    pub fn open(&self) {
        self.popover.popup();
        let popover = self.popover.clone();
        wait_until("the popover", move || popover.is_mapped());
    }

    pub fn view(&self) -> adw::NavigationView {
        find_descendant_by_type::<adw::NavigationView>(&self.popover).expect("the pages")
    }

    pub fn pages(&self) -> u32 {
        self.view().navigation_stack().n_items()
    }

    /// The tag of the page that shows, `None` for a page that has none.
    pub fn page(&self) -> Option<String> {
        self.view()
            .visible_page()
            .and_then(|page| page.tag())
            .map(|tag| tag.to_string())
    }

    /// Every button under `root` with this tooltip, or this tooltip and its
    /// key: the way a person finds one with the pointer.
    pub fn button_in(root: &impl IsA<gtk::Widget>, name: &str) -> gtk::Button {
        let wanted = format!("{name} (");
        let mut found: Vec<gtk::Button> = find_all_descendants_by_type::<gtk::Button>(root)
            .into_iter()
            .filter(|button| {
                button
                    .tooltip_text()
                    .is_some_and(|tip| tip == name || tip.starts_with(&wanted))
            })
            .collect();
        assert_eq!(found.len(), 1, "one button is called {name}");
        found.remove(0)
    }

    pub fn button(&self, name: &str) -> gtk::Button {
        Self::button_in(&self.popover, name)
    }

    /// The button of a row of the popover: a row has no tooltip, but its name.
    pub fn row(root: &impl IsA<gtk::Widget>, name: &str) -> gtk::Button {
        let mut found: Vec<gtk::Button> = find_all_descendants_by_type::<gtk::Button>(root)
            .into_iter()
            .filter(|button| {
                crate::testing::widget_inspection::find_label_with_text(button, name).is_some()
            })
            .collect();
        assert_eq!(found.len(), 1, "one row is called {name}");
        found.remove(0)
    }

    /// What the core was asked, one entry for each change.
    pub fn asked(&self) -> Vec<ReaderSettings> {
        self.reader.on.change_reader_settings.asked()
    }

    /// The core got `count` changes.
    pub fn until_asked(&self, count: usize) {
        let reader = Arc::clone(&self.reader);
        wait_until("the changes to reach the core", move || {
            reader.on.change_reader_settings.times() >= count
        });
    }

    /// Opens an article, as the reader does.
    pub fn open_article(&self) {
        self.state.set_article(Some(OpenItem {
            id: lectern_core::library::types::ItemId(1),
            archived: false,
            liked: false,
        }));
    }
}

fn with(edit: impl FnOnce(&mut ReaderSettings)) -> ReaderSettings {
    let mut settings = ReaderSettings::default();
    edit(&mut settings);
    settings
}

fn size(percent: u16) -> TextSize {
    TextSize::new(percent).expect("a size of the table")
}

#[gtk::test]
fn it_shows_what_the_core_has_stored() {
    let scene = Scene::with(with(|settings| {
        settings.background = Background::Sepia;
        settings.size = size(135);
        settings.layout = Layout::Paged;
        settings.text_font = TextFont::Newsreader;
    }));
    scene.until(|settings| settings.size == size(135));

    let swatches = find_all_descendants_by_type::<gtk::ToggleButton>(&scene.popover);
    let on: Vec<String> = swatches
        .iter()
        .filter(|swatch| swatch.has_css_class("reading-swatch") && swatch.is_active())
        .filter_map(gtk::prelude::WidgetExt::tooltip_text)
        .map(|tip| tip.to_string())
        .collect();
    assert_eq!(
        on,
        ["Sepia Background"],
        "one swatch is the one, and it is Sepia"
    );
    assert_eq!(
        scene.button("Reset Text Size").label().as_deref(),
        Some("135%")
    );
    let group = find_descendant_by_type::<adw::ToggleGroup>(&scene.popover).expect("the layouts");
    assert_eq!(group.active_name().as_deref(), Some("paged"));
    assert!(
        crate::testing::widget_inspection::find_label_with_text(&scene.popover, "Newsreader")
            .is_some()
    );
}

#[gtk::test]
fn each_swatch_writes_its_own_background() {
    let scene = Scene::new();
    for background in [
        Background::Light,
        Background::Sepia,
        Background::Dark,
        Background::Black,
        Background::System,
    ] {
        let name = format!("{} Background", background_name(background));
        let before = scene.asked().len();
        scene
            .button(&name)
            .downcast::<gtk::ToggleButton>()
            .expect("a toggle")
            .set_active(true);
        scene.until_asked(before + 1);
        let made = scene.asked();
        assert_eq!(
            made.last().expect("a change").background,
            background,
            "{name}"
        );
        scene.until(|settings| settings.background == background);
    }
    let named: Vec<String> = Background::ALL.into_iter().map(background_label).collect();
    for name in named {
        assert!(
            find_all_descendants_by_type::<gtk::ToggleButton>(&scene.popover)
                .iter()
                .any(|swatch| swatch.tooltip_text().is_some_and(|tip| tip == name))
        );
    }
}

#[gtk::test]
fn the_size_goes_up_down_and_back_to_100_and_stops_at_each_end() {
    let scene = Scene::new();
    let (smaller, reset, larger) = (
        scene.button("Smaller Text"),
        scene.button("Reset Text Size"),
        scene.button("Larger Text"),
    );
    larger.emit_clicked();
    scene.until(|settings| settings.size == size(110));
    assert_eq!(scene.asked().last().expect("a change").size, size(110));
    smaller.emit_clicked();
    smaller.emit_clicked();
    scene.until(|settings| settings.size == size(90));
    reset.emit_clicked();
    scene.until(|settings| settings.size == size(100));
    assert_eq!(reset.label().as_deref(), Some("100%"));

    for _ in 0..3 {
        smaller.emit_clicked();
    }
    scene.until(|settings| settings.size == size(70));
    assert!(!smaller.is_sensitive(), "nothing is smaller than 70 %");
    assert!(larger.is_sensitive());
    reset.emit_clicked();
    for _ in 0..7 {
        larger.emit_clicked();
    }
    scene.until(|settings| settings.size == size(200));
    assert!(!larger.is_sensitive(), "nothing is larger than 200 %");
}

#[gtk::test]
fn two_quick_presses_are_two_steps_and_show_at_once() {
    let scene = Scene::new();
    // The core does not answer: what is shown does not wait for it.
    let gate = scene.reader.on.change_reader_settings.hold();
    let larger = scene.button("Larger Text");
    larger.emit_clicked();
    larger.emit_clicked();
    assert_eq!(
        scene.button("Reset Text Size").label().as_deref(),
        Some("120%"),
        "two presses are two steps, with no answer yet"
    );
    scene.until_asked(2);
    assert_eq!(gate.waiting(), 2);
    assert_eq!(
        scene
            .asked()
            .iter()
            .map(|settings| settings.size)
            .collect::<Vec<_>>(),
        [size(110), size(110)],
        "the fake core held both: each is a step of what it had stored"
    );
    // The core answers each in turn, as it does for real: the second is a step
    // of the first.
    gate.answer(with(|settings| settings.size = size(110)));
    gate.answer(with(|settings| settings.size = size(120)));
    scene.until(|settings| settings.size == size(120));
    assert_eq!(
        scene.button("Reset Text Size").label().as_deref(),
        Some("120%")
    );
}

/// A read of what the core stored, started before a change, that ends while the
/// change waits for its answer: what it brings is older than what is shown.
#[gtk::test]
fn a_read_that_ends_while_a_change_waits_does_not_take_the_change_back() {
    let scene = Scene::new();
    let change = scene.reader.on.change_reader_settings.hold();
    scene.button("Larger Text").emit_clicked();
    assert_eq!(scene.live.settings().size, size(110));

    let reads = Rc::new(scene.reader.on.reader_settings.hold());
    scene.reader.say(Event::ReaderSettingsChanged);
    wait_until("the read to reach the core", {
        let reads = Rc::clone(&reads);
        move || reads.waiting() >= 1
    });
    assert!(reads.answer(ReaderSettings::default()));
    wait_for_frames(&scene.window, 3);
    assert_eq!(
        scene.live.settings().size,
        size(110),
        "the old copy that the read brought is not what is shown"
    );
    change.answer(with(|settings| settings.size = size(110)));
    scene.until(|settings| settings.size == size(110));
}

/// A read that began before a change and ends after its answer.
#[gtk::test]
fn a_read_that_began_before_a_change_does_not_take_it_back_when_it_ends_later() {
    let scene = Scene::new();
    let reads = Rc::new(scene.reader.on.reader_settings.hold());
    scene.reader.say(Event::ReaderSettingsChanged);
    wait_until("the read to reach the core", {
        let reads = Rc::clone(&reads);
        move || reads.waiting() >= 1
    });
    // The change is answered at once; its own event starts another read.
    scene.button("Larger Text").emit_clicked();
    scene.until_asked(1);
    wait_until("the second read to reach the core", {
        let reads = Rc::clone(&reads);
        move || reads.waiting() >= 2
    });
    assert!(reads.answer(ReaderSettings::default()));
    wait_for_frames(&scene.window, 3);
    assert_eq!(
        scene.live.settings().size,
        size(110),
        "the read that began first brings what was stored before the change"
    );
    assert!(reads.answer(with(|settings| settings.size = size(110))));
    scene.until(|settings| settings.size == size(110));
}

#[gtk::test]
fn a_change_that_the_core_refuses_goes_back_with_a_toast() {
    let scene = Scene::new();
    scene
        .reader
        .on
        .change_reader_settings
        .fail(FacadeError::Closed);
    let larger = scene.button("Larger Text");
    larger.emit_clicked();
    assert_eq!(
        scene.button("Reset Text Size").label().as_deref(),
        Some("110%"),
        "it shows the change before the core says"
    );
    scene.notices.wait_for(1);
    scene.until(|settings| settings.size == size(100));
    assert_eq!(
        scene.button("Reset Text Size").label().as_deref(),
        Some("100%")
    );
    assert_eq!(scene.reader.stored().size, size(100), "nothing was stored");
}

#[gtk::test]
fn a_change_from_elsewhere_is_shown_by_its_event() {
    let scene = Scene::new();
    scene.reader.store(with(|settings| {
        settings.background = Background::Dark;
        settings.size = size(150);
    }));
    scene.until(|settings| settings.background == Background::Dark);
    assert_eq!(
        scene.button("Reset Text Size").label().as_deref(),
        Some("150%")
    );
    let on = find_all_descendants_by_type::<gtk::ToggleButton>(&scene.popover)
        .into_iter()
        .find(|swatch| swatch.has_css_class("reading-swatch") && swatch.is_active())
        .and_then(|swatch| swatch.tooltip_text());
    assert_eq!(on.as_deref(), Some("Dark Background"));
    // And the same event with nothing new says nothing new.
    scene.reader.say(Event::ReaderSettingsChanged);
    scene.until(|settings| settings.size == size(150));
}

#[gtk::test]
fn the_layout_is_the_one_that_is_chosen_and_the_state_of_the_reader_follows_it() {
    let scene = Scene::new();
    scene.open_article();
    let group = find_descendant_by_type::<adw::ToggleGroup>(&scene.popover).expect("the layouts");
    group.set_active_name(Some("paged"));
    scene.until(|settings| settings.layout == Layout::Paged);
    assert_eq!(
        scene.asked().last().expect("a change").layout,
        Layout::Paged
    );
    group.set_active_name(Some("scrolled"));
    scene.until(|settings| settings.layout == Layout::Scrolled);
    assert_eq!(
        scene.asked().last().expect("a change").layout,
        Layout::Scrolled
    );
}

#[gtk::test]
fn two_columns_is_off_with_its_reason_when_the_window_cannot_hold_it() {
    let settings = ReaderSettings::default();
    assert!(two_columns_fit(1400, &settings, WindowLayout::Split));
    assert!(
        !two_columns_fit(900, &settings, WindowLayout::Split),
        "each column under 50 characters"
    );
    assert!(
        !two_columns_fit(1400, &settings, WindowLayout::Pages),
        "a narrow window shows one page whatever its width"
    );

    let scene = Scene::new();
    let group = find_descendant_by_type::<adw::ToggleGroup>(&scene.popover).expect("the layouts");
    let two = group.toggle_by_name("two").expect("a toggle");
    let reason = crate::testing::widget_inspection::find_label_with_text(
        &scene.popover,
        "Two Columns needs a wider window.",
    )
    .expect("the reason");
    scene.open();
    wait_until("a pane that is wide", || scene.pane.width() > 1200);
    scene.state.set_layout(WindowLayout::Split);
    assert!(two.is_enabled() && !reason.is_visible());
    scene.state.set_layout(WindowLayout::Pages);
    assert!(!two.is_enabled(), "off in a narrow window");
    assert!(reason.is_visible(), "and it says why");
    scene.state.set_layout(WindowLayout::Split);
    assert!(two.is_enabled() && !reason.is_visible());
}

#[gtk::test]
fn esc_goes_back_one_page_and_then_closes_the_popover() {
    let scene = Scene::new();
    scene.open();
    assert_eq!(scene.pages(), 1);
    Scene::row(&scene.popover, "Text Layout").emit_clicked();
    wait_until("the page of Text Layout", || scene.pages() == 2);
    assert_ne!(scene.page().as_deref(), Some("main"));

    press(gdk::Key::Escape, gdk::ModifierType::empty());
    wait_until("the main page", || scene.pages() == 1);
    assert!(
        scene.popover.is_visible(),
        "the first Esc goes back and stays"
    );

    press(gdk::Key::Escape, gdk::ModifierType::empty());
    wait_until("the popover to close", || !scene.popover.is_visible());
}

#[gtk::test]
fn the_popover_opens_on_its_main_page_again() {
    let scene = Scene::new();
    scene.open();
    Scene::row(&scene.popover, "Advanced").emit_clicked();
    wait_until("Advanced", || scene.pages() == 2);
    scene.popover.popdown();
    wait_until("the popover to close", || !scene.popover.is_visible());
    scene.open();
    assert_eq!(scene.pages(), 1);
}

#[gtk::test]
fn every_pushed_page_has_a_back_button_and_its_title() {
    let scene = Scene::new();
    scene.open();
    Scene::row(&scene.popover, "Text Layout").emit_clicked();
    wait_until("the page", || scene.pages() == 2);
    let page = scene.view().visible_page().expect("a page");
    assert_eq!(page.title(), "Text Layout");
    let back = Scene::button_in(&page, "Back");
    back.emit_clicked();
    wait_until("the main page", || scene.pages() == 1);
}

#[gtk::test]
fn fullscreen_and_zen_mode_activate_their_actions_and_close_the_popover() {
    let scene = Scene::new();
    for (name, action) in [("Fullscreen", "fullscreen"), ("Zen Mode", "zen")] {
        scene.open();
        Scene::row(&scene.popover, name).emit_clicked();
        wait_until("the popover to close", || !scene.popover.is_visible());
        assert_eq!(
            scene.activated.borrow().last().map(String::as_str),
            Some(action)
        );
    }
    assert_eq!(*scene.activated.borrow(), ["fullscreen", "zen"]);
}

#[gtk::test]
fn the_font_row_says_the_font_and_opens_its_page() {
    let scene = Scene::with(with(|settings| settings.text_font = TextFont::System));
    scene.until(|settings| settings.text_font == TextFont::System);
    let row = Scene::row(&scene.popover, "Font");
    let name = crate::testing::widget_inspection::find_label_with_text(&row, "System Font")
        .expect("the name of the font");
    // System Font is the document font of the system, drawn in its own face,
    // and not the font of the interface.
    let document = adw::StyleManager::default().document_font_name();
    let family = relm4::gtk::pango::FontDescription::from_string(&document)
        .family()
        .expect("a family in the document font of the system");
    let face = name.attributes().map(|list| list.to_string());
    assert!(
        face.as_deref()
            .is_some_and(|face| face.contains(family.as_str())),
        "System Font is drawn in {family}: {face:?}"
    );
    scene.open();
    row.emit_clicked();
    wait_until("the page", || scene.pages() == 2);
}

#[gtk::test]
fn a_press_of_a_key_of_the_size_is_a_step_of_what_the_core_stored() {
    // The actions of the keys call the same functions as the buttons.
    let scene = Scene::new();
    larger_text(&scene.live);
    larger_text(&scene.live);
    scene.until(|settings| settings.size == size(120));
    smaller_text(&scene.live);
    scene.until(|settings| settings.size == size(110));
    reset_text_size(&scene.live);
    scene.until(|settings| settings.size == size(100));
}

#[gtk::test]
fn attached_the_button_is_in_the_header_and_only_with_an_article_open() {
    use crate::reader::Column;
    let app = start_application();
    let _windows = CloseWindows;
    let fixture = Fixture::with_library();
    let (core, _library, reader) = fixture.scripted_reader();
    let (toasts, _notices) = Notices::collect();
    let services = Services { core, toasts };
    let root = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    root.add_top_bar(&header);
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let body = gtk::Overlay::new();
    let state = State::new();
    let column = Column {
        root: &root,
        header: &header,
        bottom: &bottom,
        body: &body,
        services: &services,
        state: &state,
    };
    attach(&column);
    let window = adw::ApplicationWindow::new(&app);
    window.set_default_size(1200, 700);
    window.set_content(Some(&root));
    window.present();
    let button = find_descendant_by_type::<gtk::MenuButton>(&header).expect("the button");
    assert!(!button.is_visible(), "nothing is open");
    for widget in [
        button.upcast_ref::<gtk::Widget>(),
        &button.first_child().expect("the toggle inside"),
    ] {
        assert!(
            gtk::test_accessible_has_property(widget, gtk::AccessibleProperty::Label),
            "the button and the toggle inside it have a name for a screen reader"
        );
    }
    state.set_article(Some(OpenItem {
        id: lectern_core::library::types::ItemId(1),
        archived: false,
        liked: false,
    }));
    assert!(button.is_visible());
    wait_for_frames(&window, 2);

    // R, through the action of the window, opens it.
    let opened = Rc::new(Cell::new(false));
    let popover = button.popover().expect("the popover");
    popover.connect_map({
        let opened = Rc::clone(&opened);
        move |_| opened.set(true)
    });
    gio::prelude::ActionGroupExt::activate_action(&window, "reading-settings", None);
    wait_until("the popover", || opened.get());

    // And the layout that was changed is what the actions of the keys ask of.
    reader.store(with(|settings| settings.layout = Layout::Paged));
    wait_until("the state of the reader", || state.data().paged);

    // The background is of the whole pane: one class at a time, none for System.
    let painted = || {
        root.css_classes()
            .iter()
            .filter(|class| class.starts_with("reading-on-"))
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        painted(),
        Vec::<String>::new(),
        "System is the view's color"
    );
    for (background, class) in [
        (Background::Sepia, "reading-on-sepia"),
        (Background::Black, "reading-on-black"),
    ] {
        reader.store(with(|settings| settings.background = background));
        wait_until("the background of the pane", || painted() == [class]);
    }
    reader.store(with(|settings| settings.background = Background::System));
    wait_until("the color of the view", || painted().is_empty());
}

#[gtk::test]
fn the_popover_that_ships_has_no_row_of_a_page_that_is_not_there_yet() {
    let scene = Scene::shipped(ReaderSettings::default());
    let labels: Vec<String> = find_all_descendants_by_type::<gtk::Label>(&scene.popover)
        .iter()
        .map(|label| label.label().to_string())
        .collect();
    for name in ["Font", "Fullscreen", "Zen Mode"] {
        assert_eq!(
            labels.iter().any(|label| label == name),
            if name == "Font" { FONT_ROW } else { MODES },
            "{name} is in the popover only when the mounting turns it on"
        );
    }
    assert!(labels.iter().any(|label| label == "Text Layout"));
}

#[gtk::test]
fn the_three_groups_have_a_name_and_the_size_buttons_say_what_they_make() {
    let scene = Scene::new();
    let named = |name: &str| {
        let found: Vec<gtk::Widget> = find_all_descendants_by_type::<gtk::Widget>(&scene.popover)
            .into_iter()
            .filter(|widget| {
                widget.has_css_class("reading-swatches")
                    || widget.has_css_class("reading-size")
                    || widget.has_css_class("reading-layout")
            })
            .collect();
        assert_eq!(found.len(), 3, "{name}: the three groups");
        found
    };
    for group in named("groups") {
        assert!(
            gtk::test_accessible_has_property(&group, gtk::AccessibleProperty::Label),
            "{} has a name for a screen reader",
            group.css_name()
        );
    }
    assert!(gtk::test_accessible_has_property(
        &scene.button("Larger Text"),
        gtk::AccessibleProperty::Description
    ));
    scene.button("Larger Text").emit_clicked();
    scene.until(|settings| settings.size == size(110));
    // At the end of the range nothing is left to say.
    scene
        .reader
        .store(with(|settings| settings.size = size(200)));
    scene.until(|settings| settings.size == size(200));
    assert!(!scene.button("Larger Text").is_sensitive());
}

#[gtk::test]
fn esc_still_answers_when_the_button_that_has_the_focus_goes_off_at_the_limit() {
    let nearly = size(200).down().expect("a size below the largest");
    let scene = Scene::with(with(|settings| settings.size = nearly));
    scene.until(|settings| settings.size == nearly);
    scene.open();
    let larger = scene.button("Larger Text");
    larger.grab_focus();
    larger.emit_clicked();
    scene.until(|settings| settings.size == size(200));
    wait_until("the button to go off", || !larger.is_sensitive());
    press(gdk::Key::Escape, gdk::ModifierType::empty());
    wait_until("the popover to close", || !scene.popover.is_visible());
}

#[gtk::test]
fn a_refusal_that_comes_with_a_change_from_elsewhere_ends_on_what_the_core_has() {
    let scene = Scene::new();
    let change = scene.reader.on.change_reader_settings.hold();
    scene.button("Larger Text").emit_clicked();
    assert_eq!(scene.live.settings().size, size(110));
    // Somebody else changes the background while the press waits: the read is
    // thrown away, as it is older than what is shown.
    scene
        .reader
        .store(with(|settings| settings.background = Background::Dark));
    scene.until_asked(1);
    wait_for_frames(&scene.window, 3);
    assert!(change.fail(FacadeError::Closed));
    scene.until(|settings| settings.size == size(100) && settings.background == Background::Dark);
}

#[gtk::test]
fn a_key_that_is_held_at_the_limit_does_not_take_the_size_to_the_other_end() {
    let below = size(200).down().expect("a size").down().expect("a size");
    let scene = Scene::with(with(|settings| settings.size = below));
    scene.until(|settings| settings.size == below);
    scene.open();
    let larger = scene.button("Larger Text");
    larger.grab_focus();
    // Space held: one press after another, with the focus where it is left.
    for _ in 0..8 {
        press(gdk::Key::space, gdk::ModifierType::empty());
        let live = Rc::clone(&scene.live);
        wait_for_frames(&scene.window, 1);
        let _ = live;
    }
    scene.until(|settings| settings.size == size(200));
    wait_for_frames(&scene.window, 3);
    assert_eq!(
        scene.live.settings().size,
        size(200),
        "it stops at 200 %, with the key still down"
    );
    press(gdk::Key::Escape, gdk::ModifierType::empty());
    wait_until("the popover to close", || !scene.popover.is_visible());
}

#[gtk::test]
fn the_advanced_page_that_ships_has_no_row_of_the_fonts_that_are_not_there_yet() {
    let scene = Scene::shipped(ReaderSettings::default());
    scene.open();
    Scene::row(&scene.popover, "Advanced").emit_clicked();
    wait_until("the page", || scene.pages() == 2);
    let labels: Vec<String> =
        find_all_descendants_by_type::<gtk::Label>(&scene.view().visible_page().expect("a page"))
            .iter()
            .map(|label| label.label().to_string())
            .collect();
    for name in ["Heading Font", "Code Font"] {
        assert_eq!(labels.iter().any(|label| label == name), FONT_ROW, "{name}");
    }
    assert!(labels.iter().any(|label| label == "Preferences"));
}

/// The page of the fonts that the popover opens is the real one (TAR-105): the
/// list of the catalog, each name in its face, the font in use marked, and a
/// click that changes the font of the text at once.
#[gtk::test]
fn the_font_rows_open_the_pages_of_the_fonts_and_a_click_chooses() {
    let scene = Scene::shipped(ReaderSettings::default());
    scene.open();
    let list_of = |scene: &Scene| {
        find_descendant_by_type::<gtk::ListBox>(&scene.view().visible_page().expect("a page"))
            .expect("the list of fonts")
    };
    let names = |list: &gtk::ListBox| -> Vec<String> {
        (0..)
            .map_while(|at| list.row_at_index(at))
            .filter_map(|row| {
                find_all_descendants_by_type::<gtk::Label>(&row)
                    .into_iter()
                    .find(|label| label.css_classes().is_empty())
                    .map(|label| label.text().to_string())
            })
            .collect()
    };
    Scene::row(&scene.popover, "Font").emit_clicked();
    wait_until("the page of the font", || scene.pages() == 2);
    let list = list_of(&scene);
    wait_until("the fonts", || names(&list).contains(&"Lexend".to_owned()));
    assert!(names(&list).contains(&"Literata".to_owned()));

    // A click on the row of Charis, as the list takes it.
    wait_for_frames(&scene.window, 2);
    let row = (0..)
        .map_while(|at| list.row_at_index(at))
        .find(|row| {
            names(&list)
                .get(usize::try_from(row.index()).unwrap_or(0))
                .map(String::as_str)
                == Some("Charis")
        })
        .expect("the row of Charis");
    row.emit_by_name::<()>("activate", &[]);
    scene.until(|settings| settings.text_font == TextFont::Charis);
}
