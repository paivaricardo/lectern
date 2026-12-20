// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The popover of the reading settings and its main page: backgrounds, size,
//! font, layout, Text Layout, Advanced, Fullscreen and Zen Mode
//! (`design/spec/reader.md`, "Reading settings").
//!
//! - [`Live`]: the settings as the screen shows them. A change is shown at
//!   once and goes to the core as a function of what is stored
//!   (`change_reader_settings`), so two quick presses are two steps; the answer
//!   of the core and the event of the change put the truth back, and a change
//!   that the core refuses goes back with a toast.
//! - [`popover`]: the popover, an `AdwNavigationView` of 332 sp whose first
//!   page is built here and whose other pages are [`super::layout_pages`] and
//!   [`super::fonts_page`].
//! - [`attach`]: the button of the header, `win.reading-settings` and the three
//!   actions of the size of the text.
//!
//! # The pages
//!
//! A page that is pushed is an `AdwNavigationPage` with its title and its
//! content, and **no header of its own**: [`push`] puts the back button and the
//! title around it, so every page has the same one.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gettextrs::gettext;
use lectern_core::facade::{AppCore, Event, FacadeError, ReaderDoor};
use lectern_core::reader::settings::{Background, Layout, ReaderSettings, TextFont, TextSize};
use relm4::gtk::{gdk, glib, pango};
use relm4::{adw, gtk};

use adw::prelude::*;

use super::Role;
use crate::actions::reader::{install, Id};
use crate::contract::{Layout as WindowLayout, Services, Toasts};
use crate::reader::state::State;
use crate::reader::Column;

/// The width of the popover, in sp.
const WIDTH: i32 = 332;
/// The tag of the main page.
const MAIN: &str = "main";

/// Whether the row of the Font opens a page: the page of the fonts is not in
/// the build yet. The mounting turns it on when it is.
pub const FONT_ROW: bool = true;
/// Whether Fullscreen and Zen Mode are in the popover: the modes are not in
/// the build yet. The mounting turns it on when they are.
pub const MODES: bool = false;

// --- The settings as the screen shows them -----------------------------------

/// A function that wants to know the settings, and the widget it works for:
/// when that is gone, so is the listener.
type Listener = (
    Option<glib::WeakRef<gtk::Widget>>,
    Rc<dyn Fn(&ReaderSettings)>,
);

/// What the popover and its pages show of the settings, and the way they
/// change them: one for the whole popover.
///
/// A press shows its result **at once**, on a copy that the screen keeps, and
/// asks the core for the same change as a function (the core reads, changes and
/// writes in one transaction, so two presses are two steps and the page of
/// Preferences is never overwritten). While a change waits for its answer the
/// screen shows its own copy and takes nothing from outside; when the last
/// answer comes, what the core stored is what is shown, which is also the way
/// back when the core refused. The event of a change from elsewhere (the
/// Preferences, a key) is read the same way.
pub struct Live {
    core: AppCore,
    toasts: Toasts,
    shown: RefCell<ReaderSettings>,
    stored: RefCell<ReaderSettings>,
    /// The changes that wait for the core.
    pending: Cell<usize>,
    /// Counts every change, so that a read that began before one never
    /// replaces what the change showed.
    epoch: Cell<u64>,
    /// What came while a change waited was thrown away, or a change was
    /// refused: when nothing waits any more, the core is asked again.
    reread: Cell<bool>,
    listeners: RefCell<Vec<Listener>>,
}

impl Live {
    /// Reads the settings and keeps them true: it listens to the core for as
    /// long as somebody holds it.
    pub fn new(services: &Services) -> Rc<Self> {
        let live = Rc::new(Self {
            core: services.core.clone(),
            toasts: services.toasts.clone(),
            shown: RefCell::new(ReaderSettings::default()),
            stored: RefCell::new(ReaderSettings::default()),
            pending: Cell::new(0),
            epoch: Cell::new(0),
            reread: Cell::new(false),
            listeners: RefCell::new(Vec::new()),
        });
        let weak = Rc::downgrade(&live);
        let mut events = live.core.subscribe();
        relm4::spawn_local(async move {
            // The first event is `Reload`: the first read.
            while let Some(event) = events.next().await {
                if !matches!(event, Event::Reload | Event::ReaderSettingsChanged) {
                    continue;
                }
                let Some(live) = weak.upgrade() else { break };
                live.read();
            }
        });
        live
    }

