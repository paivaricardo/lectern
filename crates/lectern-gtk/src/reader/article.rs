// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page of the article in the column (TAR-101): what the reader does with
//! the secure view of `webview::`.
//!
//! - **The style** is the core's: the settings and the fonts are read, `stylesheet`
//!   makes the sheet, and it goes to the page as the command `style`, before the
//!   first article, and again at every change of a setting or of the colours of the
//!   system. The page keeps its place.
//! - **The opening** asks the core for the page of the article and for the place
//!   the person left it at, and sends one `open` with both; the view is made once
//!   and is never loaded again.
//! - **The progress** is the core's `ReadingSession`: what the page says
//!   (`relocate`) goes in, a `Save` comes out, and each save is one call of the
//!   core. The limit of one save a second lives in the session.
//! - **The keys** that the page gives back are the actions of the window; the ones
//!   at the end of the article go to the session first.

use std::time::Duration;

use lectern_core::facade::{AppCore, FacadeError, ReaderDoor};
use lectern_core::library::types::TextDirection;
use lectern_core::reader::fonts::FontEntry;
use lectern_core::reader::page::{Header, Page, Tile, TileColor};
use lectern_core::reader::progress::{
    Clock, KeyAtEnd, MonotonicClock, ReadingPlace, ReadingSession, Save, View,
};
use lectern_core::reader::protocol::{Command, Dir, Goto, Message};
use lectern_core::reader::scheme::Route;
use lectern_core::reader::settings::{Layout as ReadingLayout, ReaderSettings};
use lectern_core::reader::style::{self, Styles};
use relm4::gtk::gdk;
use relm4::gtk::glib;
use relm4::{adw, gtk, ComponentController, ComponentSender};

use gtk::prelude::*;

use super::{head, line, Input, Reader};
use crate::actions::catalog::{self, Delivery};
use crate::contract::ItemId;
use crate::core::ask;
use crate::webview::bridge::PageLink;
#[cfg(not(test))]
use crate::webview::scheme;
use crate::webview::view;

/// What the core answers to the two questions of the style.
pub type Asked = (
    Result<ReaderSettings, FacadeError>,
    Result<Vec<FontEntry>, FacadeError>,
);

/// What the page has of the style, and what the reader holds to keep it so.
#[derive(Default)]
pub struct Style {
    /// The sheet last sent. `None` until the settings are read once.
    sent: Option<Styles>,
    /// The signal of the colours of the system, taken off when the reader goes.
    dark: Option<glib::SignalHandlerId>,
    /// The settings were asked for again, and the answer is not here: an article
    /// that opens waits for it, so that the style always goes before the `open`.
    pending: bool,
}

impl Style {
    /// Whether a style was sent: nothing opens before one.
    pub fn known(&self) -> bool {
        self.sent.is_some() && !self.pending
    }

    /// The size of the text that the sheet sent gives, as the sheet writes it
    /// (`18px`).
    #[cfg(test)]
    pub fn font_size(&self) -> Option<String> {
        const NAME: &str = "--reader-font-size:";
        let css = &self.sent.as_ref()?.css;
        let rest = &css[css.find(NAME)? + NAME.len()..];
        Some(rest[..rest.find(';')?].trim().to_owned())
    }

    /// What the page was told of its background and its colour scheme.
    #[cfg(test)]
    pub fn attrs(&self) -> Option<lectern_core::reader::style::PageAttrs> {
        self.sent.as_ref().map(|styles| styles.attrs)
    }
}

impl Drop for Style {
    fn drop(&mut self) {
        if let Some(handler) = self.dark.take() {
            adw::StyleManager::default().disconnect(handler);
        }
    }
}

/// The progress of the article on the page.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a separate thing that is under way"
)]
pub struct Reading {
    /// Which opening it is: an answer of an article that left is not of this one.
    opening: u64,
    item: ItemId,
    session: ReadingSession<MonotonicClock>,
    clock: MonotonicClock,
    /// The place that the page last told, as a share of the text.
    at: Option<f64>,
    /// The place to open the page at when it is asked for again (the pictures
    /// came): the saved place until the person moves, then where the person
    /// moved to. Not `at`: the first thing that a page tells is its top, before
    /// the place is restored.
    resume: Option<f64>,
    /// When a tick of the session was asked for, on the clock.
    waiting: Option<Duration>,
    /// The text goes from right to left.
    rtl: bool,
    /// What the page of the article says, to know a new page from the same.
    shown: u64,
    /// The words around the title, to ask the same page again.
    header: Header,
    /// The text has pictures.
    pictures: bool,
    /// The page is being asked for again, for the pictures that came.
    refreshing: bool,
    /// Some pictures came while the person had a selection: the page is
    /// asked for again when it is gone.
    waiting_for_the_selection: bool,
    /// The person has some text selected.
    selecting: bool,
}

