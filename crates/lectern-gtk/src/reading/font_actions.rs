// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the two lists of fonts share: the page of the reading popover
//! ([`super::fonts_page`]) and the subpage of Preferences
//! ([`crate::preferences::custom_fonts`]) show the same fonts and do the same
//! things, so that neither copies the other.
//!
//! - **The lines** ([`Line`], [`Face`], [`Pick`], [`Machine`]): plain values,
//!   built by [`lines`] and [`manage_lines`] from the settings, the fonts that
//!   were added and what the computer has. The widgets only draw them.
//! - **The list** ([`FontList`]): a `GtkListBox`, as the design draws it: the
//!   seven fonts that ship and the ones the person added, never a long list. A
//!   change of the lines is made **in the rows that are there**, so the focus
//!   stays where the person put it. A name is a `GtkLabel` with a Pango family
//!   attribute, set as text and never as markup: it comes from a file.
//! - **The things to do**: add a family of the computer with `GtkFontDialog`
//!   ([`choose_installed`]), import a file ([`import_file`]), register the files
//!   with Pango ([`register_file`], [`register_folder`]) and say that a font is
//!   gone ([`missing_font`]).
//! - **The actions** ([`Fonts`]): what the two pages do on the core, in one
//!   place: choose, add a family, import, remove with Undo. Every change goes
//!   to the core, and the list shows what comes back (`reader_settings`,
//!   `reader_fonts` and the event of the core), not what was pressed. A page
//!   that is closed leaves nothing behind: [`Fonts`] holds the pages weakly
//!   and stops listening when the last page lets go of it.
//! - **The words**: one sentence for each thing that can fail (choose, add,
//!   import, remove, bring back), since the core only says which kind of
//!   failure it was and the interface owns what the person reads.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gettextrs::gettext;
use lectern_core::facade::task::Task;
use lectern_core::facade::{Event, FacadeError, ReaderDoor};
use lectern_core::reader::fonts::{FontEntry, FontFormat, FontSource, FontStatus};
use lectern_core::reader::settings::{FontFamily, ReaderSettings, TextFont};
use lectern_core::reader::ReaderError;
use relm4::adw;
use relm4::gtk::prelude::*;
use relm4::gtk::{self, gio, glib, pango};

use super::Role;
use crate::contract::{AppCore, Notice, Services, Toasts};

// --- What the person has added ---------------------------------------------

/// The name that the person's file had, rebuilt: the core keeps a copy under
/// the hash of its bytes and the family is the old name without its extension.
/// `None` for a family of the computer.
pub fn file_name(entry: &FontEntry) -> Option<String> {
    let FontSource::File { file, .. } = &entry.source else {
        return None;
    };
    let extension = match file.format() {
        FontFormat::Ttf => "ttf",
        FontFormat::Otf => "otf",
        FontFormat::Woff2 => "woff2",
    };
    Some(format!("{}.{extension}", entry.family.as_str()))
}

// --- The lines of a list ------------------------------------------------------

/// What choosing a line sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// Heading Font: the headings follow the text.
    Same,
    /// The font of the text, or of the headings.
    Text(TextFont),
    /// Code Font: System Monospace.
    SystemMonospace,
    /// Code Font: a custom family.
    Code(FontFamily),
}

/// A font in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Face {
    /// What choosing it sets; `None` in the list of Preferences, which only
    /// manages.
    pub pick: Option<Pick>,
    /// The name, as text.
    pub name: String,
    /// The family that draws the name, a little larger than the interface so
    /// that the shape of the font is seen; `None` is the font of the
    /// interface, as it is.
    pub family: Option<String>,
    /// The line of words under the name.
    pub note: String,
    /// The note is a warning: the font is gone.
    pub warning: bool,
    /// It is the one in use.
    pub checked: bool,
    /// The button that removes it: the family it removes. Custom fonts only.
    pub remove: Option<FontFamily>,
}

impl Face {
    /// What the row is, apart from what it says now: a row that keeps its key
    /// is the same row, and is changed where it stands.
    fn key(&self) -> String {
        format!("{:?}|{}", self.pick, self.name)
    }
}

/// A line of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// "Custom", above the fonts the person added.
    Caption(String),
    Font(Face),
}

/// What the computer has that the lists name or draw: the document and the
/// monospace font of the desktop, the families that Pango knows, and the
/// family that each imported file gave it (not always the name of the file).
#[derive(Debug, Clone, Default)]
pub struct Machine {
    pub text: String,
    pub monospace: String,
    /// Lower-case names.
    installed: HashSet<String>,
    /// The family that Pango got from the file that carries the name of the
    /// key (the family of the entry).
    registered: HashMap<String, String>,
}

impl Machine {
    /// A machine as a test tells it.
    pub fn new(
        text: &str,
        monospace: &str,
        installed: &[&str],
        registered: &[(&str, &str)],
    ) -> Self {
        Self {
            text: text.to_owned(),
            monospace: monospace.to_owned(),
            installed: installed.iter().map(|name| name.to_lowercase()).collect(),
            registered: registered
                .iter()
                .map(|(entry, family)| ((*entry).to_owned(), (*family).to_owned()))
                .collect(),
        }
    }

    /// This computer: the fonts of the desktop as libadwaita reads them (the
    /// same that System Font draws with), with the design's own as the
    /// fallback.
    pub fn detect() -> Self {
        let style = adw::StyleManager::default();
        Self {
            text: family_of(&style.document_font_name())
                .unwrap_or_else(|| "Adwaita Sans".to_owned()),
            monospace: family_of(&style.monospace_font_name())
                .unwrap_or_else(|| "Adwaita Mono".to_owned()),
            installed: installed_names(),
            registered: FACES.with(|faces| faces.borrow().clone()),
        }
    }

