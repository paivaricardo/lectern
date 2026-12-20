// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Reading page of Preferences (TAR-106): Appearance, Text Layout,
//! Advanced and Web Search, with the names, the order and the values of the
//! reading settings popover (`design/spec/preferences.md`, "Reading"). Docling
//! is Stage 7.
//!
//! What each row shows is [`shape`], plain values with their own tests; this
//! file is the glue: it asks the core, listens to it and copies what is stored
//! to the widgets.
//!
//! The rules that matter, since the popover of the reader changes the same
//! settings while this window is open:
//!
//! - **A row changes its own setting and no other.** The change is a closure
//!   that the core runs on what it has stored (`change_reader_settings`), so
//!   no row writes back what it read before.
//! - **The rows follow the core.** `Event::ReaderSettingsChanged` reads the
//!   settings again, and the rows show what is stored; what the page puts in a
//!   row is never taken for the person.
//! - **No row jumps back under the finger.** While a change of this page is on
//!   its way the rows keep what the person did, and show what is stored when
//!   the last answer comes. Two quick presses are two steps (the core says so).
//! - **A failed change puts the row back.** The toast tells the person, and the
//!   rows are read again.
//!
//! Its public entry is [`attach`], which the dialog calls once. The group of
//! Web Search and the subpage of Custom Fonts are [`super::web_search`] and
//! [`super::custom_fonts`].

mod shape;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gettextrs::gettext;
use lectern_core::facade::{Event, FacadeError, ReaderDoor};
use lectern_core::reader::settings::{
    Background, ColumnWidth, FontFamily, Layout, LetterSpacing, LineHeight, Margins,
    ParagraphSpacing, ReaderSettings, TextFont, TextSize, WordSpacing,
};
use relm4::adw::prelude::*;
use relm4::gtk::pango;
use relm4::{
    adw, gtk, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};
use shape::{custom_fonts_subtitle, font_face, font_name, Change, FontChoices, Scale};

use super::{custom_fonts, web_search};
use crate::contract::Services;
use crate::core::{ask, ask_while_wanted, listen, Wanted};

/// Adds the Reading page to the dialog, after Accounts.
pub fn attach(dialog: &adw::PreferencesDialog, services: &Services) {
    let mut page = Reading::builder().launch(Init {
        services: services.clone(),
    });
    dialog.add(page.widget());
    // The page lives as long as the dialog does.
    page.detach_runtime();
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// What the core says.
    Core(Event),
    /// The settings and the fonts, as stored.
    Loaded(Result<(ReaderSettings, Vec<FontFamily>), FacadeError>),
    /// A row was changed by the person (the page's own wiring).
    Change(Change),
    /// The core stored a change, and says what is stored now.
    Changed(Result<ReaderSettings, FacadeError>),
    /// The row of Custom Fonts was activated.
    OpenFonts,
    /// The page came on screen (the page's own wiring).
    Mapped,
}

/// The five backgrounds, as the swatches name them.
fn background_name(background: Background) -> String {
    match background {
        Background::System => gettext("System Background"),
        Background::Light => gettext("Light Background"),
        Background::Sepia => gettext("Sepia Background"),
        Background::Dark => gettext("Dark Background"),
        Background::Black => gettext("Black Background"),
    }
}

fn background_key(background: Background) -> &'static str {
    match background {
        Background::System => "system",
        Background::Light => "light",
        Background::Sepia => "sepia",
        Background::Dark => "dark",
        Background::Black => "black",
    }
}

/// The name of a layout in the toggle group.
fn layout_name(layout: Layout) -> String {
    match layout {
        Layout::Scrolled => gettext("Scrolled"),
        Layout::Paged => gettext("Paged"),
        Layout::TwoColumns => gettext("Two Columns"),
    }
}

fn layout_icon(layout: Layout) -> &'static str {
    match layout {
        Layout::Scrolled => "view-continuous-symbolic",
        Layout::Paged => "view-paged-symbolic",
        Layout::TwoColumns => "view-dual-symbolic",
    }
}

