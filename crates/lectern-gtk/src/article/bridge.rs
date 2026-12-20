// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The provisional bridge of the reader (TAR-075): the text of a downloaded
//! article, drawn from its Markdown with GTK widgets, until the definitive
//! reader of Stage 4 (`WebKitGTK` with foliate-js) takes its place.
//!
//! The bridge draws and nothing more: no new typography, no search in the
//! article, no special selection. What it does not know it turns into text.
//! The text comes from any site, so it is read off the GTK thread
//! (`blocks::parse`), built a few widgets between two frames (`renderer`) and
//! never trusted: see the two modules for what they refuse.
//!
//! - **Images** come from the core's cache (`core.image(address)`), a few at a
//!   time, and are decoded off the GTK thread (`pictures`). Nothing is ever
//!   fetched from the network here. An image the cache does not have shows its
//!   alt text, and is asked again when the core says that images came.
//! - **Progress** is two numbers (`progress`): the place, the first visible
//!   line, and what was seen, the last. They go out as `Output::Position` once
//!   the person has stopped for a second, and at once when the article
//!   changes, when it is cleared and when the pane is unmapped, so the last one
//!   is not lost.
//! - **Links** go out as `Output::Link`, only for `http` and `https`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gettextrs::gettext;
use lectern_core::content::images::CachedImage;
use lectern_core::facade::events::Came;
use lectern_core::facade::{Event, FacadeError};
use lectern_core::library::types::Content;
use lectern_core::library::types::{ItemId, TextDirection};
use relm4::{adw, gtk, ComponentParts, ComponentSender, SimpleComponent};

use gtk::prelude::*;

use super::blocks::{self, Block};
use super::pictures::{self, Decoded, Problem};
use super::progress::{Tracker, View};
use super::renderer::{Builder, Fate};
use crate::contract::Services;
use crate::core::latest::{Latest, Ticket};
use crate::core::{ask, listen};

/// How long the building of the widgets may go on before the main loop gets
/// the turn, and the most it builds at once.
const BUILD_BUDGET: Duration = Duration::from_millis(6);
const BUILD_STEPS: usize = 32;

/// The characters of text that one turn lays out, about what a frame can
/// take without the person noticing.
const BUILD_WORK: usize = 6_000;

/// How many images are asked of the core, or decoded, at once.
const IMAGES_AT_ONCE: usize = 4;

/// The pictures of one article may take this much memory, decoded; the rest
/// show their alt text.
const IMAGE_MEMORY: u64 = 256 * 1024 * 1024;

/// How far Space scrolls less than a page: two lines, so the eye finds its
/// place (`reader.md`, "Layouts").
const TWO_LINES: f64 = 48.0;

/// The waits of the progress, as `reader.md` says.
#[derive(Debug, Clone, Copy)]
struct Timing {
    /// The person has stopped for this long: say where.
    quiet: Duration,
    /// The end of the text has been in view for this long: finished.
    end: Duration,
}

const TIMING: Timing = Timing {
    quiet: Duration::from_secs(1),
    end: Duration::from_secs(5),
};

thread_local! {
    static WAITS: Cell<Timing> = const { Cell::new(TIMING) };
    static MEMORY: Cell<u64> = const { Cell::new(IMAGE_MEMORY) };
}

fn timing() -> Timing {
    WAITS.with(Cell::get)
}

/// The waits of the progress, for the tests of the screens that hold the bridge.
#[cfg(test)]
pub(crate) fn set_timing(quiet: Duration, end: Duration) {
    WAITS.with(|waits| waits.set(Timing { quiet, end }));
}

/// The scrolled text.
pub struct Bridge {
    root: gtk::ScrolledWindow,
    clamp: adw::Clamp,
    column: gtk::Box,
    adjustment: gtk::Adjustment,
    /// What it asks the core for: the images of the text come from the cache
    /// (`core.image(address)`), never from the network.
    services: Services,
    /// Only the article that was shown last counts.
    asked: Latest,
    session: Option<Session>,
    /// What the unmap of the pane needs too, so it is shared with its closure.
    shared: Rc<RefCell<Shared>>,
    /// Set while the bridge itself moves the view, so that it is not taken for
    /// the person.
    applying: Rc<Cell<bool>>,
    waits: Waits,
}