    /// Whether Pango has a family of this name.
    pub fn has(&self, name: &str) -> bool {
        self.installed.contains(&name.to_lowercase())
    }

    /// The family that draws the name of `entry`: the one Pango got when it
    /// took the file, else the name itself when the computer has it, else none
    /// (the interface's font draws it).
    fn face_of(&self, entry: &FontEntry) -> Option<String> {
        self.registered
            .get(entry.family.as_str())
            .cloned()
            .or_else(|| {
                self.has(entry.family.as_str())
                    .then(|| entry.family.as_str().to_owned())
            })
    }
}

/// The family of a description such as "Adwaita Sans 11".
fn family_of(description: &str) -> Option<String> {
    let family = pango::FontDescription::from_string(description).family()?;
    let family = family.split(',').next()?.trim();
    (!family.is_empty()).then(|| family.to_owned())
}

/// The fonts that ship, in the order of the Font page: what choosing one sets,
/// the name shown and the family that its files carry (the Pango family,
/// `reader.md`, "Fonts"). They are read from the catalog of the core, so a font
/// that joins it joins the list with no change here.
fn embedded() -> Vec<(TextFont, String, String)> {
    let catalog = lectern_core::reader::fonts::catalog();
    TextFont::EMBEDDED
        .into_iter()
        .filter_map(|font| {
            let entry = catalog.font_for(&font)?;
            Some((font, entry.name.clone(), entry.family.clone()))
        })
        .collect()
}

/// The line under the name of a font that ships, by its place in the catalog.
fn embedded_note(font: &TextFont) -> String {
    let id = lectern_core::reader::fonts::catalog()
        .font_for(font)
        .map_or("", |entry| entry.id.as_str());
    match id {
        "literata" => gettext("Made for long reading on screens"),
        "source-serif" => gettext("A sturdy text serif with optical sizes"),
        "newsreader" => gettext("An editorial serif, made for news"),
        "charis" => gettext("A wide, robust book face"),
        "atkinson" => gettext("Distinct letters, made for low vision"),
        "inter" => gettext("A neutral sans made for screens"),
        "lexend" => gettext("Letter shapes made to be read with ease"),
        _ => String::new(),
    }
}

/// Where the list is shown: the popover chooses a font, Preferences manages
/// the ones added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Choose,
    Manage,
}

/// The note under a custom font, and whether it is a warning.
///
/// A file that is gone and a family that is no longer installed are warnings,
/// and the words that say it come first. The popover says where a font is from
/// in a few words; Preferences also names the file.
fn custom_note(custom: &FontEntry, mode: Mode, machine: &Machine) -> (String, bool) {
    let name = file_name(custom).unwrap_or_default();
    match &custom.source {
        FontSource::Installed if !machine.has(custom.family.as_str()) => {
            (gettext("Not installed on this computer"), true)
        }
        FontSource::Installed => match mode {
            Mode::Choose => (gettext("From your system"), false),
            Mode::Manage => (gettext("Installed on this computer"), false),
        },
        FontSource::File {
            status: FontStatus::Missing,
            ..
        } => match mode {
            Mode::Choose => (gettext("Missing file"), true),
            Mode::Manage => (gettext("Missing file, {}").replace("{}", &name), true),
        },
        FontSource::File { .. } => match mode {
            Mode::Choose => (gettext("From a file"), false),
            Mode::Manage => (gettext("From a file, {}").replace("{}", &name), false),
        },
    }
}

fn custom_face(
    custom: &FontEntry,
    mode: Mode,
    pick: Option<Pick>,
    checked: bool,
    machine: &Machine,
) -> Face {
    let (note, warning) = custom_note(custom, mode, machine);
    Face {
        pick,
        name: custom.family.as_str().to_owned(),
        family: machine.face_of(custom),
        note,
        warning,
        checked,
        remove: Some(custom.family.clone()),
    }
}

/// The lines of the list of one role, in the order of the design
/// (`reader.md`, "Reading settings"): for the text, the six fonts, System Font
/// and, under "Custom", the ones the person added; for the headings, Same as
/// Text first and then the same; for the code, System Monospace and then the
/// custom ones.
pub fn lines(
    role: Role,
    settings: &ReaderSettings,
    customs: &[FontEntry],
    machine: &Machine,
) -> Vec<Line> {
    let mut lines = Vec::new();
    // The font that is in use, for the check.
    let in_use = |font: &TextFont| match role {
        Role::Text => &settings.text_font == font,
        Role::Heading => settings.heading_font.as_ref() == Some(font),
        Role::Code => false,
    };
    match role {
        Role::Heading => lines.push(Line::Font(Face {
            pick: Some(Pick::Same),
            name: gettext("Same as Text"),
            family: None,
            note: gettext("Follows the text font"),
            warning: false,
            checked: settings.heading_font.is_none(),
            remove: None,
        })),
        Role::Code => lines.push(Line::Font(Face {
            pick: Some(Pick::SystemMonospace),
            name: gettext("System Monospace"),
            family: Some(machine.monospace.clone()),
            note: gettext("{}, from your settings").replace("{}", &machine.monospace),
            warning: false,
            checked: settings.code_font.is_none(),
            remove: None,
        })),
        Role::Text => {}
    }
    if role != Role::Code {
        for (font, name, family) in embedded() {
            lines.push(Line::Font(Face {
                pick: Some(Pick::Text(font.clone())),
                name,
                family: Some(family),
                note: embedded_note(&font),
                warning: false,
                checked: in_use(&font),
                remove: None,
            }));
        }
        lines.push(Line::Font(Face {
            pick: Some(Pick::Text(TextFont::System)),
            name: gettext("System Font"),
            family: Some(machine.text.clone()),
            note: gettext("{}, from your settings").replace("{}", &machine.text),
            warning: false,
            checked: in_use(&TextFont::System),
            remove: None,
        }));
    }
    if !customs.is_empty() {
        lines.push(Line::Caption(gettext("Custom")));
    }
    for custom in customs {
        let (pick, checked) = if role == Role::Code {
            (
                Pick::Code(custom.family.clone()),
                settings.code_font.as_ref() == Some(&custom.family),
            )
        } else {
            let font = TextFont::Custom(custom.family.clone());
            let checked = in_use(&font);
            (Pick::Text(font), checked)
        };
        lines.push(Line::Font(custom_face(
            custom,
            Mode::Choose,
            Some(pick),
            checked,
            machine,
        )));
    }
    lines
}