/// The buttons of a toggle group that shows icons only: each says its name to
/// a screen reader, as the tooltip does to the eye.
fn name_the_toggles(group: &adw::ToggleGroup) {
    fn buttons(widget: &gtk::Widget, found: &mut Vec<gtk::ToggleButton>) {
        let mut child = widget.first_child();
        while let Some(each) = child {
            if let Some(button) = each.downcast_ref::<gtk::ToggleButton>() {
                found.push(button.clone());
            }
            buttons(&each, found);
            child = each.next_sibling();
        }
    }
    let mut found = Vec::new();
    buttons(group.upcast_ref(), &mut found);
    for (button, layout) in found.iter().zip(Layout::ALL) {
        let name = layout_name(layout);
        button.set_tooltip_text(Some(&name));
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
    }
}

fn layout_key(layout: Layout) -> &'static str {
    match layout {
        Layout::Scrolled => "scrolled",
        Layout::Paged => "paged",
        Layout::TwoColumns => "two",
    }
}

/// A spin row: its value is the index in a [`Scale`], and it writes the number
/// by the scale. A number that is typed takes the nearest value.
struct Spin {
    row: adw::SpinRow,
    scale: Rc<Scale>,
}

impl Spin {
    fn new(
        title: &str,
        buttons: (&str, &str),
        scale: Scale,
        input: &relm4::Sender<Input>,
        syncing: &Rc<Cell<bool>>,
        make: fn(f64) -> Option<Change>,
    ) -> Self {
        let scale = Rc::new(scale);
        #[expect(clippy::cast_precision_loss, reason = "a count of a dozen")]
        let adjustment = gtk::Adjustment::new(0.0, 0.0, (scale.len() - 1) as f64, 1.0, 1.0, 0.0);
        let row = adw::SpinRow::new(Some(&adjustment), 1.0, 0);
        row.set_title(title);
        // A text that is no value (erased, or a word) leaves the setting as it
        // is: with the default policy the row takes the lowest value of its
        // range when it loses the focus, and that is the person's setting.
        row.set_update_policy(gtk::SpinButtonUpdatePolicy::IfValid);
        row.connect_output({
            let scale = Rc::clone(&scale);
            move |row| {
                let text = scale.text(index_of(row));
                row.set_text(&text);
                // What a screen reader says is the number, not its place. The
                // value belongs to the spin button in the row, which is what
                // it reads.
                if let Some(button) = spin_button_of(row) {
                    button
                        .upcast_ref::<gtk::Widget>()
                        .update_property(&[gtk::accessible::Property::ValueText(&text)]);
                }
                true
            }
        });
        row.connect_input({
            let scale = Rc::clone(&scale);
            move |row| {
                #[expect(clippy::cast_precision_loss, reason = "a count of a dozen")]
                let typed = scale.parse(row.text().as_str()).map(|at| at as f64);
                Some(typed.ok_or(()))
            }
        });
        row.connect_value_notify({
            let (scale, input, syncing) = (Rc::clone(&scale), input.clone(), Rc::clone(syncing));
            move |row| {
                if syncing.get() {
                    return;
                }
                if let Some(change) = scale.value(index_of(row)).and_then(make) {
                    let _ = input.send(Input::Change(change));
                }
            }
        });
        // The buttons of the row are only a minus and a plus: they say what they
        // do, to a screen reader and in a tooltip.
        name_the_buttons(&row, buttons.0, buttons.1);
        Self { row, scale }
    }

    /// Shows the value `number`, when the row has it.
    fn show(&self, number: f64) {
        if let Some(at) = self.scale.index_of(number) {
            #[expect(clippy::cast_precision_loss, reason = "a count of a dozen")]
            self.row.set_value(at as f64);
            // The row writes its text when the value changes; the same value
            // does not change it.
            self.row.set_text(&self.scale.text(at));
        }
    }
}

/// The spin button inside a spin row, which is the widget of the value.
fn spin_button_of(row: &adw::SpinRow) -> Option<gtk::SpinButton> {
    fn find(widget: &gtk::Widget) -> Option<gtk::SpinButton> {
        let mut child = widget.first_child();
        while let Some(each) = child {
            if let Some(button) = each.downcast_ref::<gtk::SpinButton>() {
                return Some(button.clone());
            }
            if let Some(found) = find(&each) {
                return Some(found);
            }
            child = each.next_sibling();
        }
        None
    }
    find(row.upcast_ref())
}

/// The place of the value of a spin row in its scale.
fn index_of(row: &adw::SpinRow) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value of the row is a place of its scale: a small, whole number"
    )]
    let at = row.value().round().max(0.0) as usize;
    at
}