/// A number for a page, to tell a page that changed from one that did not.
fn fingerprint(page: &Page) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    page.html.hash(&mut hasher);
    hasher.finish()
}

impl Reading {
    /// The place that the page last told.
    pub fn at(&self) -> Option<f64> {
        self.at
    }

    /// Where the page opens when it is asked for again.
    #[cfg(test)]
    pub fn reopen_place(&self) -> Option<f64> {
        self.resume.or(self.at)
    }

    /// The session, for the tests that read what it believes.
    #[cfg(test)]
    pub fn session(&self) -> &ReadingSession<MonotonicClock> {
        &self.session
    }
}

/// What the core said of a save of the progress.
#[derive(Debug)]
pub struct Saved {
    opening: u64,
    item: ItemId,
    result: Result<(), FacadeError>,
}

/// Why the library is read again for the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The library changed (the phone, a save that was told back).
    Changed,
    /// A save failed.
    Failed,
}

///
/// In a test the shell of the page is read from the folder `reader/` of the
/// repository, as the core of a test has no folder of the package.
#[cfg(test)]
pub fn own_view(core: &AppCore) -> view::Init {
    use std::sync::atomic::{AtomicU32, Ordering};
    static VIEWS: AtomicU32 = AtomicU32::new(0);
    let folder = crate::testing::folder().join(format!(
        "filter-own-{}",
        VIEWS.fetch_add(1, Ordering::Relaxed)
    ));
    view::Init::new(
        std::sync::Arc::new(crate::webview::testing::Front::new(
            core,
            std::sync::Arc::default(),
        )),
        folder,
    )
}

/// The view of the app: the core's door as its resolver and a folder of the
/// instance's own for the content filter.
#[cfg(not(test))]
pub fn own_view(core: &AppCore) -> view::Init {
    use std::sync::atomic::{AtomicU32, Ordering};
    static VIEWS: AtomicU32 = AtomicU32::new(0);
    let folder = glib::user_runtime_dir().join(format!(
        "lectern-filter-{}-{}",
        std::process::id(),
        VIEWS.fetch_add(1, Ordering::Relaxed)
    ));
    let door: std::sync::Arc<dyn lectern_core::facade::ReaderDoor> =
        std::sync::Arc::new(core.clone());
    view::Init::new(std::sync::Arc::new(scheme::Door(door)), folder)
}

/// The words around the title that the page shows, in the language of the
/// screen: the core puts them in the page as text.
pub(super) fn header_of(row: &lectern_core::facade::row::Row, words: Option<u32>) -> Header {
    let site = line::site(&row.item);
    Header {
        source: site.map(str::to_owned),
        tile: site.and_then(|site| {
            TileColor::new(head::tile_color(site)).map(|color| Tile {
                letter: head::initial_of(site),
                color,
            })
        }),
        author: line::author(&row.item).map(str::to_owned),
        date: Some(head::date_label(row)),
        reading_time: line::whole(words),
        tags: row.tags.iter().map(|tag| tag.name.clone()).collect(),
    }
}

impl Reader {
    /// The reader is built: the style is read, and the colours of the system
    /// and the window in use are watched.
    pub(super) fn start(&mut self, sender: &ComponentSender<Self>) {
        self.restyle(sender);
        let input = sender.input_sender().clone();
        self.style.dark = Some(adw::StyleManager::default().connect_dark_notify(move |_| {
            let _ = input.send(Input::Restyle);
        }));
        let input = sender.input_sender().clone();
        for (signal, on) in [("map", true), ("unmap", false)] {
            let input = input.clone();
            self.body.connect_local(signal, true, move |_| {
                let _ = input.send(Input::Active(on));
                None
            });
        }
        let style = std::rc::Rc::new(std::cell::RefCell::new(None::<glib::WeakRef<gtk::Window>>));
        self.body.connect_root_notify(move |body| {
            let Some(window) = body.root().and_downcast::<gtk::Window>() else {
                return;
            };
            let known = style.borrow().as_ref().and_then(glib::WeakRef::upgrade);
            if known.as_ref() == Some(&window) {
                return;
            }
            *style.borrow_mut() = Some(window.downgrade());
            let input = input.clone();
            window.connect_is_active_notify(move |window| {
                let _ = input.send(Input::Active(window.is_active()));
            });
        });
    }