/// The lines of the list of Preferences: only the fonts the person added, to
/// remove.
pub fn manage_lines(customs: &[FontEntry], machine: &Machine) -> Vec<Line> {
    customs
        .iter()
        .map(|custom| Line::Font(custom_face(custom, Mode::Manage, None, false, machine)))
        .collect()
}

/// The lines without a mark: what the list shows until the core has said what
/// is in use.
pub fn unmarked(lines: Vec<Line>) -> Vec<Line> {
    lines
        .into_iter()
        .map(|line| match line {
            Line::Font(face) => Line::Font(Face {
                checked: false,
                ..face
            }),
            caption @ Line::Caption(_) => caption,
        })
        .collect()
}

/// The words of the button that removes a font, and its name for the screen
/// reader: "Remove Noto Serif".
pub fn remove_label(name: &str) -> String {
    gettext("Remove {}").replace("{}", name)
}

// --- The list ------------------------------------------------------------------

type OnPick = Box<dyn Fn(Pick)>;
type OnRemove = Box<dyn Fn(FontFamily)>;

/// What the rows call when the person acts.
#[derive(Default)]
struct Handlers {
    pick: RefCell<Option<OnPick>>,
    remove: RefCell<Option<OnRemove>>,
}

/// What the person sees of a row: the caption "Custom" when it is the first of
/// those, then the name above the note, the button that removes and the check.
struct Row {
    widget: gtk::ListBoxRow,
    caption: gtk::Label,
    name: gtk::Label,
    note: gtk::Label,
    remove: gtk::Button,
    check: gtk::Image,
    /// What it shows now, for what a press of it does.
    face: RefCell<Face>,
}

struct Inner {
    mode: Mode,
    column: gtk::Box,
    scroller: gtk::ScrolledWindow,
    list: gtk::ListBox,
    problem: gtk::Label,
    rows: RefCell<Vec<Rc<Row>>>,
    shown: RefCell<Vec<Line>>,
    handlers: Handlers,
    /// The chosen row is to be brought into view, as soon as the list is laid
    /// out: when it is shown for the first time.
    scroll_wanted: Cell<bool>,
    /// Where the list was put by the last scroll of this code: while the value
    /// is still that one the person has not moved it, and a change of the size
    /// of the rows (their text wraps once the width is known) puts the chosen
    /// row in the middle again.
    scroll_put: Cell<Option<f64>>,
}

/// The list of fonts: a `GtkListBox` in a scrolled window, for the two pages.
pub struct FontList(Rc<Inner>);

impl FontList {
    /// The tallest the list grows before it scrolls.
    const HEIGHT: i32 = 430;