/// The article on show.
struct Session {
    ticket: Ticket,
    builder: Option<Builder>,
    built: bool,
    /// Where to go to, until the person moves the view.
    place: Option<f64>,
    moved: bool,
    /// Where the person is by the text: the block at the top of the view and
    /// how far into it the top edge is. Size changes and images that come
    /// move the pixels; this stays.
    anchor: Option<Anchor>,
    direction: Option<TextDirection>,
    in_flight: usize,
    memory: u64,
    /// How many times the building was handed the loop (the tests count).
    ticks: usize,
}

/// A block of the text and a fraction of its height.
struct Anchor {
    block: gtk::Widget,
    into: f64,
}

#[derive(Default)]
struct Shared {
    /// The item on show; what is said belongs to it.
    item: Option<ItemId>,
    tracker: Tracker,
    /// The text is all built: before that the numbers mean nothing.
    built: bool,
    /// The view as the person left it: where they scrolled to, or where the
    /// text was put back after it changed its shape. Between the two, when a
    /// pane goes from one arrangement to the other, the numbers of the
    /// adjustment are of neither, and that is when the pane is unmapped and the
    /// place is said.
    view: Option<View>,
}

#[derive(Default)]
struct Waits {
    /// The last time the view changed, when it was not said yet.
    changed: Option<Instant>,
    quiet_armed: bool,
    /// Since when the end of the text is in view.
    end_since: Option<Instant>,
    end_armed: bool,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
pub enum Input {
    /// The article to draw, and the place to go to: a fraction from 0 to 1
    /// of the text, the first visible line (`reader.md`, "Progress"), not
    /// pixels.
    Show {
        /// The article's item: its progress is said with it, so that it is
        /// never written on another one.
        item: ItemId,
        document: Box<Content>,
        place: Option<f64>,
    },
    /// Nothing is open.
    Clear,
    /// The article on show goes to another place, as if it had opened there:
    /// another device read further. It is no move of the person, so it is not
    /// said back, and while the text is still built it waits for the end.
    Go(f64),
    // What follows is the bridge's own wiring: nobody outside sends it.
    /// What the core says.
    Core(Event),
    /// The text, read off the GTK thread; `None` if the reading failed.
    Parsed(Ticket, Option<Vec<Block>>),
    /// Build some more widgets.
    Build(Ticket),
    /// The core's answer for the image at this index.
    Cached(Ticket, usize, Result<Option<CachedImage>, FacadeError>),
    /// The decoding of the image at this index.
    Decoded(Ticket, usize, Result<Decoded, Problem>),
    /// The view moved.
    Scrolled { by_person: bool },
    /// The size of the text or of the view changed.
    Resized,
    /// Space or Page Down, pressed with the end of the text in view.
    Finish,
    /// The pane is on screen again.
    Mapped,
    /// A wait is over.
    Tick(Wait),
}

/// A wait of the progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    Quiet,
    End,
}

/// The text of an article is never shown in a log.
impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Show {
                item,
                document,
                place,
            } => write!(
                f,
                "Show(item {}, {} bytes, place {place:?})",
                item.0,
                document.markdown.len()
            ),
            Self::Clear => f.write_str("Clear"),
            Self::Go(place) => write!(f, "Go({place})"),
            Self::Mapped => f.write_str("Mapped"),
            Self::Core(_) => f.write_str("Core"),
            Self::Parsed(_, blocks) => {
                write!(f, "Parsed({} blocks)", blocks.as_ref().map_or(0, Vec::len))
            }
            Self::Build(_) => f.write_str("Build"),
            Self::Cached(_, at, answer) => write!(f, "Cached({at}, {})", answer.is_ok()),
            Self::Decoded(_, at, answer) => write!(f, "Decoded({at}, {})", answer.is_ok()),
            Self::Scrolled { by_person } => write!(f, "Scrolled({by_person})"),
            Self::Resized => f.write_str("Resized"),
            Self::Finish => f.write_str("Finish"),
            Self::Tick(wait) => write!(f, "Tick({wait:?})"),
        }
    }
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// How far the person got, in two fractions of the text from 0 to 1
    /// (`record_progress(item, place, seen)`): `place`, the first visible line,
    /// is where to come back to; `seen`, the last visible line, is the most
    /// that was seen. `seen` at 1 is "Finished": there is no message of its
    /// own for the end of the text.
    Position {
        /// The item that was open when the person got there.
        item: ItemId,
        place: f64,
        seen: f64,
    },
    /// A link was pressed; the address is an `http` or `https` one, to open in
    /// the browser after the check of `check_web_address`.
    Link(String),
}