    /// What is shown now.
    pub fn settings(&self) -> ReaderSettings {
        self.shown.borrow().clone()
    }

    /// Calls `listener` with the settings after each change of what is shown,
    /// for as long as the `Live` lives. It is not called for what is shown when
    /// it subscribes: it reads that with [`Self::settings`].
    pub fn subscribe(&self, listener: impl Fn(&ReaderSettings) + 'static) {
        self.listeners.borrow_mut().push((None, Rc::new(listener)));
    }

    /// As [`Self::subscribe`], for a page that is made at each visit: the
    /// listener goes with `anchor`, a widget of the page, and does not pile up.
    pub fn subscribe_for(
        &self,
        anchor: &impl IsA<gtk::Widget>,
        listener: impl Fn(&ReaderSettings) + 'static,
    ) {
        let anchor = anchor.upcast_ref::<gtk::Widget>().downgrade();
        self.listeners
            .borrow_mut()
            .push((Some(anchor), Rc::new(listener)));
    }

    /// How many listeners are alive.
    #[cfg(test)]
    pub fn listeners(&self) -> usize {
        self.listeners.borrow().len()
    }

    /// The toasts, for a page that has something to say.
    pub fn toasts(&self) -> &Toasts {
        &self.toasts
    }

    /// Shows `edit` at once and asks the core for it. `edit` is a function of
    /// the settings and not a value, so it is the same step on the copy that is
    /// shown and on the one that is stored.
    pub fn change(self: &Rc<Self>, edit: impl Fn(&mut ReaderSettings) + Send + Sync + 'static) {
        let edit = Arc::new(edit);
        let mut next = self.settings();
        edit(&mut next);
        self.pending.set(self.pending.get() + 1);
        self.epoch.set(self.epoch.get() + 1);
        self.show(&next);
        let asked = {
            let edit = Arc::clone(&edit);
            self.core
                .change_reader_settings(Box::new(move |settings| edit(settings)))
        };
        let live = Rc::clone(self);
        relm4::spawn_local(async move {
            let answer = asked.await;
            live.answered(answer);
        });
    }

    fn answered(self: &Rc<Self>, answer: Result<ReaderSettings, FacadeError>) {
        self.pending.set(self.pending.get().saturating_sub(1));
        match answer {
            Ok(settings) => *self.stored.borrow_mut() = settings,
            Err(error) => {
                self.toasts.error(&error);
                self.reread.set(true);
            }
        }
        if self.pending.get() == 0 {
            let truth = self.stored.borrow().clone();
            self.show(&truth);
            // What the core says now may be newer than what the answers held.
            if self.reread.replace(false) {
                self.read();
            }
        }
    }

    /// Reads what the core stored, and shows it unless a change is waiting or
    /// came after the read began.
    fn read(self: &Rc<Self>) {
        let epoch = self.epoch.get();
        let asked = self.core.reader_settings();
        let live = Rc::clone(self);
        relm4::spawn_local(async move {
            let Ok(settings) = asked.await else { return };
            if live.epoch.get() != epoch || live.pending.get() != 0 {
                // It is older than what is shown: ask again when nothing waits.
                live.reread.set(true);
                return;
            }
            live.stored.borrow_mut().clone_from(&settings);
            live.show(&settings);
        });
    }

    fn show(&self, settings: &ReaderSettings) {
        if *self.shown.borrow() == *settings {
            return;
        }
        self.shown.borrow_mut().clone_from(settings);
        // The listeners of a page that is gone leave; a copy of the list is
        // called, as a listener may subscribe.
        self.listeners.borrow_mut().retain(|(anchor, _)| {
            anchor
                .as_ref()
                .is_none_or(|anchor| anchor.upgrade().is_some())
        });
        let listeners: Vec<Listener> = self.listeners.borrow().clone();
        for (_, listener) in listeners {
            listener(settings);
        }
    }
}

// --- The names -----------------------------------------------------------------

/// The name of a font of the text as the list writes it. The seven that ship and
/// the custom ones are names and are not translated; System Font is.
pub fn font_name(font: &TextFont) -> String {
    match font {
        TextFont::Literata => "Literata".to_owned(),
        TextFont::SourceSerif => "Source Serif 4".to_owned(),
        TextFont::Newsreader => "Newsreader".to_owned(),
        TextFont::Charis => "Charis".to_owned(),
        TextFont::Atkinson => "Atkinson Hyperlegible Next".to_owned(),
        TextFont::Lexend => "Lexend".to_owned(),
        TextFont::Inter => "Inter".to_owned(),
        TextFont::System => gettext("System Font"),
        TextFont::Custom(family) => family.as_str().to_owned(),
    }
}