/// A combo of fonts, each name drawn in its own face. What it holds is a list
/// of values of its own kind (`T`), and the row of the combo is the place in it.
struct FontCombo<T: Clone + PartialEq + 'static> {
    row: adw::ComboRow,
    values: Rc<RefCell<Vec<T>>>,
    faces: Rc<RefCell<Vec<Option<String>>>>,
}

impl<T: Clone + PartialEq + 'static> FontCombo<T> {
    fn new(
        title: &str,
        input: &relm4::Sender<Input>,
        syncing: &Rc<Cell<bool>>,
        make: fn(T) -> Change,
    ) -> Self {
        let values: Rc<RefCell<Vec<T>>> = Rc::default();
        let faces: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
        let row = adw::ComboRow::builder().title(title).build();
        row.set_factory(Some(&faced(Rc::clone(&faces), false)));
        // The list that opens is the same names with the mark of the one that
        // is present: a factory of our own takes the mark of the default one.
        row.set_list_factory(Some(&faced(Rc::clone(&faces), true)));
        row.connect_selected_notify({
            let (values, input, syncing) = (Rc::clone(&values), input.clone(), Rc::clone(syncing));
            move |row| {
                if syncing.get() {
                    return;
                }
                let chosen = values.borrow().get(row.selected() as usize).cloned();
                if let Some(value) = chosen {
                    let _ = input.send(Input::Change(make(value)));
                }
            }
        });
        Self { row, values, faces }
    }

    /// Offers `choices` (each with its name and its face) and shows `current`.
    fn show(&self, choices: &[(T, String, Option<String>)], current: &T) {
        let names: Vec<&str> = choices.iter().map(|(_, name, _)| name.as_str()).collect();
        *self.values.borrow_mut() = choices.iter().map(|(value, ..)| value.clone()).collect();
        *self.faces.borrow_mut() = choices.iter().map(|(.., face)| face.clone()).collect();
        self.row.set_model(Some(&gtk::StringList::new(&names)));
        let at = self
            .values
            .borrow()
            .iter()
            .position(|value| value == current);
        self.row
            .set_selected(at.and_then(|at| u32::try_from(at).ok()).unwrap_or(0));
    }
}

/// The factory of a combo of fonts: a label that draws its name in the face of
/// the font, when the page has one.
fn faced(faces: Rc<RefCell<Vec<Option<String>>>>, marked: bool) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let label = gtk::Label::builder()
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            if !marked {
                item.set_child(Some(&label));
                return;
            }
            let line = gtk::Box::builder().spacing(12).build();
            line.append(&label);
            let mark = gtk::Image::from_icon_name("object-select-symbolic");
            mark.add_css_class("selected-mark");
            // The mark is a picture, and the row is read by its name.
            mark.set_accessible_role(gtk::AccessibleRole::Presentation);
            line.append(&mark);
            item.set_child(Some(&line));
            let show = |item: &gtk::ListItem, mark: &gtk::Image| {
                mark.set_opacity(if item.is_selected() { 1.0 } else { 0.0 });
            };
            show(item, &mark);
            item.connect_selected_notify(move |item| show(item, &mark));
        }
    });
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let child = item.child();
        let label = if marked {
            child
                .and_downcast::<gtk::Box>()
                .and_then(|line| line.first_child())
                .and_downcast::<gtk::Label>()
        } else {
            child.and_downcast::<gtk::Label>()
        };
        let (Some(label), Some(name)) = (label, item.item().and_downcast::<gtk::StringObject>())
        else {
            return;
        };
        label.set_text(&name.string());
        let attributes = pango::AttrList::new();
        let face = faces
            .borrow()
            .get(item.position() as usize)
            .cloned()
            .flatten();
        if let Some(face) = face {
            let mut description = pango::FontDescription::new();
            description.set_family(&face);
            attributes.insert(pango::AttrFontDesc::new(&description));
        }
        label.set_attributes(Some(&attributes));
    });
    factory
}

/// The widgets that are copied from what is stored.
struct Rows {
    backgrounds: Vec<(Background, gtk::CheckButton)>,
    size: Spin,
    font: FontCombo<TextFont>,
    layout: adw::ToggleGroup,
    text: TextRows,
    heading_font: FontCombo<Option<TextFont>>,
    code_font: FontCombo<Option<FontFamily>>,
    custom_fonts: adw::ActionRow,
}