/// The place to go to, as a fraction: what is not a number is no place, and
/// what is out of the text is its top or its end.
fn fraction(place: Option<f64>) -> Option<f64> {
    place
        .filter(|place| place.is_finite())
        .map(|place| place.clamp(0.0, 1.0))
}

impl SimpleComponent for Bridge {
    type Init = Init;
    type Input = Input;
    type Output = Output;
    type Root = gtk::ScrolledWindow;
    type Widgets = ();

    fn init_root() -> Self::Root {
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .hexpand(true)
            .vexpand(true)
            .visible(false)
            .build();
        root.add_css_class("bridge");
        root
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        listen(&init.services.core, &sender, Input::Core);

        let clamp = adw::Clamp::builder()
            .maximum_size(760)
            .tightening_threshold(600)
            .build();
        let column = new_column();
        clamp.set_child(Some(&column));
        root.set_child(Some(&clamp));
        // The text is as tall as its widgets want: a picture that may shrink
        // has no minimum height, and the viewport would give it none.
        if let Some(viewport) = root.child().and_downcast::<gtk::Viewport>() {
            viewport.set_vscroll_policy(gtk::ScrollablePolicy::Natural);
            follow_the_focus_of_tab(&root, &viewport);
        }

        let adjustment = root.vadjustment();
        let applying = Rc::new(Cell::new(false));
        let shared = Rc::new(RefCell::new(Shared::default()));

        // A text that becomes shorter, or a view that becomes taller, pulls the
        // value in by itself: it is no move of the person, who can never be
        // past the end before.
        let last = Rc::new(Cell::new(adjustment.value()));
        adjustment.connect_value_changed({
            let (input, applying) = (sender.input_sender().clone(), Rc::clone(&applying));
            let shared = Rc::clone(&shared);
            move |adjustment| {
                let before = last.replace(adjustment.value());
                let end = adjustment.upper() - adjustment.page_size();
                let pulled = before > end + 0.5 && (adjustment.value() - end).abs() < 0.5;
                let by_person = !applying.get() && !pulled;
                if by_person {
                    let mut shared = shared.borrow_mut();
                    if shared.built {
                        shared.view = Some(view_of(adjustment));
                    }
                }
                let _ = input.send(Input::Scrolled { by_person });
            }
        });
        adjustment.connect_changed({
            let input = sender.input_sender().clone();
            move |_| {
                let _ = input.send(Input::Resized);
            }
        });

        // Space and Page Down. Space is the reader's own (a page less two
        // lines); both, pressed with the end in view, finish the article. Up and
        // Down scroll too, which neither the scrolled area nor a label does;
        // with Shift they are the label's, for the selection.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed({
            let (input, adjustment) = (sender.input_sender().clone(), adjustment.clone());
            move |_, key, _, state| {
                let backwards = state.contains(gtk::gdk::ModifierType::SHIFT_MASK);
                let by = |step: f64| {
                    let end = (adjustment.upper() - adjustment.page_size()).max(0.0);
                    adjustment.set_value((adjustment.value() + step).clamp(0.0, end));
                    gtk::glib::Propagation::Stop
                };
                if !state.intersects(gtk::accelerator_get_default_mod_mask()) {
                    match key {
                        gtk::gdk::Key::Up | gtk::gdk::Key::KP_Up => return by(-TWO_LINES),
                        gtk::gdk::Key::Down | gtk::gdk::Key::KP_Down => return by(TWO_LINES),
                        _ => {}
                    }
                }
                let forwards = match key {
                    gtk::gdk::Key::space => !backwards,
                    gtk::gdk::Key::Page_Down | gtk::gdk::Key::KP_Page_Down => true,
                    _ => false,
                };
                if forwards && view_of(&adjustment).at_end() {
                    let _ = input.send(Input::Finish);
                }
                if key == gtk::gdk::Key::space {
                    let step = (adjustment.page_size() - TWO_LINES).max(TWO_LINES);
                    return by(if backwards { -step } else { step });
                }
                gtk::glib::Propagation::Proceed
            }
        });
        root.add_controller(keys);

        // The pane leaves the screen (another page, another article, the
        // window closing): what the person got to is said now, not later.
        root.connect_unmap({
            let (shared, adjustment) = (Rc::clone(&shared), adjustment.clone());
            let output = sender.output_sender().clone();
            move |_| say(&shared, &adjustment, &output)
        });
        root.connect_map({
            let input = sender.input_sender().clone();
            move |_| {
                let _ = input.send(Input::Mapped);
            }
        });

        let model = Self {
            root: root.clone(),
            clamp,
            column,
            adjustment,
            services: init.services,
            asked: Latest::default(),
            session: None,
            shared,
            applying,
            waits: Waits::default(),
        };
        ComponentParts { model, widgets: () }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Show {
                item,
                document,
                place,
            } => self.show(item, *document, place, &sender),
            Input::Clear => self.clear(&sender),
            Input::Go(place) => self.go(place),
            Input::Mapped => self.mapped(&sender),
            Input::Core(event) => self.on_event(&event, &sender),
            Input::Parsed(ticket, blocks) => self.parsed(ticket, blocks, &sender),
            Input::Build(ticket) => self.build(ticket, &sender),
            Input::Cached(ticket, at, answer) => self.cached(ticket, at, answer, &sender),
            Input::Decoded(ticket, at, answer) => self.decoded(ticket, at, answer, &sender),
            Input::Scrolled { by_person } => self.scrolled(by_person, &sender),
            Input::Resized => self.resized(&sender),
            Input::Finish => {
                if self.session.as_ref().is_some_and(|session| session.built) {
                    self.shared.borrow_mut().tracker.finish();
                    self.say(&sender);
                }
            }
            Input::Tick(wait) => self.tick(wait, &sender),
        }
    }
}