    /// An empty list, to fill with [`set_lines`](Self::set_lines).
    pub fn new(mode: Mode) -> Self {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(true)
            .css_classes(["font-list"])
            .build();
        if mode == Mode::Manage {
            list.add_css_class("boxed-list");
        }
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(Self::HEIGHT)
            .visible(false)
            .build();
        let problem = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["caption", "warning"])
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .visible(false)
            .build();
        column.append(&scroller);
        column.append(&problem);
        let inner = Rc::new(Inner {
            mode,
            column,
            scroller,
            list,
            problem,
            rows: RefCell::default(),
            shown: RefCell::default(),
            handlers: Handlers::default(),
            scroll_wanted: Cell::new(false),
            scroll_put: Cell::new(None),
        });
        inner.list.connect_row_activated({
            let inner = Rc::downgrade(&inner);
            move |_, row| {
                let Some(inner) = inner.upgrade() else { return };
                let pick = usize::try_from(row.index())
                    .ok()
                    .and_then(|at| inner.rows.borrow().get(at).cloned())
                    .and_then(|row| row.face.borrow().pick.clone());
                let handler = inner.handlers.pick.borrow();
                if let (Some(pick), Some(handler)) = (pick, handler.as_ref()) {
                    handler(pick);
                }
            }
        });
        // The chosen row is in sight when the list is shown: the list has no
        // size before it is laid out, so it is done when the adjustment says
        // that it has one, and when the list appears.
        let weak = Rc::downgrade(&inner);
        inner.scroller.vadjustment().connect_changed(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.scroll_if_wanted();
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.scroller.connect_map(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.scroll_wanted.set(true);
                inner.scroll_if_wanted();
            }
        });
        Self(inner)
    }

    /// The widget to put in a page: the list and, under it, the sentence that
    /// says that the fonts could not be read.
    pub fn widget(&self) -> &gtk::Box {
        &self.0.column
    }

    /// The scrolled window of the list.
    pub fn scroller(&self) -> &gtk::ScrolledWindow {
        &self.0.scroller
    }

    /// The list, for its focus and its tests.
    pub fn view(&self) -> &gtk::ListBox {
        &self.0.list
    }

    /// What is called when a font is chosen.
    pub fn connect_pick(&self, handler: impl Fn(Pick) + 'static) {
        *self.0.handlers.pick.borrow_mut() = Some(Box::new(handler));
    }

    /// What is called when the button of a font is pressed.
    pub fn connect_remove(&self, handler: impl Fn(FontFamily) + 'static) {
        *self.0.handlers.remove.borrow_mut() = Some(Box::new(handler));
    }

    /// The lines on show now.
    pub fn lines(&self) -> Vec<Line> {
        self.0.shown.borrow().clone()
    }

    /// Says that the fonts could not be read, or takes it back.
    pub fn set_problem(&self, problem: Option<&str>) {
        self.0.problem.set_text(problem.unwrap_or_default());
        self.0.problem.set_visible(problem.is_some());
        self.0.show_column();
    }

    /// Shows `lines`. A row that stays is changed where it stands, so a
    /// choice moves neither the list nor the focus; only the rows that come
    /// and go are made and unmade, and the focus of a row that went goes to its
    /// neighbour.
    pub fn set_lines(&self, lines: Vec<Line>) {
        let inner = &self.0;
        let entries = fold(&lines);
        let focused = inner.focused();
        let rows_before = inner.rows.borrow().len();
        let (prefix, removed, added);
        {
            let mut rows = inner.rows.borrow_mut();
            let old: Vec<String> = rows.iter().map(|row| row.face.borrow().key()).collect();
            let new: Vec<String> = entries.iter().map(|(_, face)| face.key()).collect();
            prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
            let suffix = old[prefix..]
                .iter()
                .rev()
                .zip(new[prefix..].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            removed = old.len() - prefix - suffix;
            added = new.len() - prefix - suffix;
            for (at, (heading, face)) in entries.iter().enumerate() {
                if at < prefix {
                    rows[at].fill(heading.as_deref(), face);
                } else if at >= new.len() - suffix {
                    rows[old.len() - (new.len() - at)].fill(heading.as_deref(), face);
                }
            }
            for gone in rows.drain(prefix..prefix + removed) {
                inner.list.remove(&gone.widget);
            }
            for (offset, (heading, face)) in entries[prefix..prefix + added].iter().enumerate() {
                let row = inner.make_row(heading.as_deref(), face);
                inner
                    .list
                    .insert(&row.widget, i32::try_from(prefix + offset).unwrap_or(-1));
                rows.insert(prefix + offset, row);
            }
        }
        // The row that had the focus went: the focus goes where the row was,
        // which is its neighbour now.
        if focused.is_some_and(|at| at >= prefix && at < prefix + removed) {
            let rows = inner.rows.borrow();
            if let Some(row) = rows.get(prefix).or_else(|| rows.last()) {
                row.widget.grab_focus();
            }
        }
        *inner.shown.borrow_mut() = lines;
        inner.scroller.set_visible(!entries.is_empty());
        inner.show_column();
        if rows_before == 0 && !entries.is_empty() {
            inner.scroll_wanted.set(true);
            inner.scroll_if_wanted();
        }
    }
}

/// The lines as rows: the caption "Custom" is not a row of its own, it is the
/// head of the row that follows it (a row that the keyboard has to skip and a
/// screen reader has to read would be one more thing to get wrong).
fn fold(lines: &[Line]) -> Vec<(Option<String>, Face)> {
    let mut heading = None;
    let mut entries = Vec::new();
    for line in lines {
        match line {
            Line::Caption(text) => heading = Some(text.clone()),
            Line::Font(face) => entries.push((heading.take(), face.clone())),
        }
    }
    entries
}

impl Inner {
    fn show_column(&self) {
        // The flag of each widget itself: `is_visible` also asks the parents,
        // and the column is the parent that this decides.
        let flag = |widget: &gtk::Widget| widget.property::<bool>("visible");
        self.column
            .set_visible(flag(self.scroller.upcast_ref()) || flag(self.problem.upcast_ref()));
    }

    /// The place, in the list, of the row that has the focus.
    fn focused(&self) -> Option<usize> {
        let focus = self.list.root()?.focus()?;
        let row = focus
            .ancestor(gtk::ListBoxRow::static_type())
            .and_downcast::<gtk::ListBoxRow>()?;
        (row.parent().as_ref() == Some(self.list.upcast_ref::<gtk::Widget>()))
            .then(|| usize::try_from(row.index()).ok())
            .flatten()
    }

    fn make_row(self: &Rc<Self>, heading: Option<&str>, face: &Face) -> Rc<Row> {
        let caption = gtk::Label::builder()
            .xalign(0.0)
            .css_classes(["caption-heading", "dim-label", "font-caption"])
            .build();
        let name = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .build();
        let note = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .css_classes(["caption"])
            .build();
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        text.append(&name);
        text.append(&note);
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .css_classes(["flat", "circular"])
            .valign(gtk::Align::Center)
            .focus_on_click(false)
            .build();
        let check = gtk::Image::builder()
            .icon_name("object-select-symbolic")
            .css_classes(["accent"])
            .valign(gtk::Align::Center)
            .build();
        // The person does not meet the check as a picture: the row says which
        // is the chosen one.
        check.update_state(&[gtk::accessible::State::Hidden(true)]);
        let line = gtk::Box::builder()
            .spacing(8)
            .css_classes(["font-row"])
            .build();
        line.append(&text);
        line.append(&remove);
        if self.mode == Mode::Choose {
            line.append(&check);
        }
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        body.append(&caption);
        body.append(&line);
        let widget = gtk::ListBoxRow::builder().child(&body).build();
        let row = Rc::new(Row {
            widget,
            caption,
            name,
            note,
            remove,
            check,
            face: RefCell::new(face.clone()),
        });
        let (inner, weak) = (Rc::downgrade(self), Rc::downgrade(&row));
        row.remove.connect_clicked(move |_| {
            let (Some(inner), Some(row)) = (inner.upgrade(), weak.upgrade()) else {
                return;
            };
            let family = row.face.borrow().remove.clone();
            let handler = inner.handlers.remove.borrow();
            if let (Some(family), Some(handler)) = (family, handler.as_ref()) {
                handler(family);
            }
        });
        let weak = Rc::downgrade(&row);
        row.widget.connect_map(move |_| {
            if let Some(row) = weak.upgrade() {
                row.sync_selected();
            }
        });
        row.fill(heading, face);
        row
    }