    // --- The style ---

    /// Reads the settings and the fonts again, to send the style.
    pub(super) fn restyle(&mut self, sender: &ComponentSender<Self>) {
        let ticket = self.styled.ask();
        self.style.pending = true;
        let (settings, fonts) = (
            self.services.core.reader_settings(),
            self.services.core.reader_fonts(),
        );
        ask(sender, async move {
            Input::Styled(ticket, Box::new((settings.await, fonts.await)))
        });
    }

    /// The core answered: the sheet goes to the page, which keeps its place.
    pub(super) fn styled(
        &mut self,
        ticket: crate::core::latest::Ticket,
        asked: Asked,
        sender: &ComponentSender<Self>,
    ) {
        if !self.styled.is_current(ticket) {
            return;
        }
        self.style.pending = false;
        let (settings, fonts) = asked;
        // A setting that cannot be read is the default one: a page with no style
        // is worse than a page with the usual one.
        let settings = settings.unwrap_or_else(|error| {
            tracing::warn!(?error, "the reading settings could not be read");
            ReaderSettings::default()
        });
        let fonts = fonts.unwrap_or_else(|error| {
            tracing::warn!(?error, "the fonts could not be read");
            Vec::new()
        });
        let dark = adw::StyleManager::default().is_dark();
        match style::stylesheet(&settings, &fonts, dark) {
            Ok(styles) => {
                let paged = settings.layout != ReadingLayout::Scrolled;
                self.state.set_paged(paged);
                let handle = self.view.model().handle();
                handle.set_paged(paged);
                if self.style.sent.as_ref() != Some(&styles) {
                    #[cfg(test)]
                    self.order.push("style");
                    handle.send(Command::from(styles.clone()));
                    self.style.sent = Some(styles);
                }
            }
            Err(error) => {
                tracing::warn!(?error, "the style of the page could not be made");
            }
        }
        // An article that waited for the style goes on.
        if self.opening.is_some() {
            self.advance(sender);
        }
    }

    // --- The opening ---

    /// The text is here: the page and the place are asked for.
    pub(super) fn ask_page(&mut self, sender: &ComponentSender<Self>) {
        let (Some(opening), Some(open)) = (self.opening.as_mut(), self.item) else {
            return;
        };
        let (Some(Ok(row)), Some(Ok(lectern_core::facade::row::ArticleText::Ready(text)))) =
            (&opening.row, &opening.text)
        else {
            return;
        };
        opening.asked_page = true;
        let ticket = opening.ticket;
        let header = header_of(row, text.words);
        let core = &self.services.core;
        let (page, stored) = (
            core.open_article(open.id, header),
            core.reading_place(open.id),
        );
        ask(
            sender,
            async move { Input::Page(ticket, Box::new(page.await)) },
        );
        ask(sender, async move {
            Input::Stored(ticket, Box::new(stored.await))
        });
    }

    /// Opens the article on the page, with a session for its progress.
    pub(super) fn begin(
        &mut self,
        item: ItemId,
        stored: Option<ReadingPlace>,
        page: &Page,
        header: Header,
        pictures: bool,
        sender: &ComponentSender<Self>,
    ) {
        let Ok(address) = Route::Article(item).address() else {
            tracing::error!("the address of an article could not be made");
            return;
        };
        let rtl = page.direction == TextDirection::RightToLeft;
        self.openings += 1;
        let clock = MonotonicClock::new();
        self.reading = Some(Reading {
            opening: self.openings,
            item,
            session: ReadingSession::open(clock, stored),
            clock,
            at: None,
            resume: stored.map(ReadingPlace::place),
            waiting: None,
            rtl,
            shown: fingerprint(page),
            header,
            pictures,
            refreshing: false,
            waiting_for_the_selection: false,
            selecting: false,
        });
        let dir = if rtl { Dir::Rtl } else { Dir::Ltr };
        let place = stored.map(ReadingPlace::place);
        #[cfg(test)]
        self.order.push("open");
        self.view
            .model()
            .handle()
            .open(&address, page.language.clone(), dir, place);
        let in_use = self.in_use();
        if let Some(reading) = self.reading.as_mut().filter(|_| !in_use) {
            let _ = reading.session.pause();
        }
        // The session may have something to ask for already: an article of one
        // screen counts its five seconds from the opening.
        self.reschedule(sender);
    }