fn new_column() -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.set_margin_top(16);
    column.set_margin_bottom(32);
    column.set_margin_start(24);
    column.set_margin_end(24);
    column.add_css_class("bridge-column");
    column
}

/// The focus never moves the text: a click on a paragraph that the edge cuts, or
/// a dialog that closes and gives the focus back to a paragraph that the person
/// left pages behind, would lose the place of the reading. Only Tab, which goes
/// from link to link, shows where it arrives.
fn follow_the_focus_of_tab(root: &gtk::ScrolledWindow, viewport: &gtk::Viewport) {
    viewport.set_scroll_to_focus(false);
    let tab = gtk::EventControllerKey::new();
    tab.set_propagation_phase(gtk::PropagationPhase::Capture);
    let viewport = viewport.clone();
    tab.connect_key_pressed(move |_, key, _, _| {
        if matches!(key, gtk::gdk::Key::Tab | gtk::gdk::Key::ISO_Left_Tab) {
            viewport.set_scroll_to_focus(true);
            let viewport = viewport.clone();
            gtk::glib::idle_add_local_once(move || viewport.set_scroll_to_focus(false));
        }
        gtk::glib::Propagation::Proceed
    });
    root.add_controller(tab);
}

fn view_of(adjustment: &gtk::Adjustment) -> View {
    View {
        value: adjustment.value(),
        page: adjustment.page_size(),
        upper: adjustment.upper(),
    }
}

/// Says the position, if there is one due.
fn say(shared: &Rc<RefCell<Shared>>, adjustment: &gtk::Adjustment, output: &relm4::Sender<Output>) {
    let mut shared = shared.borrow_mut();
    let Some(item) = shared.item.filter(|_| shared.built) else {
        return;
    };
    let view = shared.view.unwrap_or_else(|| view_of(adjustment));
    if let Some(position) = shared.tracker.due(view) {
        let _ = output.send(Output::Position {
            item,
            place: position.place,
            seen: position.seen,
        });
    }
}

impl Bridge {
    fn say(&self, sender: &ComponentSender<Self>) {
        say(&self.shared, &self.adjustment, sender.output_sender());
    }