/// The page.
pub struct Reading {
    services: Services,
    page: adw::PreferencesPage,
    rows: Rows,
    web_search: Controller<web_search::WebSearch>,
    /// The page moves its own widgets: that is not the person.
    syncing: Rc<Cell<bool>>,
    /// The page has read the settings once.
    loaded: bool,
    /// What the core stored last, as it said.
    stored: ReaderSettings,
    /// The families of the fonts the owner added.
    added: Vec<FontFamily>,
    /// Changes of this page that the core has not answered.
    in_flight: u32,
    /// Dropping it gives up the reading that was on its way.
    wanted: Option<Wanted>,
}

#[relm4::component(pub)]
impl SimpleComponent for Reading {
    type Init = Init;
    type Input = Input;
    type Output = ();

    view! {
        #[root]
        adw::PreferencesPage {
            add_css_class: "preferences-reading",
            set_name: Some("reading"),
            set_title: &gettext("Reading"),
            set_icon_name: Some("font-x-generic-symbolic"),
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let services = init.services;
        listen(&services.core, &sender, Input::Core);
        let input = sender.input_sender().clone();
        let syncing = Rc::new(Cell::new(false));

        // Appearance.
        let appearance = adw::PreferencesGroup::builder()
            .title(gettext("Appearance"))
            .build();
        let (background_row, backgrounds) = background_row(&input, &syncing);
        appearance.add(&background_row);
        let size = Spin::new(
            &gettext("Size"),
            (&gettext("Smaller Text"), &gettext("Larger Text")),
            Scale::size(),
            &input,
            &syncing,
            |number| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "70 to 200"
                )]
                TextSize::new(number as u16).map(Change::Size)
            },
        );
        appearance.add(&size.row);
        let font = FontCombo::new(&gettext("Font"), &input, &syncing, Change::Font);
        appearance.add(&font.row);
        let (layout_row, layout) = layout_row(&input, &syncing);
        appearance.add(&layout_row);

        // Text Layout.
        let (text_layout, text) = text_layout_group(&input, &syncing);

        // Advanced.
        let advanced = adw::PreferencesGroup::builder()
            .title(gettext("Advanced"))
            .build();
        let heading_font = FontCombo::new(
            &gettext("Heading Font"),
            &input,
            &syncing,
            Change::HeadingFont,
        );
        let code_font = FontCombo::new(&gettext("Code Font"), &input, &syncing, Change::CodeFont);
        let custom_fonts = adw::ActionRow::builder()
            .title(gettext("Custom Fonts"))
            .activatable(true)
            // The subtitle is the names of the fonts: "Bang & Olufsen" is a
            // name and not markup, and four hundred of them are one line.
            .use_markup(false)
            .subtitle_lines(1)
            .build();
        custom_fonts.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        custom_fonts.connect_activated({
            let input = input.clone();
            move |_| {
                let _ = input.send(Input::OpenFonts);
            }
        });
        advanced.add(&heading_font.row);
        advanced.add(&code_font.row);
        advanced.add(&custom_fonts);

        // Web Search.
        let web_search = web_search::WebSearch::builder()
            .launch(web_search::Init {
                engine: ReaderSettings::default().search_engine,
            })
            .forward(
                sender.input_sender(),
                |web_search::Output::Chosen(engine)| Input::Change(Change::SearchEngine(engine)),
            );

        root.add(&appearance);
        root.add(&text_layout);
        root.add(&advanced);
        root.add(web_search.widget());
        // Nothing to change until the settings are read.
        root.set_sensitive(false);
        root.connect_map({
            let input = input.clone();
            move |_| {
                let _ = input.send(Input::Mapped);
            }
        });

        let model = Self {
            services,
            page: root.clone(),
            rows: Rows {
                backgrounds,
                size,
                font,
                layout,
                text,
                heading_font,
                code_font,
                custom_fonts,
            },
            web_search,
            syncing,
            loaded: false,
            stored: ReaderSettings::default(),
            added: Vec::new(),
            in_flight: 0,
            wanted: None,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Core(Event::Reload | Event::ReaderSettingsChanged) => self.read(&sender),
            Input::Core(_) => {}
            Input::Loaded(Ok((settings, added))) => {
                // What the person did is not taken back while it is on its way:
                // the last answer shows what is stored.
                self.stored = settings;
                self.added = added;
                self.loaded = true;
                if self.in_flight == 0 {
                    self.show();
                }
            }
            Input::Loaded(Err(error)) => {
                // The rows stay as they were. It is told only to somebody who
                // is looking at the page, and only while the page has never
                // read the settings: the dialog opens on another page, and
                // the page reads again when it is shown.
                if !self.loaded && self.in_flight == 0 && self.page.is_mapped() {
                    self.services.toasts.error(&error);
                }
            }
            Input::Mapped => {
                if !self.loaded {
                    self.read(&sender);
                }
            }
            Input::Change(change) => {
                // A row that says what is stored (a number that was left
                // with a word in it) asks for nothing. While a change is on
                // its way the stored value is not the last one, so then every
                // change is asked.
                if self.in_flight == 0 {
                    let mut would = self.stored.clone();
                    change.clone().apply(&mut would);
                    if would == self.stored {
                        self.show();
                        return;
                    }
                }
                self.in_flight += 1;
                let task = self
                    .services
                    .core
                    .change_reader_settings(Box::new(move |settings| change.apply(settings)));
                ask(&sender, async move { Input::Changed(task.await) });
            }
            Input::Changed(answer) => {
                self.in_flight = self.in_flight.saturating_sub(1);
                match answer {
                    Ok(settings) => {
                        self.stored = settings;
                        if self.in_flight == 0 {
                            self.show();
                        }
                    }
                    Err(error) => {
                        self.services.toasts.error(&error);
                        // The row goes back to what is stored.
                        if self.in_flight == 0 {
                            self.read(&sender);
                        }
                    }
                }
            }
            Input::OpenFonts => {
                if let Some(dialog) = self.page.ancestor(adw::PreferencesDialog::static_type()) {
                    if let Some(dialog) = dialog.downcast_ref::<adw::PreferencesDialog>() {
                        dialog.push_subpage(&custom_fonts::page(&self.services));
                    }
                }
            }
        }
    }
}