    /// The pictures of the open article were downloaded: the page, which showed
    /// the missing ones as their alternative text, is asked for again, once for
    /// the whole download. It is put on the screen, in the place the person is
    /// at, only if it is not the same page, and not while there is a selection
    /// that a new page would take away.
    pub(super) fn images_came(&mut self, sender: &ComponentSender<Self>) {
        let Some(reading) = self.reading.as_mut() else {
            return;
        };
        if !reading.pictures || reading.refreshing {
            return;
        }
        if reading.selecting {
            reading.waiting_for_the_selection = true;
            return;
        }
        reading.refreshing = true;
        let opening = reading.opening;
        let page = self
            .services
            .core
            .open_article(reading.item, reading.header.clone());
        ask(sender, async move {
            Input::PageAgain(opening, Box::new(page.await))
        });
    }

    /// The page asked for again after the pictures came.
    pub(super) fn page_again(&mut self, opening: u64, answer: Result<Page, FacadeError>) {
        let Some(reading) = self.reading.as_mut().filter(|it| it.opening == opening) else {
            return;
        };
        reading.refreshing = false;
        let Ok(page) = answer else {
            return;
        };
        let shown = fingerprint(&page);
        if shown == reading.shown {
            return;
        }
        if reading.selecting {
            reading.waiting_for_the_selection = true;
            return;
        }
        reading.shown = shown;
        let Ok(address) = Route::Article(reading.item).address() else {
            return;
        };
        let dir = if reading.rtl { Dir::Rtl } else { Dir::Ltr };
        self.view.model().handle().open(
            &address,
            page.language.clone(),
            dir,
            reading.resume.or(reading.at),
        );
    }

    /// The article leaves the page (another one, or none): what the session
    /// kept back is saved now, and it is let go.
    pub(super) fn leave(&mut self) {
        let Some(mut reading) = self.reading.take() else {
            return;
        };
        let save = reading.session.flush();
        let (core, item) = (self.services.core.clone(), reading.item);
        let task = match save {
            Some(Save::Place(place)) => Some(core.save_reading_place(item, place)),
            Some(Save::Finished) => Some(core.finish_reading(item)),
            None => None,
        };
        if let Some(task) = task {
            relm4::spawn_local(async move {
                if let Err(error) = task.await {
                    tracing::warn!(?error, "the last place of an article could not be saved");
                }
            });
        }
    }

    // --- What the page says ---

    /// What the view says: the page's messages, and what became of the view.
    pub(super) fn on_view(&mut self, output: view::Output, sender: &ComponentSender<Self>) {
        #[cfg(test)]
        self.trace
            .push(format!("{output:?}").chars().take(100).collect());
        match output {
            view::Output::Message(message) => self.heard(message, sender),
            // The view shows its own page, with the way to try again.
            view::Output::Stopped(stop) => tracing::warn!(?stop, "the reader stopped"),
            // The size of the type is a setting that has no control today.
            view::Output::Wheel { .. } | view::Output::Pinch(_) => {}
        }
    }

    fn heard(&mut self, message: Message, sender: &ComponentSender<Self>) {
        // What the article that was left says in the turn of the change is not the
        // new article's: its place must not be saved there.
        if !self.view.model().handle().is_current(&message) {
            return;
        }
        match message {
            Message::Relocate {
                place,
                seen,
                end_in_view,
                moved,
                ..
            } => self.relocated(place, seen, end_in_view, moved, sender),
            Message::Key {
                key,
                ctrl,
                alt,
                shift,
                meta,
                repeat,
                ..
            } => self.key(
                &key,
                Mods {
                    ctrl,
                    alt,
                    shift,
                    meta,
                },
                repeat,
                sender,
            ),
            // The pictures that came wait for a selection to be gone.
            Message::Selection { collapsed, .. } => {
                if let Some(reading) = self.reading.as_mut() {
                    reading.selecting = !collapsed;
                    if collapsed && std::mem::take(&mut reading.waiting_for_the_selection) {
                        self.images_came(sender);
                    }
                }
            }
            // The menu, the find and the footnotes have no screen
            // today: their messages arrive and go nowhere. An external link was
            // opened by the view, once.
            Message::Error { module, text, .. } => {
                tracing::debug!(?module, ?text, "a module of the page failed");
            }
            Message::Ready
            | Message::ContextMenu { .. }
            | Message::Link { .. }
            | Message::FindResult { .. }
            | Message::FontsMissing { .. } => {}
        }
    }