    fn arm(sender: &ComponentSender<Self>, delay: Duration, wait: Wait) {
        let input = sender.input_sender().clone();
        gtk::glib::timeout_add_local_once(delay, move || {
            let _ = input.send(Input::Tick(wait));
        });
    }

    // --- An article comes and goes ---

    fn show(
        &mut self,
        item: ItemId,
        mut document: Content,
        place: Option<f64>,
        sender: &ComponentSender<Self>,
    ) {
        // What the person got to in the one that goes is said with its item,
        // before the new one is the item on show.
        self.leave(sender);
        self.shared.borrow_mut().item = Some(item);
        if place.is_some_and(|place| place >= 1.0) {
            // It was finished when it was closed: the core knows it.
            self.shared.borrow_mut().tracker.finished_before();
        }
        let ticket = self.asked.ask();
        self.session = Some(Session {
            ticket,
            builder: None,
            built: false,
            place: fraction(place),
            moved: false,
            anchor: None,
            direction: document.direction,
            in_flight: 0,
            memory: 0,
            ticks: 0,
        });
        self.root.set_visible(true);

        // Reading a text of megabytes is no work for the thread of the window.
        let markdown = std::mem::take(&mut document.markdown);
        drop(document);
        let reading = gtk::gio::spawn_blocking(move || blocks::parse(&markdown));
        let input = sender.input_sender().clone();
        relm4::spawn_local(async move {
            let _ = input.send(Input::Parsed(ticket, reading.await.ok()));
        });
    }

    fn clear(&mut self, sender: &ComponentSender<Self>) {
        self.leave(sender);
        self.shared.borrow_mut().item = None;
        self.asked.cancel();
        self.session = None;
        self.root.set_visible(false);
    }

    /// The article on show goes: what the person got to is said first.
    fn leave(&mut self, sender: &ComponentSender<Self>) {
        self.say(sender);
        {
            let mut shared = self.shared.borrow_mut();
            shared.built = false;
            shared.view = None;
            shared.tracker.reset();
        }
        self.waits.changed = None;
        self.waits.end_since = None;
        self.column = new_column();
        self.clamp.set_child(Some(&self.column));
        self.applying.set(true);
        self.adjustment.set_value(0.0);
        self.applying.set(false);
    }

    fn parsed(
        &mut self,
        ticket: Ticket,
        blocks: Option<Vec<Block>>,
        sender: &ComponentSender<Self>,
    ) {
        if !self.asked.is_current(ticket) {
            return;
        }
        let Some(blocks) = blocks else {
            self.note(&gettext("The text could not be shown."));
            self.built(sender);
            return;
        };
        if let Some(direction) = self.direction() {
            self.column.set_direction(direction);
        }
        let output = sender.output_sender().clone();
        let on_link: Rc<dyn Fn(&str)> = Rc::new(move |address| {
            let _ = output.send(Output::Link(address.to_owned()));
        });
        if let Some(session) = &mut self.session {
            session.builder =
                Some(Builder::new(&self.column, blocks, on_link).with_direction(session.direction));
        }
        self.build(ticket, sender);
    }

    /// A line of quiet text where there is nothing to read.
    fn note(&self, text: &str) {
        let label = gtk::Label::new(Some(text));
        label.set_wrap(true);
        label.set_xalign(0.0);
        label.add_css_class("dimmed");
        if let Some(direction) = self.direction() {
            label.set_direction(direction);
        }
        self.column.append(&label);
    }

    /// The direction of the text of the article on show, if it says one.
    fn direction(&self) -> Option<gtk::TextDirection> {
        self.session
            .as_ref()
            .and_then(|session| session.direction)
            .map(|direction| match direction {
                TextDirection::LeftToRight => gtk::TextDirection::Ltr,
                TextDirection::RightToLeft => gtk::TextDirection::Rtl,
            })
    }