/// The family that Pango knows a font by, to draw its name in its own face:
/// the name in the file (`design/spec/reader.md`, "Fonts"). System Font is the
/// document font of the system, and not the font of the interface.
pub fn font_family(font: &TextFont) -> Option<String> {
    match font {
        TextFont::Literata => Some("Literata".to_owned()),
        TextFont::SourceSerif => Some("Source Serif 4 Variable".to_owned()),
        TextFont::Newsreader => Some("Newsreader".to_owned()),
        TextFont::Charis => Some("Charis".to_owned()),
        TextFont::Atkinson => Some("Atkinson Hyperlegible Next".to_owned()),
        TextFont::Lexend => Some("Lexend".to_owned()),
        TextFont::Inter => Some("Inter Variable".to_owned()),
        TextFont::System => system_family(&adw::StyleManager::default().document_font_name()),
        TextFont::Custom(family) => Some(family.as_str().to_owned()),
    }
}

/// The family of the system's monospace font, which is what System Monospace
/// is: `monospace-font-name`, and not the font of the interface.
pub fn system_monospace_family() -> Option<String> {
    system_family(&adw::StyleManager::default().monospace_font_name())
}

/// The family in a font name of the system, such as "Adwaita Sans 11".
fn system_family(name: &str) -> Option<String> {
    pango::FontDescription::from_string(name)
        .family()
        .map(|family| family.to_string())
}

/// Draws `label` in `family`, or in the interface's face when there is none.
pub fn set_face(label: &gtk::Label, family: Option<&str>) {
    match family {
        Some(family) => {
            let attributes = pango::AttrList::new();
            attributes.insert(pango::AttrString::new_family(family));
            label.set_attributes(Some(&attributes));
        }
        None => label.set_attributes(None),
    }
}

fn background_name(background: Background) -> String {
    match background {
        Background::System => gettext("System"),
        Background::Light => gettext("Light"),
        Background::Sepia => gettext("Sepia"),
        Background::Dark => gettext("Dark"),
        Background::Black => gettext("Black"),
    }
}

/// The accessible name of a swatch: color is never the only sign.
fn background_label(background: Background) -> String {
    match background {
        Background::System => gettext("System Background"),
        Background::Light => gettext("Light Background"),
        Background::Sepia => gettext("Sepia Background"),
        Background::Dark => gettext("Dark Background"),
        Background::Black => gettext("Black Background"),
    }
}

fn layout_name(layout: Layout) -> String {
    match layout {
        Layout::Scrolled => gettext("Scrolled"),
        Layout::Paged => gettext("Paged"),
        Layout::TwoColumns => gettext("Two Columns"),
    }
}

fn layout_key(layout: Layout) -> &'static str {
    match layout {
        Layout::Scrolled => "scrolled",
        Layout::Paged => "paged",
        Layout::TwoColumns => "two",
    }
}

fn layout_icon(layout: Layout) -> &'static str {
    match layout {
        Layout::Scrolled => "view-continuous-symbolic",
        Layout::Paged => "view-paged-symbolic",
        Layout::TwoColumns => "view-dual-symbolic",
    }
}

// --- Two Columns ---------------------------------------------------------------

/// Whether a pane `width` sp wide can hold two columns: each must still hold
/// 50 characters (`design/spec/reader.md`, "Layouts"), and in a narrow window
/// (up to 860 sp) it is one page whatever the width.
///
/// The characters are measured by the page; this is the estimate that the
/// mockup makes (a character is 0.467 of the size of the text) with the room
/// that the margins, the page-turn buttons and the gap between the columns
/// take, so the popover can say so before the page does.
pub fn two_columns_fit(width: i32, settings: &ReaderSettings, window: WindowLayout) -> bool {
    if window == WindowLayout::Pages {
        return false;
    }
    let character = TextSize::BASE_PX * f64::from(settings.size.percent()) / 100.0 * 0.467;
    let margins = settings.margins.get();
    let side = margins.max(68.0);
    let gap = (2.0 * margins).max(56.0);
    let measure = character * settings.column_width.get();
    let each = ((f64::from(width) - 2.0 * side - gap) / 2.0).min(measure);
    each >= character * 50.0
}