impl Reading {
    /// Reads the settings and the fonts again. An answer that nobody waits for
    /// any more is dropped with its work.
    fn read(&mut self, sender: &ComponentSender<Self>) {
        let core = self.services.core.clone();
        let (settings, fonts) = (core.reader_settings(), core.reader_fonts());
        self.wanted = Some(ask_while_wanted(sender, async move {
            let settings = settings.await;
            // Without the list of fonts the rows still show the settings.
            let added = fonts.await.map_or_else(
                |_| Vec::new(),
                |fonts| fonts.into_iter().map(|font| font.family).collect(),
            );
            Input::Loaded(settings.map(|settings| (settings, added)))
        }));
    }

    /// Copies what is stored to the rows.
    fn show(&self) {
        let settings = &self.stored;
        let rows = &self.rows;
        self.syncing.set(true);
        for (background, button) in &rows.backgrounds {
            button.set_active(*background == settings.background);
        }
        rows.size.show(f64::from(settings.size.percent()));
        rows.text.line_height.show(settings.line_height.get());
        rows.text
            .paragraph_spacing
            .show(settings.paragraph_spacing.get());
        rows.text.word_spacing.show(settings.word_spacing.get());
        rows.text.letter_spacing.show(settings.letter_spacing.get());
        rows.text.column_width.show(settings.column_width.get());
        rows.text.margins.show(settings.margins.get());
        rows.layout
            .set_active_name(Some(layout_key(settings.layout)));
        rows.text.justify.set_active(settings.justify);
        rows.text.hyphenate.set_active(settings.hyphenate);

        let choices = FontChoices::new(&self.added, settings);
        let named = |font: TextFont| {
            let (name, face) = (font_name(&font), font_face(&font));
            (font, name, face)
        };
        rows.font.show(
            &choices.text().into_iter().map(named).collect::<Vec<_>>(),
            &settings.text_font,
        );
        rows.heading_font.show(
            &choices
                .heading()
                .into_iter()
                .map(|font| match font {
                    Some(font) => {
                        let (font, name, face) = named(font);
                        (Some(font), name, face)
                    }
                    None => (None, gettext("Same as Text"), None),
                })
                .collect::<Vec<_>>(),
            &settings.heading_font,
        );
        rows.code_font.show(
            &choices
                .code()
                .into_iter()
                .map(|family| match family {
                    Some(family) => {
                        let name = family.as_str().to_owned();
                        let face = Some(name.clone());
                        (Some(family), name, face)
                    }
                    None => (
                        None,
                        gettext("System Monospace"),
                        Some("monospace".to_owned()),
                    ),
                })
                .collect::<Vec<_>>(),
            &settings.code_font,
        );
        rows.custom_fonts
            .set_subtitle(&custom_fonts_subtitle(&self.added));
        self.syncing.set(false);

        self.web_search
            .emit(web_search::Input::Show(settings.search_engine.clone()));
        self.page.set_sensitive(true);
    }
}