    /// The page moved: the person's place goes to the session.
    fn relocated(
        &mut self,
        place: f64,
        seen: f64,
        end_in_view: bool,
        moved: bool,
        sender: &ComponentSender<Self>,
    ) {
        let Some(view) = View::new(place, seen, end_in_view) else {
            return;
        };
        let Some(reading) = self.reading.as_mut() else {
            return;
        };
        reading.at = Some(place);
        if moved {
            reading.resume = Some(place);
        }
        let save = if moved {
            reading.session.moved(view)
        } else {
            reading.session.shown(view)
        };
        if moved {
            self.phone.touch();
        }
        // A band that offers a place that the person has now reached has
        // nothing left to offer.
        if self.banner.is_some() && self.phone.passed(place) {
            self.banner = None;
        }
        self.save(save, sender);
        self.reschedule(sender);
    }

    /// Asks the core for what the session said to save.
    fn save(&mut self, save: Option<Save>, sender: &ComponentSender<Self>) {
        let (Some(save), Some(reading)) = (save, self.reading.as_ref()) else {
            return;
        };
        let (opening, item) = (reading.opening, reading.item);
        let core = &self.services.core;
        let task = match save {
            Save::Place(place) => core.save_reading_place(item, place),
            Save::Finished => core.finish_reading(item),
        };
        ask(sender, async move {
            Input::Saved(Saved {
                opening,
                item,
                result: task.await,
            })
        });
    }

    /// The core answered a save.
    pub(super) fn saved(&mut self, saved: Saved, sender: &ComponentSender<Self>) {
        let current = self
            .reading
            .as_mut()
            .filter(|reading| reading.opening == saved.opening);
        let Some(reading) = current else {
            if let Err(error) = saved.result {
                // The article was left: there is nothing to ask again for.
                tracing::warn!(?error, "the place of an article that left was not saved");
            }
            return;
        };
        match saved.result {
            Ok(()) => {
                if reading.session.answered() {
                    self.read_kept(sender, Why::Changed);
                }
            }
            Err(error) => {
                // No title in the log, and no toast: the person reads on.
                tracing::warn!(?error, "could not save the reading progress");
                let _ = saved.item;
                self.read_kept(sender, Why::Failed);
            }
        }
    }

    /// Reads the place that the library holds, for the session.
    pub(super) fn read_kept(&mut self, sender: &ComponentSender<Self>, why: Why) {
        let Some(reading) = self.reading.as_ref() else {
            return;
        };
        let (opening, stored) = (
            reading.opening,
            self.services.core.reading_place(reading.item),
        );
        ask(sender, async move {
            Input::Kept(opening, why, Box::new(stored.await))
        });
    }

    /// The core said what the library holds.
    pub(super) fn kept(
        &mut self,
        opening: u64,
        why: Why,
        stored: Result<Option<ReadingPlace>, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        let Some(reading) = self
            .reading
            .as_mut()
            .filter(|reading| reading.opening == opening)
        else {
            return;
        };
        let stored = match stored {
            Ok(stored) => stored,
            Err(error) => {
                tracing::warn!(?error, "the place of the article could not be read");
                return;
            }
        };
        match why {
            Why::Failed => {
                reading.session.failed(stored);
                self.reschedule(sender);
            }
            Why::Changed => {
                // The phone moved it, when it is news.
                if let Some(place) = reading.session.adopt(stored) {
                    self.phone_got_to(place.place());
                }
            }
        }
    }

    /// Another device got to `place`: the page goes there if nobody moved it
    /// here, and the band offers it if somebody did (`phone.rs`).
    fn phone_got_to(&mut self, place: f64) {
        let now = self.reading.as_ref().and_then(Reading::at);
        match self.phone.heard(place, now) {
            super::phone::Verdict::Nothing => {}
            super::phone::Verdict::Go(place) => self.go_to(place),
            super::phone::Verdict::Offer(place) => self.banner = Some(place),
        }
    }

    /// Takes the page to `place`, a share of the text.
    pub(super) fn go_to(&mut self, place: f64) {
        if let Some(reading) = self.reading.as_mut() {
            reading.resume = Some(place);
        }
        self.view.model().handle().send(Command::Goto {
            to: Goto::Place(place),
        });
        self.phone.went_to(place);
    }

    // --- The clock of the session ---