// --- The pages -----------------------------------------------------------------

/// Pushes `page` on the navigation view that `from` is in, with the back button
/// and the title around its content.
pub fn push(from: &impl IsA<gtk::Widget>, page: &adw::NavigationPage) {
    let Some(view) = from
        .ancestor(adw::NavigationView::static_type())
        .and_then(|view| view.downcast::<adw::NavigationView>().ok())
    else {
        return;
    };
    frame(&view, page);
    view.push(page);
}

/// Puts the header around the content of `page`, in place: the page is the
/// same one and its title is what a screen reader says.
fn frame(view: &adw::NavigationView, page: &adw::NavigationPage) {
    let content = page.child();
    page.set_child(None::<&gtk::Widget>);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&header(view, &page.title()));
    if let Some(content) = content {
        column.append(&content);
    }
    page.set_child(Some(&column));
}

/// The back button and the title, as a submenu of a `GtkPopoverMenu` draws them.
fn header(view: &adw::NavigationView, title: &str) -> gtk::CenterBox {
    let back = gtk::Button::builder()
        .icon_name("go-previous-symbolic")
        .css_classes(["flat", "circular"])
        .tooltip_text(gettext("Back"))
        .build();
    back.update_property(&[gtk::accessible::Property::Label(&gettext("Back"))]);
    let view = view.downgrade();
    back.connect_clicked(move |_| {
        if let Some(view) = view.upgrade() {
            view.pop();
        }
    });
    let name = gtk::Label::builder()
        .label(title)
        .css_classes(["heading"])
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    // The page's own title is what is read.
    name.update_state(&[gtk::accessible::State::Hidden(true)]);
    // As wide as the back button, so that the title is in the middle.
    let balance = gtk::Box::builder().width_request(34).build();
    let bar = gtk::CenterBox::new();
    bar.add_css_class("reading-header");
    bar.set_start_widget(Some(&back));
    bar.set_center_widget(Some(&name));
    bar.set_end_widget(Some(&balance));
    bar
}

/// A row that opens a page: its name, the value it has now and the arrow.
/// Returns the row and the label of its value.
pub fn page_row(name: &str) -> (gtk::Button, gtk::Label) {
    let label = gtk::Label::builder()
        .label(name)
        .halign(gtk::Align::Start)
        .build();
    let value = gtk::Label::builder()
        .hexpand(true)
        .halign(gtk::Align::End)
        .ellipsize(pango::EllipsizeMode::End)
        .css_classes(["dim-label"])
        .build();
    let arrow = gtk::Image::from_icon_name("go-next-symbolic");
    arrow.add_css_class("dim-label");
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    content.append(&label);
    content.append(&value);
    content.append(&arrow);
    let row = gtk::Button::builder()
        .child(&content)
        .css_classes(["flat", "reading-row"])
        .build();
    (row, value)
}

/// A row that does something: its name and, at the end, its key.
pub fn command_row(name: &str, accelerator: Option<&str>) -> gtk::Button {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    content.append(
        &gtk::Label::builder()
            .label(name)
            .hexpand(true)
            .halign(gtk::Align::Start)
            .build(),
    );
    if let Some(keys) = accelerator.and_then(label_of) {
        content.append(
            &gtk::Label::builder()
                .label(keys)
                .css_classes(["dim-label"])
                .build(),
        );
    }
    gtk::Button::builder()
        .child(&content)
        .css_classes(["flat", "reading-row"])
        .build()
}

/// A key as the person's keyboard writes it ("Ctrl+,"), or `None` when GTK
/// cannot read it.
pub fn label_of(accelerator: &str) -> Option<String> {
    let (key, modifiers) = gtk::accelerator_parse(accelerator)?;
    Some(gtk::accelerator_get_label(key, modifiers).to_string())
}

// --- The main page -----------------------------------------------------------------

/// What the popover is made of and what it hangs on.
pub struct Parts<'a> {
    pub live: &'a Rc<Live>,
    pub services: &'a Services,
    pub state: &'a Rc<State>,
    /// The pane of the reader, whose width says whether Two Columns fits.
    pub pane: &'a gtk::Widget,
    /// Whether the row of the Font is in the page, and the rows of the modes.
    pub font_row: bool,
    pub modes: bool,
}