/// The rows of the Text Layout group.
struct TextRows {
    line_height: Spin,
    paragraph_spacing: Spin,
    word_spacing: Spin,
    letter_spacing: Spin,
    column_width: Spin,
    margins: Spin,
    justify: adw::SwitchRow,
    hyphenate: adw::SwitchRow,
}

/// The group of Text Layout: six numbers and two switches.
fn text_layout_group(
    input: &relm4::Sender<Input>,
    syncing: &Rc<Cell<bool>>,
) -> (adw::PreferencesGroup, TextRows) {
    let text_layout = adw::PreferencesGroup::builder()
        .title(gettext("Text Layout"))
        .build();
    let spin = |title: &str, scale, make| {
        Spin::new(
            title,
            (
                &gettext("Decrease {}").replace("{}", title),
                &gettext("Increase {}").replace("{}", title),
            ),
            scale,
            input,
            syncing,
            make,
        )
    };
    let line_height = spin(&gettext("Line Height"), Scale::line_height(), |number| {
        LineHeight::new(number).map(Change::LineHeight)
    });
    let paragraph_spacing = spin(
        &gettext("Paragraph Spacing"),
        Scale::paragraph_spacing(),
        |number| ParagraphSpacing::new(number).map(Change::ParagraphSpacing),
    );
    let word_spacing = spin(&gettext("Word Spacing"), Scale::word_spacing(), |number| {
        WordSpacing::new(number).map(Change::WordSpacing)
    });
    let letter_spacing = spin(
        &gettext("Letter Spacing"),
        Scale::letter_spacing(),
        |number| LetterSpacing::new(number).map(Change::LetterSpacing),
    );
    let column_width = spin(&gettext("Column Width"), Scale::column_width(), |number| {
        ColumnWidth::new(number).map(Change::ColumnWidth)
    });
    let margins = spin(&gettext("Margins"), Scale::margins(), |number| {
        Margins::new(number).map(Change::Margins)
    });
    for each in [
        &line_height,
        &paragraph_spacing,
        &word_spacing,
        &letter_spacing,
        &column_width,
        &margins,
    ] {
        text_layout.add(&each.row);
    }
    let justify = switch_row(&gettext("Justify"), None, input, syncing, Change::Justify);
    let hyphenate = switch_row(
        &gettext("Hyphenate"),
        Some(&gettext(
            "Breaks long words at the end of a line, when the dictionary of the language is installed.",
        )),
        input,
        syncing,
        Change::Hyphenate,
    );
    text_layout.add(&justify);
    text_layout.add(&hyphenate);
    (
        text_layout,
        TextRows {
            line_height,
            paragraph_spacing,
            word_spacing,
            letter_spacing,
            column_width,
            margins,
            justify,
            hyphenate,
        },
    )
}