    /// Brings the chosen row into view, if the list is laid out. The row is
    /// put in the middle of what is seen, as far as the list lets it.
    fn scroll_if_wanted(&self) {
        let adjustment = self.scroller.vadjustment();
        if let Some(put) = self.scroll_put.get() {
            if (adjustment.value() - put).abs() > 0.5 {
                // The person moved the list: it is theirs now.
                self.scroll_put.set(None);
                self.scroll_wanted.set(false);
            }
        }
        if !self.scroll_wanted.get() {
            return;
        }
        if adjustment.page_size() <= 0.0 || adjustment.upper() <= 0.0 {
            return;
        }
        let rows = self.rows.borrow();
        let Some(row) = rows.iter().find(|row| row.face.borrow().checked) else {
            self.scroll_wanted.set(false);
            return;
        };
        let Some(bounds) = row.widget.compute_bounds(&self.list) else {
            return;
        };
        let middle = f64::from(bounds.y()) + f64::from(bounds.height()) / 2.0;
        let top = (middle - adjustment.page_size() / 2.0)
            .clamp(0.0, (adjustment.upper() - adjustment.page_size()).max(0.0));
        adjustment.set_value(top);
        // Kept wanted: the rows may still change their height; the next
        // change of the size looks again, until the person scrolls.
        self.scroll_put.set(Some(adjustment.value()));
    }
}

impl Row {
    /// Shows `face` in the row: what it says to the eyes and to a screen
    /// reader, which hears its name, what the line under it says, and whether
    /// it is the one in use.
    fn fill(&self, heading: Option<&str>, face: &Face) {
        self.caption.set_visible(heading.is_some());
        self.caption.set_text(heading.unwrap_or_default());
        self.name.set_text(&face.name);
        own_face(&self.name, face.family.as_deref());
        self.note.set_text(&face.note);
        self.note.set_visible(!face.note.is_empty());
        if face.warning {
            self.note.remove_css_class("dim-label");
            self.note.add_css_class("warning");
        } else {
            self.note.add_css_class("dim-label");
            self.note.remove_css_class("warning");
        }
        self.remove.set_visible(face.remove.is_some());
        if let Some(family) = &face.remove {
            let label = remove_label(family.as_str());
            self.remove.set_tooltip_text(Some(&label));
            self.remove
                .update_property(&[gtk::accessible::Property::Label(&label)]);
        }
        self.check.set_opacity(if face.checked { 1.0 } else { 0.0 });
        self.widget.set_activatable(face.pick.is_some());
        self.widget
            .update_property(&[gtk::accessible::Property::Label(&face.name)]);
        if face.note.is_empty() {
            self.widget
                .reset_property(gtk::AccessibleProperty::Description);
        } else {
            self.widget
                .update_property(&[gtk::accessible::Property::Description(&face.note)]);
        }
        *self.face.borrow_mut() = face.clone();
        self.sync_selected();
    }

    /// Tells a screen reader whether this is the font in use. Done again when
    /// the row is mapped: the toolkit forgets what a row said before it had
    /// its accessibility context.
    fn sync_selected(&self) {
        let chosen = {
            let face = self.face.borrow();
            face.pick.is_some() && face.checked
        };
        if chosen {
            self.widget
                .update_state(&[gtk::accessible::State::Selected(Some(true))]);
        } else {
            self.widget.reset_state(gtk::AccessibleState::Selected);
        }
    }
}

/// Draws `label` in `family`, a little larger than the interface so that the
/// shape of the font is seen, or in the interface font when there is none. The
/// name is a family, never markup.
pub fn own_face(label: &gtk::Label, family: Option<&str>) {
    let attributes = pango::AttrList::new();
    if let Some(family) = family {
        attributes.insert(pango::AttrString::new_family(family));
        attributes.insert(pango::AttrFloat::new_scale(1.2));
    }
    label.set_attributes(Some(&attributes));
}

// --- The families the system has, and the files of the app --------------------

/// The font map that GTK draws with.
fn font_map() -> Option<pango::FontMap> {
    gtk::Label::new(None).pango_context().font_map()
}

/// The names of the families that Pango has.
fn family_names() -> HashSet<String> {
    font_map().map_or_else(HashSet::new, |map| {
        map.list_families()
            .iter()
            .map(|family| family.name().to_string())
            .collect()
    })
}

/// Whether Pango knows a family by this name: the only way to tell that a
/// family chosen with `GtkFontDialog` is gone (`plans/TAR-085.md`, question 5).
pub fn family_installed(name: &str) -> bool {
    family_names()
        .iter()
        .any(|family| family.eq_ignore_ascii_case(name))
}

/// The lower-case names of the families that Pango has, to ask many at once:
/// one list for a whole list of fonts, not one for each line.
pub fn installed_names() -> HashSet<String> {
    family_names()
        .iter()
        .map(|family| family.to_lowercase())
        .collect()
}