/// The popover, with its main page.
pub fn popover(parts: &Parts) -> gtk::Popover {
    let view = adw::NavigationView::new();
    view.set_size_request(WIDTH, -1);
    view.set_hhomogeneous(false);
    view.set_vhomogeneous(false);
    view.set_pop_on_escape(false);
    let main = adw::NavigationPage::with_tag(&main_page(parts), &gettext("Reading Settings"), MAIN);
    view.add(&main);

    let popover = gtk::Popover::new();
    popover.set_child(Some(&view));
    popover.add_css_class("reading-popover");
    // Esc goes back one page, and then closes.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = view.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        let Some(view) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let deeper = view.navigation_stack().n_items() > 1;
        if key == gdk::Key::Escape && deeper {
            view.pop();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    popover.add_controller(keys);
    // It opens on its main page, as a menu does.
    let weak = view.downgrade();
    popover.connect_closed(move |_| {
        if let Some(view) = weak.upgrade() {
            view.pop_to_tag(MAIN);
        }
    });
    popover
}

fn main_page(parts: &Parts) -> gtk::Box {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 10);
    page.add_css_class("reading-page");
    page.append(&swatches(parts.live));
    page.append(&size_row(parts.live));
    if parts.font_row {
        page.append(&font_row(parts));
    }
    let (toggle, note) = layout_group(parts);
    page.append(&toggle);
    page.append(&note);

    let pages = gtk::Box::new(gtk::Orientation::Vertical, 0);
    pages.add_css_class("reading-group");
    let (text_layout, _) = page_row(&gettext("Text Layout"));
    let (advanced, _) = page_row(&gettext("Advanced"));
    let fonts = parts.font_row;
    {
        let live = Rc::clone(parts.live);
        text_layout.connect_clicked(move |row| {
            push(row, &super::layout_pages::text_layout(&live));
        });
        let (live, services) = (Rc::clone(parts.live), parts.services.clone());
        advanced.connect_clicked(move |row| {
            push(row, &super::layout_pages::advanced(&live, &services, fonts));
        });
    }
    pages.append(&text_layout);
    pages.append(&advanced);
    page.append(&pages);

    if parts.modes {
        page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let modes = gtk::Box::new(gtk::Orientation::Vertical, 0);
        modes.add_css_class("reading-group");
        for id in [Id::Fullscreen, Id::Zen] {
            let row = command_row(&id.label(), id.def().keys.first().copied());
            row.set_action_name(Some(&id.detailed_name()));
            // The popover closes, so that the page is seen.
            row.connect_clicked(|row| {
                if let Some(popover) = row
                    .ancestor(gtk::Popover::static_type())
                    .and_then(|popover| popover.downcast::<gtk::Popover>().ok())
                {
                    popover.popdown();
                }
            });
            modes.append(&row);
        }
        page.append(&modes);
    }
    page
}

/// The five swatches, in the order of the design: a radio group of buttons,
/// each with its disc, its name and, when it is the one, a check.
fn swatches(live: &Rc<Live>) -> gtk::Box {
    let row = gtk::Box::builder()
        .homogeneous(true)
        .spacing(4)
        .css_classes(["reading-swatches"])
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    row.update_property(&[gtk::accessible::Property::Label(&gettext("Background"))]);
    let syncing = Rc::new(Cell::new(false));
    let mut buttons: Vec<(Background, gtk::ToggleButton)> = Vec::new();
    for background in Background::ALL {
        let button = swatch(background);
        if let Some((_, first)) = buttons.first() {
            button.set_group(Some(first));
        }
        {
            let (live, syncing) = (Rc::clone(live), Rc::clone(&syncing));
            button.connect_toggled(move |button| {
                if button.is_active() && !syncing.get() {
                    live.change(move |settings| settings.background = background);
                }
            });
        }
        row.append(&button);
        buttons.push((background, button));
    }
    let show = {
        let syncing = Rc::clone(&syncing);
        let buttons: Vec<_> = buttons
            .iter()
            .map(|(background, button)| (*background, button.downgrade()))
            .collect();
        move |settings: &ReaderSettings| {
            syncing.set(true);
            for (background, button) in &buttons {
                if let Some(button) = button.upgrade() {
                    button.set_active(*background == settings.background);
                }
            }
            syncing.set(false);
        }
    };
    show(&live.settings());
    live.subscribe(show);
    row
}