/// The row of the five swatches of the background.
fn background_row(
    input: &relm4::Sender<Input>,
    syncing: &Rc<Cell<bool>>,
) -> (adw::ActionRow, Vec<(Background, gtk::CheckButton)>) {
    let row = adw::ActionRow::builder()
        .title(gettext("Background"))
        .build();
    let swatches = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        // The title keeps its room in a window of 400 px.
        .spacing(6)
        .valign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    swatches.update_property(&[gtk::accessible::Property::Label(&gettext("Background"))]);
    let mut group: Option<gtk::CheckButton> = None;
    let mut all = Vec::new();
    for background in Background::ALL {
        let name = background_name(background);
        let circle = gtk::Box::builder()
            .css_classes([
                "style-circle",
                &format!("reading-{}", background_key(background)),
            ])
            .build();
        circle.append(
            &gtk::Label::builder()
                .use_markup(true)
                .label(swatch_text(background))
                .hexpand(true)
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .build(),
        );
        let mark = gtk::Image::builder()
            .icon_name("object-select-symbolic")
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .css_classes(["style-mark"])
            .build();
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&circle));
        overlay.add_overlay(&mark);
        let button = gtk::CheckButton::builder()
            .child(&overlay)
            .tooltip_text(&name)
            .css_classes(["style-swatch"])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
        button
            .bind_property("active", &mark, "visible")
            .sync_create()
            .build();
        button.set_group(group.as_ref());
        button.connect_toggled({
            let (input, syncing) = (input.clone(), Rc::clone(syncing));
            move |button| {
                if button.is_active() && !syncing.get() {
                    let _ = input.send(Input::Change(Change::Background(background)));
                }
            }
        });
        swatches.append(&button);
        group.get_or_insert_with(|| button.clone());
        all.push((background, button));
    }
    row.add_suffix(&swatches);
    (row, all)
}

/// The "Aa" of a swatch. The system's is half dark and half light, so its two
/// letters are of two colors, as the design draws it.
fn swatch_text(background: Background) -> &'static str {
    match background {
        Background::System => {
            "<span foreground=\"#29292e\">A</span><span foreground=\"#e4e4e4\">a</span>"
        }
        _ => "Aa",
    }
}

/// The row of the layout: a toggle group of three.
fn layout_row(
    input: &relm4::Sender<Input>,
    syncing: &Rc<Cell<bool>>,
) -> (adw::ActionRow, adw::ToggleGroup) {
    let row = adw::ActionRow::builder().title(gettext("Layout")).build();
    let group = adw::ToggleGroup::new();
    group.set_valign(gtk::Align::Center);
    for layout in Layout::ALL {
        group.add(
            // An icon with the name in a tooltip, as in the popover: three
            // names do not fit in a window of 360 px, nor at a text of 200 %.
            adw::Toggle::builder()
                .name(layout_key(layout))
                .icon_name(layout_icon(layout))
                .tooltip(layout_name(layout))
                .build(),
        );
    }
    group.connect_active_name_notify({
        let (input, syncing) = (input.clone(), Rc::clone(syncing));
        move |group| {
            if syncing.get() {
                return;
            }
            let chosen = Layout::ALL
                .into_iter()
                .find(|layout| Some(layout_key(*layout)) == group.active_name().as_deref());
            if let Some(layout) = chosen {
                let _ = input.send(Input::Change(Change::Layout(layout)));
            }
        }
    });
    row.add_suffix(&group);
    name_the_toggles(&group);
    (row, group)
}

/// A switch row that changes one setting.
fn switch_row(
    title: &str,
    subtitle: Option<&str>,
    input: &relm4::Sender<Input>,
    syncing: &Rc<Cell<bool>>,
    make: fn(bool) -> Change,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().title(title).build();
    if let Some(subtitle) = subtitle {
        row.set_subtitle(subtitle);
    }
    row.connect_active_notify({
        let (input, syncing) = (input.clone(), Rc::clone(syncing));
        move |row| {
            if !syncing.get() {
                let _ = input.send(Input::Change(make(row.is_active())));
            }
        }
    });
    row
}

/// Gives the minus and the plus of a spin row a name: the row has two buttons
/// with an icon and nothing else.
fn name_the_buttons(row: &adw::SpinRow, decrease: &str, increase: &str) {
    fn buttons(widget: &gtk::Widget, found: &mut Vec<gtk::Widget>) {
        let mut child = widget.first_child();
        while let Some(each) = child {
            let name = each.css_name();
            if name == "button" || each.has_css_class("up") || each.has_css_class("down") {
                found.push(each.clone());
            }
            buttons(&each, found);
            child = each.next_sibling();
        }
    }
    let mut found = Vec::new();
    buttons(row.upcast_ref(), &mut found);
    for button in found {
        let name = if button.has_css_class("down") {
            decrease
        } else if button.has_css_class("up") {
            increase
        } else {
            continue;
        };
        button.set_tooltip_text(Some(name));
        button.update_property(&[gtk::accessible::Property::Label(name)]);
    }
}

#[cfg(test)]
mod tests;