/// What Pango did with a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    /// Pango took the file.
    pub accepted: bool,
    /// The family that the file added, which is not always the name of the
    /// file, and is none when the family was there before or the file adds
    /// none (Pango takes only SFNT files: an imported WOFF2 is accepted
    /// without error and adds no family).
    pub family: Option<String>,
}

/// Registers a font file with Pango, so that GTK draws its family. The page
/// does not need it: `lectern://fonts/…` serves it there.
pub fn register_file(path: &Path) -> Registered {
    use pango::prelude::FontMapExt;
    let Some(map) = font_map() else {
        return Registered {
            accepted: false,
            family: None,
        };
    };
    let before = family_names();
    let accepted = map.add_font_file(path).is_ok();
    let mut added: Vec<String> = family_names().difference(&before).cloned().collect();
    added.sort();
    Registered {
        accepted,
        family: added.into_iter().next(),
    }
}

/// Registers every TTF and OTF file of `folder`, the fonts the app ships, at
/// the start of the app.
pub fn register_folder(folder: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    extension.eq_ignore_ascii_case("ttf") || extension.eq_ignore_ascii_case("otf")
                })
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .filter(|file| register_file(file).accepted)
        .count()
}

thread_local! {
    /// The files given to Pango already, with the family each one added: a file
    /// given twice would be a family twice.
    static REGISTERED: RefCell<HashMap<PathBuf, Option<String>>> = RefCell::default();
    /// The family that Pango got from the file of each font that was added,
    /// by the family of the entry: what draws its name.
    static FACES: RefCell<HashMap<String, String>> = RefCell::default();
}

/// Gives to Pango the files of the fonts that are there, once each, and says
/// how many it gave now.
pub fn register_present(customs: &[FontEntry]) -> usize {
    let mut given = 0;
    for custom in customs {
        let FontSource::File {
            path,
            status: FontStatus::Present,
            ..
        } = &custom.source
        else {
            continue;
        };
        let known = REGISTERED.with(|known| known.borrow().get(path).cloned());
        let family = if let Some(family) = known {
            family
        } else {
            let family = register_file(path).family;
            REGISTERED.with(|known| known.borrow_mut().insert(path.clone(), family.clone()));
            given += 1;
            family
        };
        if let Some(family) = family {
            FACES.with(|faces| {
                faces
                    .borrow_mut()
                    .insert(custom.family.as_str().to_owned(), family);
            });
        }
    }
    given
}

// --- The dialogs ----------------------------------------------------------------

/// The window that holds `widget`, the parent of a dialog.
fn window_of(widget: &impl IsA<gtk::Widget>) -> Option<gtk::Window> {
    widget.root().and_downcast::<gtk::Window>()
}

/// Opens `GtkFontDialog` for any installed family, those of
/// `~/.local/share/fonts` too, and calls `done` with the one chosen. Closing
/// the dialog calls nothing.
pub fn choose_installed(from: &impl IsA<gtk::Widget>, done: impl FnOnce(FontFamily) + 'static) {
    let dialog = gtk::FontDialog::new();
    dialog.set_modal(true);
    dialog.set_title(&gettext("Choose an Installed Font"));
    dialog.choose_family(
        window_of(from).as_ref(),
        None::<&pango::FontFamily>,
        gio::Cancellable::NONE,
        move |chosen| {
            if let Some(family) = chosen
                .ok()
                .and_then(|family| FontFamily::new(&family.name()))
            {
                done(family);
            }
        },
    );
}

/// The filter of the file chooser: `.ttf`, `.otf` and `.woff2`.
pub fn font_filter() -> gtk::FileFilter {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&gettext("Font Files")));
    for suffix in ["ttf", "otf", "woff2"] {
        filter.add_suffix(suffix);
    }
    filter
}

/// Opens `GtkFileDialog` for a font file, through the portal, and calls `done`
/// with its path. Closing the dialog calls nothing.
pub fn import_file(from: &impl IsA<gtk::Widget>, done: impl FnOnce(PathBuf) + 'static) {
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    let filter = font_filter();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title(gettext("Import a Font File"))
        .modal(true)
        .filters(&filters)
        .default_filter(&filter)
        .build();
    dialog.open(
        window_of(from).as_ref(),
        gio::Cancellable::NONE,
        move |chosen| {
            if let Some(path) = chosen.ok().and_then(|file| file.path()) {
                done(path);
            }
        },
    );
}

/// How the two dialogs are opened: the system's, or a test's, which answers at
/// once (a portal does not open on the headless display).
#[derive(Clone)]
pub struct Dialogs {
    pub choose: Opener<FontFamily>,
    pub import: Opener<PathBuf>,
}

/// A dialog: opened from a widget, it calls what it is given with the answer.
pub type Opener<T> = Rc<dyn Fn(&gtk::Widget, Box<dyn FnOnce(T)>)>;

impl Dialogs {
    /// `GtkFontDialog` and `GtkFileDialog`.
    pub fn system() -> Self {
        Self {
            choose: Rc::new(choose_installed),
            import: Rc::new(import_file),
        }
    }
}

// --- The words -------------------------------------------------------------------

/// What an import that did not go through says, as a sentence of the
/// interface: the core only says which kind of failure it was. The copy that
/// fails is one sentence for its two causes (the core does not tell them
/// apart): the file, or the room on the disk.
pub fn import_failed(error: &FacadeError) -> String {
    match reader_error(error) {
        Some(ReaderError::Font) => {
            gettext("That file is not a font Lectern can use. Choose a TTF, OTF or WOFF2 file.")
        }
        Some(ReaderError::FontTooLarge) => gettext("That font file is too large to import."),
        Some(ReaderError::FontDuplicate) => gettext("That font is already in the list."),
        Some(ReaderError::Io(_)) => {
            gettext("The file could not be copied. Check the file and the room on the disk.")
        }
        _ => gettext("Lectern could not import the font."),
    }
}