/// The name of a background in the classes of the style sheet.
fn key_of(background: Background) -> &'static str {
    match background {
        Background::System => "system",
        Background::Light => "light",
        Background::Sepia => "sepia",
        Background::Dark => "dark",
        Background::Black => "black",
    }
}

fn swatch(background: Background) -> gtk::ToggleButton {
    let key = key_of(background);
    let disc = gtk::Label::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .css_classes(["reading-disc", key])
        .build();
    if background == Background::System {
        // Split light and dark: the first letter on the light half, the second
        // on the dark one.
        disc.set_markup(
            "<span foreground=\"#29292e\">A</span><span foreground=\"#e4e4e4\">a</span>",
        );
    } else {
        disc.set_text("Aa");
    }
    let check = gtk::Image::from_icon_name("object-select-symbolic");
    check.set_halign(gtk::Align::End);
    check.set_valign(gtk::Align::End);
    check.add_css_class("reading-check");
    let stack = gtk::Overlay::new();
    stack.set_child(Some(&disc));
    stack.add_overlay(&check);
    stack.set_halign(gtk::Align::Center);
    let name = gtk::Label::builder()
        .label(background_name(background))
        .css_classes(["reading-swatch-name", "caption"])
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
    content.append(&stack);
    content.append(&name);
    let button = gtk::ToggleButton::builder()
        .child(&content)
        .css_classes(["flat", "reading-swatch"])
        .tooltip_text(background_label(background))
        .build();
    button.update_property(&[gtk::accessible::Property::Label(&background_label(
        background,
    ))]);
    button
}

/// Smaller, the size, larger: a row of three buttons that are letters.
fn size_row(live: &Rc<Live>) -> gtk::Box {
    let smaller = gtk::Button::builder()
        .label("A")
        .css_classes(["reading-smaller"])
        .hexpand(true)
        .build();
    let size = gtk::Button::builder().hexpand(true).build();
    let larger = gtk::Button::builder()
        .label("A")
        .css_classes(["reading-larger"])
        .hexpand(true)
        .build();
    let tip = |id: Id, button: &gtk::Button| {
        let name = id.label();
        let text = match id.def().keys.first().and_then(|keys| label_of(keys)) {
            Some(keys) => format!("{name} ({keys})"),
            None => name.clone(),
        };
        button.set_tooltip_text(Some(&text));
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
    };
    tip(Id::SmallerText, &smaller);
    tip(Id::ResetTextSize, &size);
    tip(Id::LargerText, &larger);
    smaller.connect_clicked({
        let live = Rc::clone(live);
        move |_| smaller_text(&live)
    });
    size.connect_clicked({
        let live = Rc::clone(live);
        move |_| reset_text_size(&live)
    });
    larger.connect_clicked({
        let live = Rc::clone(live);
        move |_| larger_text(&live)
    });

    let row = gtk::Box::builder()
        .css_classes(["linked", "reading-size"])
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    row.update_property(&[gtk::accessible::Property::Label(&gettext("Text Size"))]);
    row.append(&smaller);
    row.append(&size);
    row.append(&larger);
    let show = {
        let (smaller, size, larger) = (smaller.downgrade(), size.downgrade(), larger.downgrade());
        move |settings: &ReaderSettings| {
            let (Some(smaller), Some(size), Some(larger)) =
                (smaller.upgrade(), size.upgrade(), larger.upgrade())
            else {
                return;
            };
            let percent = format!("{}%", settings.size.percent());
            size.set_label(&percent);
            size.update_property(&[gtk::accessible::Property::Description(&percent)]);
            // Each says what it will make of the size.
            for (button, next) in [
                (&smaller, settings.size.down()),
                (&larger, settings.size.up()),
            ] {
                if let Some(next) = next {
                    let said = format!("{}%", next.percent());
                    button.update_property(&[gtk::accessible::Property::Description(&said)]);
                } else {
                    button.reset_property(gtk::AccessibleProperty::Description);
                }
                // A button that goes off with the focus in it leaves the focus
                // nowhere, and the keys (Esc) go nowhere: it goes to the other.
                if next.is_none() && button.has_focus() {
                    // To the row, and not to the other button: a key that is
                    // held would press it and take the size to the other end.
                    if let Some(row) = button.parent() {
                        row.set_focusable(true);
                        row.grab_focus();
                    }
                }
                button.set_sensitive(next.is_some());
            }
        }
    };
    show(&live.settings());
    live.subscribe(show);
    row
}