    fn build(&mut self, ticket: Ticket, sender: &ComponentSender<Self>) {
        if !self.asked.is_current(ticket) {
            return;
        }
        if let Some(session) = &mut self.session {
            session.ticks += 1;
        }
        let Some(builder) = self
            .session
            .as_mut()
            .and_then(|session| session.builder.as_mut())
        else {
            return;
        };
        let started = Instant::now();
        let (mut steps, mut work) = (0, 0);
        let mut more = true;
        while started.elapsed() < BUILD_BUDGET && steps < BUILD_STEPS && work < BUILD_WORK {
            let Some(done) = builder.step() else {
                more = false;
                break;
            };
            steps += 1;
            work += done;
        }
        if more {
            // After the frames: a frame is of higher priority than an idle.
            let input = sender.input_sender().clone();
            gtk::glib::idle_add_local_once(move || {
                let _ = input.send(Input::Build(ticket));
            });
        } else {
            if self.column.first_child().is_none() {
                self.note(&gettext("This article has no readable content"));
            }
            self.built(sender);
        }
        self.pump_images(sender);
    }

    fn built(&mut self, sender: &ComponentSender<Self>) {
        let moved = self.session.as_mut().is_some_and(|session| {
            session.built = true;
            session.moved
        });
        self.shared.borrow_mut().built = true;
        if moved {
            // The person was reading while the text was built: where they are
            // is the place, and the old place does not pull them back.
            self.hold();
            self.shared.borrow_mut().tracker.moved();
            self.changed(sender);
        } else {
            self.restore();
            self.settle();
        }
        self.watch_end(false, sender);
        self.pump_images(sender);
    }

    // --- Where the view is ---

    /// Where the text starts in what is scrolled, and its height. The screen may
    /// have put something above the text and below it (the head of the article):
    /// that is not text, and the places are counted without it.
    fn text(&self) -> (f64, f64) {
        self.root
            .child()
            .and_downcast::<gtk::Viewport>()
            .and_then(|viewport| viewport.child())
            .and_then(|sheet| self.clamp.compute_bounds(&sheet))
            .map_or((0.0, self.adjustment.upper()), |bounds| {
                (f64::from(bounds.y()), f64::from(bounds.height()))
            })
    }