/// What adding a family of the computer that did not go through says.
pub fn add_failed(error: &FacadeError) -> String {
    match reader_error(error) {
        Some(ReaderError::FontDuplicate) => gettext("That font is already in the list."),
        _ => gettext("Lectern could not add the font."),
    }
}

/// What a choice that the core refused says.
pub fn pick_failed() -> String {
    gettext("Lectern could not change the font.")
}

/// What a removal that did not go through says.
pub fn remove_failed() -> String {
    gettext("Lectern could not remove the font.")
}

/// What Undo of a removal that did not go through says.
pub fn restore_failed() -> String {
    gettext("Lectern could not bring the font back.")
}

/// What a list says when it could not read the fonts.
pub fn read_failed() -> String {
    gettext("The fonts could not be read.")
}

fn reader_error(error: &FacadeError) -> Option<&ReaderError> {
    match error {
        FacadeError::Reader(error) => Some(error),
        _ => None,
    }
}

/// The toast of a removed font: it names the font, so that Undo is never about
/// another one.
pub fn removed_text(family: &FontFamily) -> String {
    gettext("“{}” removed").replace("{}", family.as_str())
}

/// The toast of a font that is in the settings and is gone: the reader shows
/// Literata and says so (`reader.md`, "Reading settings").
pub fn missing_text(family: &FontFamily) -> String {
    gettext("“{}” is missing; showing Literata").replace("{}", family.as_str())
}

/// The label of the button of the toast of a missing font.
pub fn choose_font_label() -> String {
    gettext("Choose Font…")
}

/// The custom font that the text uses and that is gone, if any: the one the
/// toast names. The heading and the code fonts that are gone fall back to the
/// text font, and the page shows Literata only for the text.
pub fn missing_font(
    settings: &ReaderSettings,
    customs: &[FontEntry],
    installed: &dyn Fn(&str) -> bool,
) -> Option<FontFamily> {
    let TextFont::Custom(family) = &settings.text_font else {
        return None;
    };
    let gone = match customs.iter().find(|custom| &custom.family == family) {
        Some(FontEntry {
            source:
                FontSource::File {
                    status: FontStatus::Missing,
                    ..
                },
            ..
        }) => true,
        Some(FontEntry {
            source: FontSource::File { .. },
            ..
        }) => false,
        // A family of the computer, or a name that is not in the list at all:
        // only Pango can say whether it is there.
        Some(_) | None => !installed(family.as_str()),
    };
    gone.then(|| family.clone())
}

// --- The actions -----------------------------------------------------------------

/// Whether the core has said what the lists show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Load {
    /// Not yet: the lists show no mark, since they do not know what is in use.
    #[default]
    Waiting,
    Ready,
    /// The last read failed: the lists say so, and show no mark.
    Failed,
}

/// What the lists show: the settings as the core keeps them, and the fonts the
/// person added.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub load: Load,
    pub settings: ReaderSettings,
    pub customs: Vec<FontEntry>,
}

/// The lines of the page of `role` for `state`: with no mark until the core has
/// said what is in use.
pub fn choose_lines(role: Role, state: &State, machine: &Machine) -> Vec<Line> {
    let lines = lines(role, &state.settings, &state.customs, machine);
    if state.load == Load::Ready {
        lines
    } else {
        unmarked(lines)
    }
}

/// What choosing the family `family` sets, on the page of `role`.
pub fn pick_for(role: Role, family: &FontFamily) -> Pick {
    match role {
        Role::Code => Pick::Code(family.clone()),
        Role::Text | Role::Heading => Pick::Text(TextFont::Custom(family.clone())),
    }
}

/// Puts `pick` in `settings`, for the page of `role`. A pick that does not
/// belong to the role changes nothing.
pub fn apply(role: Role, pick: Pick, settings: &mut ReaderSettings) {
    match (role, pick) {
        (Role::Text, Pick::Text(font)) => settings.text_font = font,
        (Role::Heading, Pick::Same) => settings.heading_font = None,
        (Role::Heading, Pick::Text(font)) => settings.heading_font = Some(font),
        (Role::Code, Pick::SystemMonospace) => settings.code_font = None,
        (Role::Code, Pick::Code(family)) => settings.code_font = Some(family),
        _ => {}
    }
}

/// What a page does when the state changes.
type View = Rc<dyn Fn(&State)>;

/// What the pages do on the core, in one place: the state that the lists show,
/// kept true by the events of the core, and the commands. A page holds an `Rc`
/// of it (the page, not the list: the list holds it only weakly, so that page
/// and actions go together); it listens to the core for as long as a page holds
/// it, and no longer.
pub struct Fonts {
    core: AppCore,
    toasts: Toasts,
    state: RefCell<State>,
    views: RefCell<Vec<View>>,
    /// What the person asked for since the start, counted: a choice, or the
    /// wish to have the font that is being imported. An import that ends
    /// chooses its font only if nothing was asked for since it began.
    asked: Cell<u64>,
    listener: RefCell<Option<glib::JoinHandle<()>>>,
}

impl Drop for Fonts {
    fn drop(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener.abort();
        }
    }
}

impl Fonts {
    /// The actions on `core`, listening to it for as long as the result lives.
    pub fn new(core: AppCore, toasts: Toasts) -> Rc<Self> {
        let fonts = Rc::new(Self {
            core,
            toasts,
            state: RefCell::default(),
            views: RefCell::default(),
            asked: Cell::new(0),
            listener: RefCell::new(None),
        });
        let weak = Rc::downgrade(&fonts);
        let mut events = fonts.core.subscribe();
        let listener = relm4::spawn_local(async move {
            // The first event is a Reload: the first load is the same code as
            // every later one.
            while let Some(event) = events.next().await {
                let Some(fonts) = weak.upgrade() else { break };
                if matches!(event, Event::Reload | Event::ReaderSettingsChanged) {
                    fonts.reload().await;
                }
            }
        });
        *fonts.listener.borrow_mut() = Some(listener);
        fonts
    }