/// The next size, if there is one. A function of the settings, so that two
/// presses in a row are two steps.
pub fn larger_text(live: &Rc<Live>) {
    live.change(|settings| {
        if let Some(size) = settings.size.up() {
            settings.size = size;
        }
    });
}

/// The previous size, if there is one.
pub fn smaller_text(live: &Rc<Live>) {
    live.change(|settings| {
        if let Some(size) = settings.size.down() {
            settings.size = size;
        }
    });
}

/// 100 %.
pub fn reset_text_size(live: &Rc<Live>) {
    live.change(|settings| settings.size = TextSize::default());
}

/// The Font row: the name of the font of the text in its own face.
fn font_row(parts: &Parts) -> gtk::Box {
    let (row, value) = page_row(&gettext("Font"));
    let services = parts.services.clone();
    row.connect_clicked(move |row| {
        push(row, &super::fonts_page::page(Role::Text, &services));
    });
    let show = {
        let value = value.downgrade();
        move |settings: &ReaderSettings| {
            if let Some(value) = value.upgrade() {
                value.set_label(&font_name(&settings.text_font));
                set_face(&value, font_family(&settings.text_font).as_deref());
            }
        }
    };
    show(&parts.live.settings());
    parts.live.subscribe(show);
    let group = gtk::Box::new(gtk::Orientation::Vertical, 0);
    group.add_css_class("reading-group");
    group.append(&row);
    group
}

/// Scrolled, Paged and Two Columns, with an icon over each name, and under
/// them the reason why Two Columns is off, when it is.
fn layout_group(parts: &Parts) -> (adw::ToggleGroup, gtk::Label) {
    let group = adw::ToggleGroup::builder()
        .homogeneous(true)
        .css_classes(["reading-layout"])
        .build();
    group
        .upcast_ref::<gtk::Widget>()
        .update_property(&[gtk::accessible::Property::Label(&gettext("Page Layout"))]);
    for layout in Layout::ALL {
        let icon = gtk::Image::from_icon_name(layout_icon(layout));
        let name = gtk::Label::builder()
            .label(layout_name(layout))
            .css_classes(["caption-heading"])
            .build();
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(3)
            .valign(gtk::Align::Center)
            .build();
        content.append(&icon);
        content.append(&name);
        let toggle = adw::Toggle::builder()
            .name(layout_key(layout))
            .child(&content)
            .tooltip(layout_name(layout))
            .build();
        group.add(toggle);
    }
    let note = gtk::Label::builder()
        .label(gettext("Two Columns needs a wider window."))
        .css_classes(["caption", "dim-label"])
        .halign(gtk::Align::Start)
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    let syncing = Rc::new(Cell::new(false));
    {
        let (live, syncing) = (Rc::clone(parts.live), Rc::clone(&syncing));
        group.connect_active_name_notify(move |group| {
            if syncing.get() {
                return;
            }
            let layout = Layout::ALL
                .into_iter()
                .find(|layout| group.active_name().as_deref() == Some(layout_key(*layout)));
            if let Some(layout) = layout {
                live.change(move |settings| settings.layout = layout);
            }
        });
    }
    let show = {
        let group = group.downgrade();
        let note = note.downgrade();
        let pane = parts.pane.downgrade();
        let state: Weak<State> = Rc::downgrade(parts.state);
        let syncing = Rc::clone(&syncing);
        move |settings: &ReaderSettings| {
            let (Some(group), Some(note)) = (group.upgrade(), note.upgrade()) else {
                return;
            };
            syncing.set(true);
            group.set_active_name(Some(layout_key(settings.layout)));
            syncing.set(false);
            let window = state
                .upgrade()
                .map_or(WindowLayout::Split, |state| state.data().layout);
            let width = pane.upgrade().map_or(0, |pane| pane.width());
            // A pane that is not on screen yet has no width to judge by.
            let fits = (width == 0 && window == WindowLayout::Split)
                || two_columns_fit(width, settings, window);
            if let Some(toggle) = group.toggle_by_name(layout_key(Layout::TwoColumns)) {
                toggle.set_enabled(fits);
            }
            note.set_visible(!fits);
        }
    };
    show(&parts.live.settings());
    parts.live.subscribe(show.clone());
    // The width and the arrangement of the window change without the settings
    // changing: it is judged again when the window changes its arrangement and
    // when the popover shows.
    {
        let (live, show) = (Rc::clone(parts.live), show.clone());
        parts.state.subscribe(move |_| show(&live.settings()));
    }
    group.connect_map({
        let live = Rc::clone(parts.live);
        move |_| show(&live.settings())
    });
    (group, note)
}