    /// Goes to `place`, as an article that opens there does.
    fn go(&mut self, place: f64) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        session.place = fraction(Some(place));
        session.moved = false;
        session.anchor = None;
        if place >= 1.0 {
            self.shared.borrow_mut().tracker.finished_before();
        }
        self.restore();
        self.settle();
    }

    /// The five seconds with the end in view are of a text on screen: they begin
    /// again when the pane comes back.
    fn mapped(&mut self, sender: &ComponentSender<Self>) {
        self.waits.end_since = None;
        if self.session.as_ref().is_some_and(|session| session.built) {
            self.watch_end(false, sender);
        }
    }

    /// Notes where the view is by the text.
    fn hold(&mut self) {
        let anchor = self.anchor();
        if let Some(session) = &mut self.session {
            session.anchor = anchor;
        }
    }

    /// The place that the article opened at becomes a block of the text when the
    /// text is whole: all of it laid out, and no image still to come.
    fn settle(&mut self) {
        let whole = self
            .column
            .last_child()
            .is_some_and(|last| last.height() > 0);
        let waits = self.session.as_ref().is_some_and(|session| {
            session.place.is_some()
                && !session.moved
                && session.anchor.is_none()
                && session.in_flight == 0
                && session.builder.as_ref().is_none_or(|builder| {
                    builder.images.iter().all(|slot| slot.fate != Fate::Waiting)
                })
        });
        if whole && waits {
            self.hold();
        }
    }

    /// Back to where the person is: the text still grows, images come and the
    /// window changes size, and none of that is a move of the person. By the
    /// block they were at; until they have a place of their own, by the place
    /// that the article opened at.
    fn restore(&self) {
        let Some(session) = self.session.as_ref().filter(|session| session.built) else {
            return;
        };
        let (above, text) = self.text();
        let to = match &session.anchor {
            Some(anchor) => self
                .top_of(&anchor.block)
                .map(|(top, height)| above + top + anchor.into * height),
            None => session
                .place
                .filter(|_| !session.moved)
                .map(|place| above + place * text),
        };
        let Some(to) = to else {
            return;
        };
        let end = (self.adjustment.upper() - self.adjustment.page_size()).max(0.0);
        let to = to.clamp(0.0, end);
        if (to - self.adjustment.value()).abs() >= 0.5 {
            self.applying.set(true);
            self.adjustment.set_value(to);
            self.applying.set(false);
        }
        self.shared.borrow_mut().view = Some(view_of(&self.adjustment));
    }

    /// Where a block of the text starts in the scrolled text, and its height.
    fn top_of(&self, block: &gtk::Widget) -> Option<(f64, f64)> {
        let bounds = block.compute_bounds(&self.clamp)?;
        Some((f64::from(bounds.y()), f64::from(bounds.height()).max(1.0)))
    }

    /// The block at the top edge of the view. The widget under a point a few
    /// pixels down is the one asked, so that the gap between two blocks is
    /// not an answer.
    fn anchor(&self) -> Option<Anchor> {
        // The blocks are found by the coordinates of the text.
        let value = self.adjustment.value() - self.text().0;
        let x = f64::from(self.clamp.width()) / 2.0;
        for down in (0..=120).step_by(6) {
            let Some(hit) = self
                .clamp
                .pick(x, value + f64::from(down), gtk::PickFlags::DEFAULT)
            else {
                continue;
            };
            let Some(block) = self.block_of(&hit) else {
                continue;
            };
            let (top, height) = self.top_of(&block)?;
            return Some(Anchor {
                into: (value - top) / height,
                block,
            });
        }
        None
    }

    /// The widget that stands for what was hit: the whole of an image or of a
    /// table (what is inside them changes), or the leaf.
    fn block_of(&self, hit: &gtk::Widget) -> Option<gtk::Widget> {
        let column: &gtk::Widget = self.column.upcast_ref();
        let mut found = None;
        let mut at = Some(hit.clone());
        while let Some(widget) = at {
            if &widget == column {
                break;
            }
            let whole =
                widget.has_css_class("bridge-image") || widget.has_css_class("bridge-table");
            let leaf = found.is_none()
                && (widget.is::<gtk::Label>()
                    || widget.is::<gtk::Picture>()
                    || widget.is::<gtk::Separator>());
            if whole || leaf {
                found = Some(widget.clone());
            }
            at = widget.parent();
        }
        found.filter(|block| block.is_ancestor(column))
    }

    fn resized(&mut self, sender: &ComponentSender<Self>) {
        if self.session.as_ref().is_some_and(|session| session.built) {
            self.restore();
            self.settle();
            self.watch_end(false, sender);
        }
    }

    fn scrolled(&mut self, by_person: bool, sender: &ComponentSender<Self>) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        // While the text is built the numbers mean nothing, but the person is
        // already reading: what they do counts, and the old place does not pull
        // them away at the end.
        session.moved |= by_person;
        if !session.built {
            return;
        }
        if by_person {
            self.hold();
            self.shared.borrow_mut().tracker.moved();
            self.changed(sender);
        }
        self.watch_end(by_person, sender);
    }

    /// The view changed: say it when the person has been quiet for a while.
    fn changed(&mut self, sender: &ComponentSender<Self>) {
        self.waits.changed = Some(Instant::now());
        if !self.waits.quiet_armed {
            self.waits.quiet_armed = true;
            Self::arm(sender, timing().quiet, Wait::Quiet);
        }
    }

    /// Starts or stops the count of the five seconds with the end in view.
    fn watch_end(&mut self, by_person: bool, sender: &ComponentSender<Self>) {
        if view_of(&self.adjustment).at_end() {
            if self.waits.end_since.is_none() {
                self.waits.end_since = Some(Instant::now());
                if !self.waits.end_armed {
                    self.waits.end_armed = true;
                    Self::arm(sender, timing().end, Wait::End);
                }
            }
        } else {
            self.waits.end_since = None;
            let reopened = {
                let mut shared = self.shared.borrow_mut();
                // Only the person reopens what was finished: a window that
                // changes size does not.
                let finished = by_person && shared.tracker.is_finished();
                if finished {
                    shared.tracker.reopen();
                }
                finished
            };
            if reopened {
                self.changed(sender);
            }
        }
    }

    fn tick(&mut self, wait: Wait, sender: &ComponentSender<Self>) {
        match wait {
            Wait::Quiet => {
                self.waits.quiet_armed = false;
                if let Some(since) = self.waits.changed {
                    let left = timing().quiet.saturating_sub(since.elapsed());
                    if left.is_zero() {
                        self.waits.changed = None;
                        self.say(sender);
                    } else {
                        self.waits.quiet_armed = true;
                        Self::arm(sender, left, Wait::Quiet);
                    }
                }
            }
            Wait::End => {
                self.waits.end_armed = false;
                if !self.root.is_mapped() {
                    // Nobody is looking: `Mapped` begins the count again.
                    return;
                }
                let Some(since) = self.waits.end_since else {
                    return;
                };
                let left = timing().end.saturating_sub(since.elapsed());
                if left.is_zero() {
                    if self.session.as_ref().is_some_and(|session| session.built) {
                        self.shared.borrow_mut().tracker.finish();
                        self.say(sender);
                    }
                } else {
                    self.waits.end_armed = true;
                    Self::arm(sender, left, Wait::End);
                }
            }
        }
    }

    // --- Images ---

    fn on_event(&mut self, event: &Event, sender: &ComponentSender<Self>) {
        let images_came = matches!(
            event,
            Event::Reload
                | Event::Downloaded {
                    came: Came::Images,
                    ..
                }
        );
        if !images_came {
            return;
        }
        if let Some(builder) = self
            .session
            .as_mut()
            .and_then(|session| session.builder.as_mut())
        {
            for slot in &mut builder.images {
                if slot.fate == Fate::Missing {
                    slot.fate = Fate::Waiting;
                }
            }
        }
        self.pump_images(sender);
    }

    /// Asks the core for the next images, a few at a time, from the top.
    fn pump_images(&mut self, sender: &ComponentSender<Self>) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let Some(builder) = session.builder.as_mut() else {
            return;
        };
        while session.in_flight < IMAGES_AT_ONCE {
            let Some((at, slot)) = builder
                .images
                .iter_mut()
                .enumerate()
                .find(|(_, slot)| slot.fate == Fate::Waiting)
            else {
                return;
            };
            slot.fate = Fate::Asked;
            session.in_flight += 1;
            let ticket = session.ticket;
            let answer = self.services.core.image(slot.address.clone());
            ask(
                sender,
                async move { Input::Cached(ticket, at, answer.await) },
            );
        }
    }

    fn cached(
        &mut self,
        ticket: Ticket,
        at: usize,
        answer: Result<Option<CachedImage>, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        if !self.asked.is_current(ticket) {
            return;
        }
        match answer {
            Ok(Some(cached)) => {
                let (path, kind) = (cached.path, cached.media_type);
                let reading = gtk::gio::spawn_blocking(move || pictures::decode(&path, kind));
                let input = sender.input_sender().clone();
                relm4::spawn_local(async move {
                    let answer = reading.await.unwrap_or(Err(Problem::Unreadable));
                    let _ = input.send(Input::Decoded(ticket, at, answer));
                });
            }
            // The cache does not have it yet: it is asked again when the core
            // says that images came. An error is the same, and is not shown:
            // the alt text is there.
            Ok(None) | Err(_) => self.settled(at, Fate::Missing, sender),
        }
    }

    fn decoded(
        &mut self,
        ticket: Ticket,
        at: usize,
        answer: Result<Decoded, Problem>,
        sender: &ComponentSender<Self>,
    ) {
        if !self.asked.is_current(ticket) {
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match answer {
            Ok(picture) if session.memory + picture.size() <= MEMORY.with(Cell::get) => {
                session.memory += picture.size();
                if let Some(slot) = session
                    .builder
                    .as_mut()
                    .and_then(|builder| builder.images.get_mut(at))
                {
                    slot.show(&picture.texture());
                }
                self.settled(at, Fate::Shown, sender);
            }
            Ok(_) | Err(_) => self.settled(at, Fate::Broken, sender),
        }
    }

    /// An image is done, one way or the other: the next one is asked.
    fn settled(&mut self, at: usize, fate: Fate, sender: &ComponentSender<Self>) {
        if let Some(session) = &mut self.session {
            session.in_flight = session.in_flight.saturating_sub(1);
            if let Some(slot) = session
                .builder
                .as_mut()
                .and_then(|builder| builder.images.get_mut(at))
            {
                slot.fate = fate;
            }
        }
        self.pump_images(sender);
    }
}

#[cfg(test)]
mod tests;