    /// The actions of the pages of `services`.
    pub fn of(services: &Services) -> Rc<Self> {
        Self::new(services.core.clone(), services.toasts.clone())
    }

    /// Calls `view` now and each time the state changes.
    pub fn watch(&self, view: impl Fn(&State) + 'static) {
        let view: View = Rc::new(view);
        view(&self.state.borrow());
        self.views.borrow_mut().push(view);
    }

    /// What the lists show now.
    pub fn state(&self) -> State {
        self.state.borrow().clone()
    }

    fn show(&self) {
        let state = self.state();
        let views: Vec<_> = self.views.borrow().clone();
        for view in views {
            view(&state);
        }
    }

    /// Asks the core for the settings and the fonts, and shows them. A read
    /// that fails is said, and takes the marks away: the list does not know
    /// what is in use.
    pub async fn reload(&self) {
        let (settings, customs) = (self.core.reader_settings(), self.core.reader_fonts());
        let (settings, customs) = (settings.await, customs.await);
        if let (Ok(settings), Ok(customs)) = (settings, customs) {
            register_present(&customs);
            *self.state.borrow_mut() = State {
                load: Load::Ready,
                settings,
                customs,
            };
        } else {
            self.state.borrow_mut().load = Load::Failed;
        }
        self.show();
    }

    /// Sets the font that `pick` is, for `role`. The core reads, changes and
    /// writes in one transaction; the list shows what it answers.
    pub fn pick(self: &Rc<Self>, role: Role, pick: Pick) {
        self.asked.set(self.asked.get() + 1);
        let task = self.core.change_reader_settings(Box::new(move |settings| {
            apply(role, pick, settings);
        }));
        let fonts = Rc::clone(self);
        relm4::spawn_local(async move {
            match task.await {
                Ok(settings) => {
                    {
                        let mut state = fonts.state.borrow_mut();
                        state.settings = settings;
                        state.load = Load::Ready;
                    }
                    fonts.show();
                }
                Err(_) => fonts.toasts.show(Notice::plain(pick_failed())),
            }
        });
    }

    /// Adds a family of the computer, and chooses it for `role` when there is
    /// one: on a page of the popover the font that was asked for is the one in
    /// use; in Preferences it only joins the list.
    pub fn add_installed(self: &Rc<Self>, role: Option<Role>, family: FontFamily) {
        let task = self.core.add_installed_font(family);
        self.added(role, task, add_failed);
    }

    /// Imports a file, registers it with Pango and chooses it for `role`, as
    /// [`add_installed`](Self::add_installed) does.
    pub fn import(self: &Rc<Self>, role: Option<Role>, path: PathBuf) {
        let task = self.core.import_font(path);
        self.added(role, task, import_failed);
    }

    fn added(
        self: &Rc<Self>,
        role: Option<Role>,
        task: Task<FontEntry>,
        failed: fn(&FacadeError) -> String,
    ) {
        // Asking for a font is asking: a choice made while this one is on the
        // way is the later wish, and wins.
        self.asked.set(self.asked.get() + 1);
        let wish = self.asked.get();
        let fonts = Rc::clone(self);
        relm4::spawn_local(async move {
            match task.await {
                Ok(entry) => {
                    register_present(std::slice::from_ref(&entry));
                    // A choice made since keeps what the person chose: the list
                    // shows the font that came, and nothing else changes.
                    if let Some(role) = role.filter(|_| fonts.asked.get() == wish) {
                        fonts.pick(role, pick_for(role, &entry.family));
                    }
                }
                Err(error) => fonts.toasts.show(Notice::plain(failed(&error))),
            }
        });
    }

    /// Removes a font at once, and says so with Undo: the core puts the text
    /// back in the default font if it used this one, and Undo brings back both.
    /// The window shows one notice at a time, so Undo is always about the font
    /// that the notice names.
    pub fn remove(self: &Rc<Self>, family: FontFamily) {
        let task = self.core.remove_font(family);
        let fonts = Rc::clone(self);
        relm4::spawn_local(async move {
            let notice = match task.await {
                Ok(removed) => {
                    Notice::with_restore_font(removed_text(&removed.entry.family), removed)
                }
                Err(_) => Notice::plain(remove_failed()),
            };
            fonts.toasts.show(notice);
        });
    }

    /// The toast of the font that is gone, if the text is in one: the reader
    /// shows Literata, and the button opens the reading settings. The caller
    /// says it once for each article it opens.
    pub async fn warn_if_missing(&self) {
        self.reload().await;
        let state = self.state();
        if state.load != Load::Ready {
            return;
        }
        match missing_font(&state.settings, &state.customs, &family_installed) {
            Some(family) => {
                // Once in a session for each font that is missing: it must not
                // nag at every article.
                let first_time = SAID_MISSING.with(|said| said.borrow_mut().insert(family.clone()));
                if first_time {
                    self.toasts
                        .show(Notice::with_choose_font(missing_text(&family)));
                }
            }
            // A font that comes back and goes again may be said again.
            None => SAID_MISSING.with(|said| said.borrow_mut().clear()),
        }
    }
}

thread_local! {
    /// The missing fonts that the person was told about in this session.
    static SAID_MISSING: RefCell<HashSet<FontFamily>> = RefCell::default();
}