// --- Hanging it on the column ----------------------------------------------------------

/// The popover that closes leaves the keyboard in the article, where Space goes
/// on reading; GTK leaves it on the button, where Space opens the popover again.
/// A dialog that the popover opened, and a widget that the person chose in the
/// meantime, keep it.
fn give_the_keyboard_back(
    popover: &gtk::Popover,
    button: &gtk::MenuButton,
    pane: &adw::ToolbarView,
) {
    let (button, pane) = (button.downgrade(), pane.downgrade());
    popover.connect_closed(move |_| {
        let (button, pane) = (button.clone(), pane.clone());
        // GTK moves the focus to the button while the popover closes.
        glib::idle_add_local_once(move || {
            let (Some(button), Some(pane)) = (button.upgrade(), pane.upgrade()) else {
                return;
            };
            let Some(root) = button.root() else { return };
            let in_a_dialog = root
                .downcast_ref::<adw::ApplicationWindow>()
                .is_some_and(|window| window.visible_dialog().is_some());
            let elsewhere = root.focus().is_some_and(|focus| {
                focus != *button.upcast_ref::<gtk::Widget>() && !focus.is_ancestor(&button)
            });
            if !in_a_dialog && !elsewhere {
                crate::window::focus::into_the_article(&pane);
            }
        });
    });
}

/// The background of the reading is of the whole pane, header and bars with it
/// (`design/spec/reader.md`, "Backgrounds"): the page paints its own, and the
/// class paints what is around it. System is the color of the view, and has no
/// class.
fn paint_the_pane(live: &Rc<Live>, pane: &adw::ToolbarView) {
    let pane = pane.downgrade();
    let paint = move |settings: &ReaderSettings| {
        let Some(pane) = pane.upgrade() else { return };
        for background in Background::ALL {
            let class = format!("reading-on-{}", key_of(background));
            if background == settings.background && background != Background::System {
                pane.add_css_class(&class);
            } else {
                pane.remove_css_class(&class);
            }
        }
    };
    paint(&live.settings());
    live.subscribe(paint);
}

/// The button of the header, which is visible only with an article open, the
/// popover under it and the actions that go with it: Reading Settings, and the
/// size of the text.
pub fn attach(column: &Column) {
    let live = Live::new(column.services);
    paint_the_pane(&live, column.root);
    let button = gtk::MenuButton::builder()
        .icon_name("font-x-generic-symbolic")
        .visible(false)
        .build();
    let name = Id::ReadingSettings.label();
    button.set_tooltip_text(Some(&format!("{name} (R)")));
    button.update_property(&[gtk::accessible::Property::Label(&name)]);
    // The toggle inside a menu button is what a screen reader meets.
    if let Some(toggle) = button.first_child() {
        toggle.update_property(&[gtk::accessible::Property::Label(&name)]);
    }
    let settings = popover(&Parts {
        live: &live,
        services: column.services,
        state: column.state,
        pane: column.body.upcast_ref(),
        font_row: FONT_ROW,
        modes: MODES,
    });
    give_the_keyboard_back(&settings, &button, column.root);
    button.set_popover(Some(&settings));
    column.header.pack_end(&button);

    {
        let button = button.downgrade();
        let show = move |state: &State| {
            if let Some(button) = button.upgrade() {
                button.set_visible(state.data().article.is_some());
            }
        };
        show(column.state);
        column.state.subscribe(show);
    }
    // Whether the layout pages is what the actions of the keys ask of.
    {
        let state = Rc::clone(column.state);
        live.subscribe(move |settings| state.set_paged(settings.layout != Layout::Scrolled));
    }

    let weak = button.downgrade();
    install(&button, column.state, Id::ReadingSettings, move || {
        if let Some(button) = weak.upgrade() {
            button.popup();
        }
    });
    for (id, step) in [
        (Id::LargerText, larger_text as fn(&Rc<Live>)),
        (Id::SmallerText, smaller_text),
        (Id::ResetTextSize, reset_text_size),
    ] {
        let live = Rc::clone(&live);
        install(&button, column.state, id, move || step(&live));
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod pictures;