    /// Asks for a tick when the session has something to wait for.
    fn reschedule(&mut self, sender: &ComponentSender<Self>) {
        let Some(reading) = self.reading.as_mut() else {
            return;
        };
        let Some(deadline) = reading.session.deadline() else {
            return;
        };
        if reading.waiting == Some(deadline) {
            return;
        }
        reading.waiting = Some(deadline);
        let (opening, input) = (reading.opening, sender.input_sender().clone());
        let delay = deadline.saturating_sub(reading.clock.now());
        glib::timeout_add_local_once(delay, move || {
            let _ = input.send(Input::Tick(opening));
        });
    }

    /// The time the session waited for has come.
    pub(super) fn tick(&mut self, opening: u64, sender: &ComponentSender<Self>) {
        let Some(reading) = self
            .reading
            .as_mut()
            .filter(|reading| reading.opening == opening)
        else {
            return;
        };
        reading.waiting = None;
        let save = reading.session.tick();
        self.save(save, sender);
        self.reschedule(sender);
    }

    /// The window is, or is not, the one in use: an article that nobody reads
    /// does not finish.
    pub(super) fn active(&mut self, _active: bool, sender: &ComponentSender<Self>) {
        let active = self.in_use();
        let Some(reading) = self.reading.as_mut() else {
            return;
        };
        let save = if active {
            reading.session.resume();
            None
        } else {
            reading.session.pause()
        };
        reading.waiting = None;
        self.save(save, sender);
        self.reschedule(sender);
    }

    fn in_use(&self) -> bool {
        self.body.is_mapped()
            && self
                .body
                .root()
                .and_downcast::<gtk::Window>()
                .is_none_or(|window| window.is_active())
    }

    // --- The keys that the page gives back ---

    fn key(&mut self, key: &str, mods: Mods, repeat: bool, sender: &ComponentSender<Self>) {
        let Some(reading) = self.reading.as_mut() else {
            return;
        };
        // The keys that would turn the page past the end: the session decides
        // whether the article is finished, and the key is spent (the page does not
        // go on to another article).
        if mods.none() && is_next_page(key, reading.rtl) {
            let KeyAtEnd::Swallowed(save) = reading.session.key_at_end(repeat) else {
                return;
            };
            self.save(save, sender);
            self.reschedule(sender);
            return;
        }
        if key == "r" && mods.none() && !repeat {
            let settings = crate::actions::reader::Id::ReadingSettings;
            let _ = self.body.activate_action(&settings.detailed_name(), None);
            return;
        }
        if let Some(id) = action_of(key, mods) {
            if repeat && id.once_a_press() {
                return;
            }
            let _ = self.body.activate_action(&id.detailed_name(), None);
        }
    }
}

/// The modifiers of a key that the page gave back.
#[derive(Debug, Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a key has four modifiers, each held or not"
)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

impl Mods {
    fn none(self) -> bool {
        !(self.ctrl || self.alt || self.meta)
    }
}

/// Whether `key` is one that turns the page forward.
fn is_next_page(key: &str, rtl: bool) -> bool {
    match key {
        " " | "PageDown" => true,
        "ArrowRight" => !rtl,
        "ArrowLeft" => rtl,
        _ => false,
    }
}

/// The key of GTK for the `key` of a DOM event: a letter or a digit is its own
/// name, and so are `Delete` and the others that matter here.
fn keyval(key: &str) -> Option<gdk::Key> {
    gdk::Key::from_name(key)
}

/// The action of the window that a key of the page is, if one has it: only the
/// keys that the window takes when the focus is in the page (a letter, Delete);
/// the accelerators of the application never reach the page.
pub fn action_of(key: &str, mods: Mods) -> Option<catalog::Id> {
    let wanted = keyval(key)?.to_lower();
    // A capital that is a letter with Shift is the same key, and Shift counts;
    // for a sign that Shift makes (`?`) it does not.
    let letter = wanted.to_unicode().is_some_and(char::is_alphabetic);
    let mut state = gdk::ModifierType::empty();
    state.set(gdk::ModifierType::CONTROL_MASK, mods.ctrl);
    state.set(gdk::ModifierType::ALT_MASK, mods.alt);
    state.set(gdk::ModifierType::META_MASK, mods.meta);
    state.set(gdk::ModifierType::SHIFT_MASK, mods.shift && letter);
    catalog::ALL.iter().map(|def| def.id).find(|id| {
        id.accels().iter().any(|accel| {
            catalog::delivery_of(accel) == Delivery::Typed
                && gtk::accelerator_parse(*accel)
                    .is_some_and(|(key, modifiers)| key.to_lower() == wanted && modifiers == state)
        })
    })
}
