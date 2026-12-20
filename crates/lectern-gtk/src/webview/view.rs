// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The secure view: the component that holds the `webkit6::WebView` and that the
//! rest of the app uses without knowing WebKit (TAR-100, part 3).
//!
//! It joins the pieces of `plans/TAR-083.md`, "The final table":
//!
//! | Layer | Where |
//! | --- | --- |
//! | ephemeral session, dead proxy (L5), downloads cancelled | [`layers::session`] |
//! | JavaScript markup off (L3), no automatic windows, developer tools only in Devel | [`layers::apply_settings`] |
//! | the isolated world: handler (L3b), guard (L7) and entry | [`layers::content_manager`] |
//! | the content filter, in a folder of its own, ready before the first load (L4) | [`layers::filter`] |
//! | the scheme, secure and CORS-enabled | [`super::scheme::register`] |
//! | the policy of navigation, `create`, the menu (L6) | [`decide`], [`Armed`] and `connect_policy` |
//! | the time limit and the fall of the web process (L9) | [`Health`] and [`ReaderView`] |
//!
//! **It does not start without a layer.** The filter is compiled before the
//! `WebView` exists. If it, or the handler, fails, there is no `WebView`, no
//! shell and no article: the reader shows a page that says so and answers
//! [`Output::Stopped`].
//!
//! **A link is opened once, by the view.** The click guard tells the app which
//! address a person clicked; the view opens it in the browser through
//! [`super::external`] and does not open it twice if the page says it twice.
//! The `Link` message still goes to whoever listens, but nobody else opens it.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gettextrs::gettext;
use lectern_core::reader::protocol::{Command, Dir, LinkTarget, Message};
use lectern_core::reader::settings::Background;
use lectern_core::reader::style::{PageAttrs, Theme};
use relm4::gtk::{gdk, glib};
use relm4::{adw, gtk, ComponentParts, ComponentSender, SimpleComponent};
use webkit6::prelude::*;
use webkit6::{
    ContextMenuAction, ContextMenuItem, NavigationPolicyDecision, PolicyDecisionType,
    ResponsePolicyDecision, WebView,
};

use super::bridge::{Link, PageLink, Transport, TurnLimits};
use super::external::{self, Opener};
use super::layers::{self, Failure, HANDLER, SHELL_URL, WORLD};
use super::scheme::{self, Resolver, Scheme};

/// How long the shell may take to say `ready` before the reader says it could
/// not start.
pub const LOAD_LIMIT: Duration = Duration::from_secs(3);

/// How long an article may take to answer its `open` with a first `relocate`
/// before the web process is ended and the shell is loaded again (layer L9). A
/// bomb holds the process for 40 seconds or more; with the limit the shell is
/// back in about a tenth of a second. It is flat and generous, because it is
/// against a page that hangs and must never stop an honest long article: a
/// paged article of 120,000 words was measured at 2.2 s on this machine, close
/// to the 3 s that the shell's own start asks. (The size of the page is not
/// known to the app before it opens, so the limit does not grow with it.)
pub const OPEN_LIMIT: Duration = Duration::from_secs(10);

/// A link that the page says twice in this time is opened once.
const ONE_OPENING: Duration = Duration::from_millis(500);

// --- The policy (layer L6) ---------------------------------------------------------

/// What is being decided, in the words of WebKit's three kinds of decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A frame goes to an address: a click, a `meta refresh`, a script, a form,
    /// a reload.
    Navigation,
    /// A window is asked for (a `target`, `window.open`).
    NewWindow,
    /// An answer arrived for a frame: `shown` is whether WebKit can show its
    /// type (a type that it cannot show is a download).
    Response { shown: bool },
}

/// What the policy is asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Navigation<'a> {
    pub kind: Kind,
    /// The address of the request.
    pub address: &'a str,
}

/// What the policy answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Nothing happens: the page stays where it is.
    Ignore,
}

/// The address of an article that the app has asked the page to open and that
/// the policy lets in, **once**. The page cannot reload itself, move to another
/// article, or loop on a `meta refresh`: a second visit to the same address, or
/// a first to any other, is not armed.
#[derive(Debug, Default)]
pub struct Armed(Option<String>);

impl Armed {
    /// The app is about to ask for `address`.
    pub fn arm(&mut self, address: &str) {
        self.0 = Some(address.to_owned());
    }

    /// Whether `address` was armed, and now it is not.
    fn take(&mut self, address: &str) -> bool {
        if self.0.as_deref() == Some(address) {
            self.0 = None;
            true
        } else {
            false
        }
    }
}

/// The decision of the table (layer L6). The shell and `about:blank` (which
/// foliate-js navigates all the time) are always allowed; an article is allowed
/// once, after the app armed it; everything else (an `https:` address, a
/// `javascript:` one, a `file:` one, another article, a new window) is ignored.
/// A click on an external link is not decided here: the guard tells the app,
/// which opens the browser once.
pub fn decide(navigation: Navigation<'_>, armed: &mut Armed) -> Decision {
    match navigation.kind {
        Kind::NewWindow | Kind::Response { shown: false } => Decision::Ignore,
        Kind::Response { shown: true } => Decision::Allow,
        Kind::Navigation => {
            if navigation.address == SHELL_URL
                || navigation.address == "about:blank"
                || armed.take(navigation.address)
            {
                Decision::Allow
            } else {
                Decision::Ignore
            }
        }
    }
}

/// Puts the policy, `create`, the menu of the view in place.
fn connect_policy(view: &WebView, armed: &Rc<RefCell<Armed>>) {
    let armed = Rc::clone(armed);
    view.connect_decide_policy(move |_, decision, kind| {
        let navigation = match kind {
            PolicyDecisionType::NavigationAction => {
                let address = decision
                    .downcast_ref::<NavigationPolicyDecision>()
                    .and_then(NavigationPolicyDecision::navigation_action)
                    .and_then(|action| action.request())
                    .and_then(|request| request.uri());
                address.map(|address| (Kind::Navigation, address.to_string()))
            }
            PolicyDecisionType::Response => {
                let shown = decision
                    .downcast_ref::<ResponsePolicyDecision>()
                    .is_some_and(ResponsePolicyDecision::is_mime_type_supported);
                Some((Kind::Response { shown }, String::new()))
            }
            PolicyDecisionType::NewWindowAction => Some((Kind::NewWindow, String::new())),
            // A kind that this version does not know.
            _ => None,
        };
        let verdict = navigation.map_or(Decision::Ignore, |(kind, address)| {
            decide(
                Navigation {
                    kind,
                    address: &address,
                },
                &mut armed.borrow_mut(),
            )
        });
        match verdict {
            Decision::Allow => decision.use_(),
            Decision::Ignore => decision.ignore(),
        }
        true
    });
    // No window, ever.
    view.connect_create(|_, _| None);
    // The reader's own menu: whatever WebKit made is thrown away, and Copy and
    // Select All are put back. The page's own menu comes by message.
    view.connect_context_menu(|_, menu, _| {
        own_menu(menu);
        false
    });
}

/// The menu of the reader: Copy and Select All, and nothing that navigates,
/// opens a window or downloads.
fn own_menu(menu: &webkit6::ContextMenu) {
    menu.remove_all();
    menu.append(&ContextMenuItem::from_stock_action(ContextMenuAction::Copy));
    menu.append(&ContextMenuItem::from_stock_action(
        ContextMenuAction::SelectAll,
    ));
}

// --- The fall of the web process (layer L9) ------------------------------------------

/// What to do when the web process is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    /// Load the shell again and open the article again.
    Reload,
    /// It fell again, before an article opened: no loop, say so.
    GiveUp,
}

/// How often it has fallen since an article last opened.
#[derive(Debug, Default)]
pub struct Health {
    falls: u8,
}

impl Health {
    /// The process fell.
    pub fn fell(&mut self) -> Recovery {
        self.falls = self.falls.saturating_add(1);
        if self.falls == 1 {
            Recovery::Reload
        } else {
            Recovery::GiveUp
        }
    }

    /// An article opened: the count starts again.
    pub fn opened(&mut self) {
        self.falls = 0;
    }
}

/// A link that is opened at most once in [`ONE_OPENING`].
#[derive(Debug, Default)]
struct Once(Vec<(String, Instant)>);

impl Once {
    /// Whether `address`, said at `now`, is to be opened.
    fn first(&mut self, address: &str, now: Instant) -> bool {
        self.0
            .retain(|(_, at)| now.duration_since(*at) < ONE_OPENING);
        if self.0.iter().any(|(last, _)| last == address) {
            return false;
        }
        self.0.push((address.to_owned(), now));
        true
    }
}

// --- The component -----------------------------------------------------------------

/// What it takes to start the view.
pub struct Init {
    /// Who answers for `lectern://`: the core's door in the app.
    pub resolver: Arc<dyn Resolver>,
    /// The folder of this instance's content filter. It is the instance's
    /// alone: never shared with another window or process.
    pub filter_folder: PathBuf,
    /// Who opens a link in the browser. `None` is the system's.
    pub opener: Option<Rc<dyn Opener>>,
    /// The colour behind the page, so that nothing white shows while it loads
    /// in the dark. `None` is the colour of the window.
    pub background: Option<gdk::RGBA>,
    /// `config::PROFILE`: the developer tools are on only for `Devel`.
    pub profile: &'static str,
    /// [`LOAD_LIMIT`], or what a test asks.
    pub load_limit: Duration,
    /// [`OPEN_LIMIT`], or what a test asks.
    pub open_limit: Duration,
    /// What one turn of the loop reads of what the page says.
    pub turn_limits: TurnLimits,
    /// The source of the guard, when a test changes it.
    #[cfg(test)]
    pub guard: Option<String>,
}

impl Init {
    pub fn new(resolver: Arc<dyn Resolver>, filter_folder: PathBuf) -> Self {
        Self {
            resolver,
            filter_folder,
            opener: None,
            background: None,
            profile: crate::config::PROFILE,
            load_limit: LOAD_LIMIT,
            open_limit: OPEN_LIMIT,
            turn_limits: TurnLimits::default(),
            #[cfg(test)]
            guard: None,
        }
    }
}

/// What the view is told.
#[derive(Debug)]
pub enum Input {
    /// A command for the page. An `open` also arms the address and puts the
    /// keyboard in the view.
    Send(Command),
    /// The keyboard goes to the page.
    Focus,
    /// F12 in the Devel build.
    Inspect,
    /// "Try Again" of the page that says that the reader stopped.
    Retry,
    /// The colour behind the page.
    Background(gdk::RGBA),
    /// The reading layout is paged: the wheel is for the pages.
    Paged(bool),
    /// The filter is done and the view is built, or it is not.
    Started,
    /// Some messages of the page came in: one turn of the loop reads them.
    Turn,
    /// The shell that was loaded in this round did not say `ready` in time.
    NotReady(u64),
    /// The web process is gone, or the shell did not load.
    Fell,
    /// The article that was asked for in this round did not answer in time.
    TimedOut(u64),
}

/// Why the reader stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// A layer could not be built: nothing was loaded.
    Layer(Failure),
    /// The web process fell twice.
    Fell,
    /// The page did not start: an essential part of it said so, or it did not
    /// say `ready` in time.
    Start,
    /// The page said more than the interface can read, turn after turn.
    Flood,
}

/// What the view says.
#[derive(Debug)]
pub enum Output {
    /// A valid message of the page.
    Message(Message),
    /// The reader stopped: it shows its page and no article is open.
    Stopped(Stop),
    /// A wheel of the mouse with Ctrl held, which the view took for itself: the
    /// size of the type is the screen's. (In the paged layouts the wheel without
    /// Ctrl is the page's, as the command `wheel`.)
    Wheel { dy: f64, ctrl: bool },
    /// The pinch, as a scale from the start of the gesture.
    Pinch(f64),
}

/// What exists only when every layer is in place.
struct Live {
    view: WebView,
    /// Held for its `Drop`: it stops the requests in flight.
    _scheme: Scheme,
    /// The view's own session, kept for as long as the view.
    _session: webkit6::NetworkSession,
    /// The fonts of the system in the settings, until the view goes.
    _fonts: Option<layers::FontWatch>,
}

enum Phase {
    /// The filter is being compiled.
    Starting,
    Live(Live),
    Failed(Failure),
}

/// Sends a text to the page in the isolated world of the app.
#[derive(Default)]
struct Isolated {
    view: RefCell<Option<glib::WeakRef<WebView>>>,
}

impl Transport for Isolated {
    fn run(&self, script: &str) {
        let view = self.view.borrow().as_ref().and_then(glib::WeakRef::upgrade);
        if let Some(view) = view {
            view.evaluate_javascript(
                script,
                Some(WORLD),
                None,
                gtk::gio::Cancellable::NONE,
                |_| {},
            );
        }
    }
}

/// What a screen holds to talk to the page and to put the view on screen. It
/// is what the state of the reader keeps (`reader/state.rs`): it names no
/// WebKit type.
#[derive(Clone)]
pub struct ViewHandle {
    sender: relm4::Sender<Input>,
    link: Link,
    widget: gtk::Widget,
    /// The `open`s that were asked for and that the view has not taken yet. While
    /// there is one, the page's messages of the visit that is ending are not told
    /// to whoever listens: the app is already on the next article.
    pending: Rc<Cell<u32>>,
}

impl std::fmt::Debug for ViewHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ViewHandle")
    }
}

impl ViewHandle {
    /// A handle that is not connected to a view: for the tests of whoever keeps one.
    #[cfg(test)]
    pub fn detached() -> Self {
        let (sender, receiver) = relm4::channel::<Input>();
        // Nobody reads: what is sent is kept until the handle is dropped.
        std::mem::forget(receiver);
        Self {
            sender,
            link: Link::new(Rc::new(Isolated::default())),
            widget: gtk::Box::new(gtk::Orientation::Vertical, 0).upcast(),
            pending: Rc::default(),
        }
    }

    /// The widget to put in the column.
    pub fn widget(&self) -> &gtk::Widget {
        &self.widget
    }

    /// Asks the page to open the article at `address` (`lectern://reader/article/<id>`).
    pub fn open(&self, address: &str, language: Option<String>, dir: Dir, place: Option<f64>) {
        self.pending.set(self.pending.get() + 1);
        self.send(Command::Open {
            visit: 0,
            address: address.to_owned(),
            language,
            dir,
            place,
        });
    }

    /// Whether `message` is of the article that was asked for last: no `open` is
    /// waiting to be sent, and the visit that the message carries is the visit
    /// of the last `open`. What the old article says in the turn in which the
    /// app went to another is not the new one's, and its place must not be saved
    /// there.
    pub fn is_current(&self, message: &Message) -> bool {
        self.pending.get() == 0
            && message
                .visit()
                .is_none_or(|visit| visit == self.link.visit())
    }

    /// The visit of the last `open`: what the page of that article says carries it.
    #[cfg(test)]
    pub fn visit(&self) -> u64 {
        self.link.visit()
    }

    /// The keyboard goes to the page.
    pub fn focus(&self) {
        let _ = self.sender.send(Input::Focus);
    }

    /// The reading layout is paged: the wheel turns the pages.
    pub fn set_paged(&self, paged: bool) {
        let _ = self.sender.send(Input::Paged(paged));
    }

    /// F12: the developer tools, in the Devel build only.
    pub fn inspect(&self) {
        let _ = self.sender.send(Input::Inspect);
    }
}

impl PageLink for ViewHandle {
    fn send(&self, command: Command) {
        let _ = self.sender.send(Input::Send(command));
    }

    fn subscribe(&self, listener: Box<dyn Fn(&Message)>) {
        let pending = Rc::clone(&self.pending);
        self.link.subscribe(Box::new(move |message| {
            // What the old article says in the turn in which the app went to
            // another is not the new article's: the app would save its place there.
            if pending.get() > 0 && message.visit().is_some() {
                return;
            }
            listener(message);
        }));
    }
}

const PAGE_VIEW: &str = "view";
const PAGE_STOPPED: &str = "stopped";
const PAGE_STARTING: &str = "starting";

/// The CSS class of the widget of the view, for the window to find it.
pub const CSS_CLASS: &str = "reader-view";

/// The component.
pub struct ReaderView {
    stack: gtk::Stack,
    stopped: adw::StatusPage,
    phase: Rc<RefCell<Phase>>,
    link: Link,
    armed: Rc<RefCell<Armed>>,
    opener: Rc<dyn Opener>,
    once: Once,
    health: Health,
    /// The `open` that the page was last asked for: to ask again after a fall.
    current: Option<Command>,
    /// The `style` that the page was last given: it comes first after a fall.
    style: Option<Command>,
    /// Which round of the time limit is running; a new one ends the old one.
    round: u64,
    /// The same for the `ready` of a shell that was just loaded.
    ready_round: u64,
    /// What the reader is stopped for, while it is.
    stop: Option<Stop>,
    /// What the page said since the last turn of the loop.
    inbox: Rc<RefCell<Vec<String>>>,
    /// What a turn reads (the tests make it small).
    turn_limits: TurnLimits,
    paged: Rc<Cell<bool>>,
    profile: &'static str,
    load_limit: Duration,
    open_limit: Duration,
    handle: ViewHandle,
    pending: Rc<Cell<u32>>,
    /// An `open` was taken and the page has not said that it opened.
    waiting_for_open: bool,
}

impl ReaderView {
    /// What a screen holds to use the view.
    pub fn handle(&self) -> ViewHandle {
        self.handle.clone()
    }

    fn with_view<T>(&self, then: impl FnOnce(&WebView) -> T) -> Option<T> {
        match &*self.phase.borrow() {
            Phase::Live(live) => Some(then(&live.view)),
            _ => None,
        }
    }

    /// The `WebView`, when every layer is in place. For the tests.
    #[cfg(test)]
    pub fn web_view(&self) -> Option<WebView> {
        self.with_view(Clone::clone)
    }

    /// The reader shows its page of "stopped".
    fn is_stopped(&self) -> bool {
        self.stack.visible_child_name().as_deref() == Some(PAGE_STOPPED)
    }

    /// Begins a round of the time limit for the article that was just asked for.
    fn start_round(&mut self, sender: &ComponentSender<Self>) {
        self.round += 1;
        let round = self.round;
        let sender = sender.clone();
        glib::timeout_add_local_once(self.open_limit, move || {
            let _ = sender.input_sender().send(Input::TimedOut(round));
        });
    }

    /// The article opened, or there is none to wait for: the round is over.
    fn end_round(&mut self) {
        self.waiting_for_open = false;
        self.round += 1;
    }

    fn say_stopped(&mut self, stop: Stop, sender: &ComponentSender<Self>) {
        self.end_round();
        match stop {
            Stop::Layer(_) => {
                self.stopped.set_title(&gettext("The Reader Did Not Start"));
                self.stopped.set_description(Some(&gettext(
                    "A protection that keeps articles from reaching the internet could not be set up, so no article was opened.",
                )));
            }
            Stop::Fell => {
                self.stopped.set_title(&gettext("The Reader Stopped"));
                self.stopped.set_description(Some(&gettext(
                    "The page that shows the article stopped working again, so it was not shown.",
                )));
            }
            Stop::Start => {
                self.stopped
                    .set_title(&gettext("The Reader Could Not Start"));
                self.stopped.set_description(Some(&gettext(
                    "A part of the page that shows articles did not load. Try again, and if it goes on, restart the app.",
                )));
            }
            Stop::Flood => {
                self.stopped.set_title(&gettext("The Reader Stopped"));
                self.stopped.set_description(Some(&gettext(
                    "The page that shows the article sent too many messages, so it was ended.",
                )));
            }
        }
        self.stop = Some(stop);
        self.ready_round += 1;
        self.stack.set_visible_child_name(PAGE_STOPPED);
        let _ = sender.output(Output::Stopped(stop));
    }

    /// Loads the shell again and asks again for the article that was open.
    fn reload_shell(&mut self, sender: &ComponentSender<Self>) {
        self.link.reset();
        self.start_ready_round(sender);
        if let Some(style) = self.style.clone() {
            self.link.send(style);
        }
        if let Some(open) = self.current.clone() {
            if let Command::Open { address, .. } = &open {
                self.armed.borrow_mut().arm(address);
            }
            self.link.send(open);
            self.start_round(sender);
        }
        self.with_view(|view| view.load_uri(SHELL_URL));
    }

    fn started(&mut self, sender: &ComponentSender<Self>) {
        let failure = match &*self.phase.borrow() {
            Phase::Failed(failure) => Some(*failure),
            _ => None,
        };
        if let Some(failure) = failure {
            tracing::error!(%failure, "the reader did not start");
            self.say_stopped(Stop::Layer(failure), sender);
        } else if let Some(view) = self.with_view(Clone::clone) {
            self.stack.add_named(&view, Some(PAGE_VIEW));
            self.stack.set_visible_child_name(PAGE_VIEW);
            self.start_ready_round(sender);
        }
    }

    /// One turn of the loop: what the page said since the last one.
    fn turn(&mut self, sender: &ComponentSender<Self>) {
        let (guarded, texts): (Vec<String>, Vec<String>) =
            std::mem::take(&mut *self.inbox.borrow_mut())
                .into_iter()
                .partition(|text| text.starts_with(layers::GUARD_PREFIX));
        // What the click guard says is an address and nothing else: it goes to
        // the browser, once, if it is the web or mail.
        for text in guarded.iter().take(GUARD_PER_TURN) {
            let href = &text[layers::GUARD_PREFIX.len()..];
            if href.len() <= MAX_GUARD_HREF
                && external::allowed(href)
                && self.once.first(href, Instant::now())
            {
                self.opener.open(href);
            }
        }
        if texts.is_empty() {
            return;
        }
        let turn = self.link.take_turn(&texts, self.turn_limits);
        for message in turn.heard {
            self.heard(message, sender);
        }
        if turn.flood && !self.is_stopped() {
            tracing::error!("the page does not stop talking: its process is ended");
            self.say_stopped(Stop::Flood, sender);
            self.with_view(WebViewExt::terminate_web_process);
        }
    }

    fn heard(&mut self, message: Message, sender: &ComponentSender<Self>) {
        match &message {
            Message::Ready => {
                self.ready_round += 1;
            }
            Message::Relocate { place, moved, .. } => {
                if *moved {
                    // A person read on: the article is not the one that falls in
                    // a loop, and if the process falls the place is where they are.
                    self.health.opened();
                    if let Some(Command::Open { place: last, .. }) = &mut self.current {
                        *last = Some(*place);
                    }
                }
                self.end_round();
            }
            Message::Link {
                target: LinkTarget::External { href },
                ..
            } if external::allowed(href) && self.once.first(href, Instant::now()) => {
                self.opener.open(href);
            }
            _ => {}
        }
        let _ = sender.output(Output::Message(message));
    }

    /// Begins the wait for the `ready` of the shell that was just loaded.
    fn start_ready_round(&mut self, sender: &ComponentSender<Self>) {
        self.ready_round += 1;
        let round = self.ready_round;
        let sender = sender.clone();
        glib::timeout_add_local_once(self.load_limit, move || {
            let _ = sender.input_sender().send(Input::NotReady(round));
        });
    }

    fn command(&mut self, command: Command, sender: &ComponentSender<Self>) {
        let stopped = matches!(&*self.phase.borrow(), Phase::Failed(_)) || self.is_stopped();
        if let Command::Style { attrs, .. } = &command {
            // The view is the colour of the page before the page paints.
            self.style = Some(command.clone());
            let color = page_background(attrs);
            self.with_view(|view| view.set_background_color(&color));
        }
        let open = matches!(command, Command::Open { .. });
        if let Command::Open { address, .. } = &command {
            // A person who goes to another article is past the one that fell:
            // what leads to "stopped" is the same article falling in a row.
            let same = matches!(&self.current, Some(Command::Open { address: before, .. }) if before == address);
            if same && !stopped && self.waiting_for_open {
                // The same article twice (a double click): the first is on its way.
                self.pending.set(self.pending.get().saturating_sub(1));
                return;
            }
            if !same {
                self.health.opened();
            }
            self.current = Some(command.clone());
            if stopped && !same {
                // Another article after "stopped" is what "Try Again" is, with
                // this article: the person does not have to ask twice.
                let _ = sender.input_sender().send(Input::Retry);
            }
            if !stopped {
                self.armed.borrow_mut().arm(address);
                self.start_round(sender);
                // The keyboard stays where the person has it: in the list, going
                // down it, or in the page already. The column gives it to the
                // page when the person goes into the article (`focus`).
            }
        }
        if !stopped {
            self.link.send(command);
        }
        if open {
            self.pending.set(self.pending.get().saturating_sub(1));
            self.waiting_for_open = !stopped;
        }
    }

    fn fell(&mut self, sender: &ComponentSender<Self>) {
        let live = matches!(&*self.phase.borrow(), Phase::Live(_));
        if live && !self.is_stopped() {
            match self.health.fell() {
                Recovery::Reload => self.reload_shell(sender),
                Recovery::GiveUp => self.say_stopped(Stop::Fell, sender),
            }
        }
    }
}

/// What `build` needs, taken from the init.
struct BuildInit {
    resolver: Arc<dyn Resolver>,
    background: gdk::RGBA,
    profile: &'static str,
    armed: Rc<RefCell<Armed>>,
    paged: Rc<Cell<bool>>,
    inbox: Rc<RefCell<Vec<String>>>,
    #[cfg(test)]
    guard: Option<String>,
}

/// The wheel and the pinch of the view.
fn connect_gestures(view: &WebView, sender: &ComponentSender<ReaderView>, paged: &Rc<Cell<bool>>) {
    // The wheel is read here and taken when it is for the pages or for the size
    // of the type; the touch is left to the page. In the paged layouts the page
    // is told (`wheel`), in CSS pixels of the view, so that a table under the
    // pointer scrolls first; with Ctrl it is the size of the type, the screen's.
    let pointer = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
    let motion = gtk::EventControllerMotion::new();
    motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    let at = Rc::clone(&pointer);
    motion.connect_motion(move |_, x, y| at.set((x, y)));
    view.add_controller(motion);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (to_view, paged, at) = (sender.clone(), Rc::clone(paged), Rc::clone(&pointer));
    let zoomed = view.downgrade();
    scroll.connect_scroll(move |controller, dx, dy| {
        let ctrl = controller
            .current_event_state()
            .contains(gdk::ModifierType::CONTROL_MASK);
        if ctrl {
            let _ = to_view.output(Output::Wheel { dy, ctrl });
            glib::Propagation::Stop
        } else if paged.get() {
            let zoom = zoomed.upgrade().map_or(1.0, |view| view.zoom_level());
            let (x, y) = at.get();
            let _ = to_view.input_sender().send(Input::Send(wheel_command(
                (x, y),
                (dx, dy),
                controller.unit(),
                zoom,
            )));
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    view.add_controller(scroll);
    // The pinch zooms a WebKit page by default; this one takes the gesture.
    let pinch = gtk::GestureZoom::new();
    pinch.set_propagation_phase(gtk::PropagationPhase::Capture);
    pinch.connect_begin(|gesture, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
    });
    let to_view = sender.clone();
    pinch.connect_scale_changed(move |_, scale| {
        let _ = to_view.output(Output::Pinch(scale));
    });
    view.add_controller(pinch);
}

/// The view, with the filter in its manager, and the signals that tell the
/// component things. The shell is loaded last.
fn build(
    init: &BuildInit,
    sender: &ComponentSender<ReaderView>,
    filter: &webkit6::UserContentFilter,
    transport: &Isolated,
) -> Result<Live, Failure> {
    #[cfg(test)]
    let manager = layers::content_manager_with(init.guard.as_deref().unwrap_or(layers::GUARD))?;
    #[cfg(not(test))]
    let manager = layers::content_manager()?;
    manager.add_filter(filter);
    let session = layers::session();
    let context = webkit6::WebContext::new();
    let scheme = scheme::register(&context, Arc::clone(&init.resolver));
    let view = WebView::builder()
        .web_context(&context)
        .network_session(&session)
        .user_content_manager(&manager)
        .build();
    let fonts = WebViewExt::settings(&view).map(|settings| {
        layers::apply_settings(&settings, init.profile);
        layers::FontWatch::new(&settings, &adw::StyleManager::default())
    });
    // WebKit puts a text view inside the view that takes the keyboard, and from
    // there no key reaches the page and no Tab leaves: the view alone is a stop.
    let mut child = view.first_child();
    while let Some(widget) = child {
        widget.set_focusable(false);
        widget.set_can_focus(false);
        child = widget.next_sibling();
    }
    view.set_background_color(&init.background);
    view.set_hexpand(true);
    view.set_vexpand(true);
    view.update_property(&[gtk::accessible::Property::Label(&gettext("Article"))]);
    // The zoom is the app's, never the page's.
    view.set_zoom_level(1.0);
    view.connect_zoom_level_notify(|view| {
        if (view.zoom_level() - 1.0).abs() > f64::EPSILON {
            view.set_zoom_level(1.0);
        }
    });
    connect_policy(&view, &init.armed);

    let to_view = sender.clone();
    let inbox = Rc::clone(&init.inbox);
    manager.connect_script_message_received(Some(HANDLER), move |_, value| {
        let text = if value.is_string() {
            Some(value.to_str().to_string())
        } else {
            value.to_json(0).map(|json| json.to_string())
        };
        if let Some(text) = text {
            // The first of a burst asks for a turn; the rest wait in the inbox.
            let first = {
                let mut inbox = inbox.borrow_mut();
                inbox.push(text);
                inbox.len() == 1
            };
            if first {
                let to_turn = to_view.clone();
                glib::idle_add_local_once(move || {
                    let _ = to_turn.input_sender().send(Input::Turn);
                });
            }
        }
    });
    let to_view = sender.clone();
    view.connect_web_process_terminated(move |_, _| {
        let _ = to_view.input_sender().send(Input::Fell);
    });
    let to_view = sender.clone();
    view.connect_load_failed(move |_, _, address, _| {
        if address == SHELL_URL {
            let _ = to_view.input_sender().send(Input::Fell);
        }
        false
    });

    connect_gestures(&view, sender, &init.paged);

    *transport.view.borrow_mut() = Some(view.downgrade());
    view.load_uri(SHELL_URL);
    Ok(Live {
        view,
        _scheme: scheme,
        _session: session,
        _fonts: fonts,
    })
}

/// How many pixels a notch of a mouse wheel is: what WebKit's own scroll takes.
const PIXELS_PER_NOTCH: f64 = 53.0;

/// The `wheel` command for a turn of the wheel at `at` (in the view's own
/// pixels), with `delta` as GTK gives it (`unit` says whether it is notches or
/// pixels), in the CSS pixels of a view whose zoom is `zoom`.
pub fn wheel_command(
    at: (f64, f64),
    delta: (f64, f64),
    unit: gdk::ScrollUnit,
    zoom: f64,
) -> Command {
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let wheel = unit == gdk::ScrollUnit::Wheel;
    let step = if wheel { PIXELS_PER_NOTCH } else { 1.0 };
    // A whole notch of a mouse wheel turns a page; the fractions of a wheel of
    // high resolution go as pixels, to add up, so that no page turns for each.
    let notch = wheel && (delta.0.abs() >= 1.0 || delta.1.abs() >= 1.0);
    Command::Wheel {
        notch,
        x: at.0 / zoom,
        y: at.1 / zoom,
        dx: delta.0 * step / zoom,
        dy: delta.1 * step / zoom,
    }
}

/// How many addresses of the guard a turn takes in, and how long one is.
const GUARD_PER_TURN: usize = 8;
const MAX_GUARD_HREF: usize = 4096;

/// The colour behind the page for the style that is about to be seen: the
/// background of the table of `design/spec/reader.md` ("Colors"), so that the
/// view is the colour of the page before the page has painted.
pub fn page_background(attrs: &PageAttrs) -> gdk::RGBA {
    let hex = match (attrs.background, attrs.theme) {
        (Background::Light, _) | (Background::System, Theme::Light) => "#ffffff",
        (Background::Sepia, _) => "#f5edda",
        (Background::Dark, _) | (Background::System, Theme::Dark) => "#1d1d20",
        (Background::Black, _) => "#000000",
    };
    gdk::RGBA::parse(hex).unwrap_or(gdk::RGBA::WHITE)
}

/// The colour of the window, in the light and in the dark (libadwaita's own).
fn window_background() -> gdk::RGBA {
    let dark = adw::StyleManager::default().is_dark();
    gdk::RGBA::parse(if dark { "#242424" } else { "#fafafa" }).unwrap_or(gdk::RGBA::WHITE)
}

impl SimpleComponent for ReaderView {
    type Init = Init;
    type Input = Input;
    type Output = Output;
    type Root = gtk::Stack;
    type Widgets = ();

    fn init_root() -> Self::Root {
        let stack = gtk::Stack::new();
        stack.set_hexpand(true);
        stack.set_vexpand(true);
        stack.add_css_class(CSS_CLASS);
        stack
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let background = init.background.unwrap_or_else(window_background);
        root.add_named(
            &gtk::Box::new(gtk::Orientation::Vertical, 0),
            Some(PAGE_STARTING),
        );
        let stopped = adw::StatusPage::builder()
            .icon_name("dialog-warning-symbolic")
            .vexpand(true)
            .build();
        let retry = gtk::Button::builder()
            .label(gettext("Try Again"))
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let to_view = sender.clone();
        retry.connect_clicked(move |_| {
            let _ = to_view.input_sender().send(Input::Retry);
        });
        stopped.set_child(Some(&retry));
        root.add_named(&stopped, Some(PAGE_STOPPED));
        root.set_visible_child_name(PAGE_STARTING);

        let transport = Rc::new(Isolated::default());
        let link = Link::new(Rc::clone(&transport) as Rc<dyn Transport>);
        let phase = Rc::new(RefCell::new(Phase::Starting));
        let armed = Rc::new(RefCell::new(Armed::default()));
        let paged = Rc::new(Cell::new(false));
        let inbox = Rc::new(RefCell::new(Vec::new()));
        let opener: Rc<dyn Opener> = init
            .opener
            .unwrap_or_else(|| Rc::new(external::System::new(&root)));
        let pending = Rc::new(Cell::new(0));
        let handle = ViewHandle {
            pending: Rc::clone(&pending),
            sender: sender.input_sender().clone(),
            link: link.clone(),
            widget: root.clone().upcast(),
        };

        // The filter first, and only then the view: nothing is loaded without it.
        let build_init = BuildInit {
            resolver: init.resolver,
            background,
            profile: init.profile,
            armed: Rc::clone(&armed),
            paged: Rc::clone(&paged),
            inbox: Rc::clone(&inbox),
            #[cfg(test)]
            guard: init.guard,
        };
        let (starting, folder, to_view) = (Rc::clone(&phase), init.filter_folder, sender.clone());
        glib::spawn_future_local(async move {
            let outcome = match layers::filter(&folder).await {
                Ok(filter) => build(&build_init, &to_view, &filter, &transport),
                Err(failure) => Err(failure),
            };
            *starting.borrow_mut() = match outcome {
                Ok(live) => Phase::Live(live),
                Err(failure) => Phase::Failed(failure),
            };
            let _ = to_view.input_sender().send(Input::Started);
        });

        let model = Self {
            stack: root,
            stopped,
            phase,
            link,
            armed,
            opener,
            once: Once::default(),
            health: Health::default(),
            current: None,
            style: None,
            round: 0,
            ready_round: 0,
            stop: None,
            inbox,
            turn_limits: init.turn_limits,
            paged,
            profile: init.profile,
            load_limit: init.load_limit,
            open_limit: init.open_limit,
            handle,
            pending,
            waiting_for_open: false,
        };
        ComponentParts { model, widgets: () }
    }

    fn update(&mut self, input: Self::Input, sender: ComponentSender<Self>) {
        match input {
            Input::Started => self.started(&sender),
            Input::Send(command) => self.command(command, &sender),
            Input::Focus => {
                self.with_view(gtk::prelude::WidgetExt::grab_focus);
            }
            Input::Inspect => {
                if layers::developer_tools(self.profile) {
                    self.with_view(|view| {
                        if let Some(inspector) = view.inspector() {
                            inspector.show();
                        }
                    });
                }
            }
            Input::Paged(paged) => self.paged.set(paged),
            Input::Background(color) => {
                self.with_view(|view| view.set_background_color(&color));
            }
            Input::Retry => {
                if matches!(&*self.phase.borrow(), Phase::Live(_)) && self.is_stopped() {
                    let stop = self.stop.take();
                    self.health.opened();
                    self.stack.set_visible_child_name(PAGE_VIEW);
                    if stop == Some(Stop::Start) {
                        // A new process, whose end is the fall that loads the shell.
                        self.with_view(WebViewExt::terminate_web_process);
                    } else {
                        self.reload_shell(&sender);
                    }
                }
            }
            Input::Turn => self.turn(&sender),
            Input::NotReady(round) => {
                if round == self.ready_round && !self.is_stopped() {
                    tracing::error!("the shell did not say ready in time");
                    self.say_stopped(Stop::Start, &sender);
                }
            }
            Input::Fell => self.fell(&sender),
            Input::TimedOut(round) => {
                if round == self.round {
                    // The process is ended; the signal of its end is the fall.
                    self.with_view(WebViewExt::terminate_web_process);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::testing::display::{settle, start_application, wait_until};
    use crate::testing::ComponentTester;
    use crate::webview::testing::{bytes, eval, eventually, runtime, Scripted};
    use lectern_core::reader::protocol::Goto;
    use relm4::gtk;

    const ARTICLE: &str = "lectern://reader/article/1";
    const OTHER: &str = "lectern://reader/article/2";

    // --- The decision of the policy -------------------------------------------------

    fn nav(kind: Kind, address: &str) -> Navigation<'_> {
        Navigation { kind, address }
    }

    #[test]
    fn the_policy_lets_in_the_shell_blank_and_the_armed_article_once_and_nothing_else() {
        let mut armed = Armed::default();
        let navigate =
            |armed: &mut Armed, address: &str| decide(nav(Kind::Navigation, address), armed);
        for always in [SHELL_URL, "about:blank"] {
            assert_eq!(navigate(&mut armed, always), Decision::Allow, "{always}");
            assert_eq!(
                navigate(&mut armed, always),
                Decision::Allow,
                "{always} again"
            );
        }
        // An article that nobody armed does not move the page.
        assert_eq!(navigate(&mut armed, ARTICLE), Decision::Ignore);
        armed.arm(ARTICLE);
        assert_eq!(
            navigate(&mut armed, OTHER),
            Decision::Ignore,
            "another article"
        );
        assert_eq!(
            navigate(&mut armed, ARTICLE),
            Decision::Allow,
            "the armed one"
        );
        assert_eq!(
            navigate(&mut armed, ARTICLE),
            Decision::Ignore,
            "only once: no reload, no loop"
        );
        for refused in [
            "https://example.org/",
            "http://127.0.0.1:1/",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<p>x</p>",
            "blob:lectern://reader/uuid",
            "about:srcdoc",
            "lectern://reader/index.html#x",
            "lectern://image/aa",
            "mailto:somebody@example.org",
            "",
        ] {
            assert_eq!(navigate(&mut armed, refused), Decision::Ignore, "{refused}");
        }
    }

    #[test]
    fn a_new_window_is_never_allowed_and_a_type_that_cannot_be_shown_is_not_a_download() {
        let mut armed = Armed::default();
        armed.arm(ARTICLE);
        for address in [
            ARTICLE,
            SHELL_URL,
            "https://example.org/",
            "javascript:1",
            "file:///x",
        ] {
            assert_eq!(
                decide(nav(Kind::NewWindow, address), &mut armed),
                Decision::Ignore,
                "{address}"
            );
        }
        assert_eq!(
            decide(nav(Kind::Response { shown: false }, ARTICLE), &mut armed),
            Decision::Ignore
        );
        assert_eq!(
            decide(nav(Kind::Response { shown: true }, ARTICLE), &mut armed),
            Decision::Allow
        );
        // A new window did not use up the arming.
        assert_eq!(
            decide(nav(Kind::Navigation, ARTICLE), &mut armed),
            Decision::Allow
        );
    }

    #[test]
    fn the_second_fall_is_the_last_until_an_article_opens_or_the_person_tries_again() {
        let mut health = Health::default();
        assert_eq!(health.fell(), Recovery::Reload);
        assert_eq!(health.fell(), Recovery::GiveUp);
        assert_eq!(health.fell(), Recovery::GiveUp);
        health.opened();
        assert_eq!(health.fell(), Recovery::Reload);
        health.opened();
        assert_eq!(
            health.fell(),
            Recovery::Reload,
            "an article opened between the two"
        );
    }

    #[test]
    fn a_link_said_twice_at_once_is_opened_once() {
        let mut once = Once::default();
        let start = Instant::now();
        assert!(once.first("https://example.org/", start));
        assert!(!once.first("https://example.org/", start + Duration::from_millis(100)));
        assert!(once.first("https://example.com/", start + Duration::from_millis(100)));
        assert!(
            !once.first("https://example.org/", start + Duration::from_millis(100)),
            "still the same click"
        );
        assert!(
            once.first("https://example.org/", start + Duration::from_secs(2)),
            "a second click, later"
        );
    }

    #[test]
    fn the_wheel_goes_to_the_page_in_the_css_pixels_of_the_view() {
        let wheel = |at, delta, unit, zoom| wheel_command(at, delta, unit, zoom);
        assert_eq!(
            wheel((100.0, 40.0), (0.0, 1.0), gdk::ScrollUnit::Wheel, 1.0),
            Command::Wheel {
                x: 100.0,
                y: 40.0,
                dx: 0.0,
                dy: 53.0,
                notch: true
            }
        );
        assert_eq!(
            wheel((100.0, 40.0), (2.0, -3.0), gdk::ScrollUnit::Surface, 1.0),
            Command::Wheel {
                x: 100.0,
                y: 40.0,
                dx: 2.0,
                dy: -3.0,
                notch: false
            }
        );
        // The zoom of the view is in the sum: at 2, a pixel of the view is half a CSS pixel.
        assert_eq!(
            wheel((100.0, 40.0), (0.0, 1.0), gdk::ScrollUnit::Wheel, 2.0),
            Command::Wheel {
                x: 50.0,
                y: 20.0,
                dx: 0.0,
                dy: 26.5,
                notch: true
            }
        );
        // A zoom that makes no sense is not a division by it.
        assert_eq!(
            wheel((1.0, 1.0), (0.0, 1.0), gdk::ScrollUnit::Surface, 0.0),
            Command::Wheel {
                x: 1.0,
                y: 1.0,
                dx: 0.0,
                dy: 1.0,
                notch: false
            }
        );
        // A fraction of a notch is pixels, not a notch.
        assert_eq!(
            wheel((0.0, 0.0), (0.0, 0.25), gdk::ScrollUnit::Wheel, 1.0),
            Command::Wheel {
                x: 0.0,
                y: 0.0,
                dx: 0.0,
                dy: 13.25,
                notch: false
            }
        );
        assert!(
            wheel((f64::NAN, 0.0), (0.0, 1.0), gdk::ScrollUnit::Surface, 1.0)
                .encode()
                .is_err(),
            "the protocol refuses what is not a number"
        );
    }

    #[gtk::test]
    fn the_generic_families_get_the_fonts_of_the_system_and_follow_a_change_of_one() {
        assert_eq!(
            layers::family_of("Adwaita Mono 11").as_deref(),
            Some("Adwaita Mono")
        );
        assert_eq!(
            layers::family_of("Source Code Pro Bold 12.5").as_deref(),
            Some("Source Code Pro")
        );
        assert_eq!(layers::family_of("").as_deref(), None);
        let settings = webkit6::Settings::new();
        let (own_mono, own_sans) = (
            settings.monospace_font_family(),
            settings.sans_serif_font_family(),
        );
        // Two values.
        layers::apply_fonts(&settings, "Fira Mono 11", "Cantarell 12");
        assert_eq!(
            settings.monospace_font_family().as_deref(),
            Some("Fira Mono")
        );
        assert_eq!(
            settings.sans_serif_font_family().as_deref(),
            Some("Cantarell")
        );
        // The change of one leaves the other.
        layers::apply_fonts(&settings, "Source Code Pro 10", "Cantarell 12");
        assert_eq!(
            settings.monospace_font_family().as_deref(),
            Some("Source Code Pro")
        );
        assert_eq!(
            settings.sans_serif_font_family().as_deref(),
            Some("Cantarell")
        );
        // Without a family, what the view has stays.
        layers::apply_fonts(&settings, "", " 11");
        assert_eq!(
            settings.monospace_font_family().as_deref(),
            Some("Source Code Pro")
        );
        assert_eq!(
            settings.sans_serif_font_family().as_deref(),
            Some("Cantarell")
        );
        // A settings that nobody gave a family is WebKit's own.
        let untouched = webkit6::Settings::new();
        layers::apply_fonts(&untouched, "", "");
        assert_eq!(untouched.monospace_font_family(), own_mono);
        assert_eq!(untouched.sans_serif_font_family(), own_sans);
    }

    #[test]
    fn the_developer_tools_are_for_the_devel_profile_alone() {
        assert!(layers::developer_tools("Devel"));
        for profile in ["", "Release", "devel", "Devel "] {
            assert!(!layers::developer_tools(profile), "{profile:?}");
        }
    }

    // --- A view in a test -----------------------------------------------------------

    /// A shell that the page has: it answers `ready`, takes every command, keeps
    /// the last one and how many came in the page, opens each article in a
    /// frame of the sandbox that the real shell makes, and says `relocate` when
    /// the frame loads (unless it is the silent one).
    fn shell(answers: bool) -> String {
        format!(
            r"import {{ createWebkitTransport }} from './transport-webkit.js';
const transport = createWebkitTransport();
const root = document.documentElement;
let visit = 0;
const post = (message) => transport.send(JSON.stringify({{ v: 1, ...message }}));
transport.setReceiver(async (text) => {{
  const command = JSON.parse(text);
  root.dataset.got = text;
  root.dataset.count = String((Number(root.dataset.count) || 0) + 1);
  root.dataset.log = (root.dataset.log ? root.dataset.log + ',' : '') + command.type;
  if (command.type === 'open') {{
    visit = command.visit;
    document.querySelectorAll('iframe').forEach((frame) => frame.remove());
    const frame = document.createElement('iframe');
    frame.setAttribute('sandbox', 'allow-same-origin allow-scripts');
    frame.onload = () => {{
      root.dataset.loaded = command.address;
      if ({answers} && !command.address.endsWith('/bad')) post({{ type: 'relocate', visit, place: 0.25, seen: 0.5, end_in_view: false, columns: 1 }});
    }};
    frame.src = command.address;
    document.body.append(frame);
  }}
}});
post({{ type: 'ready' }});
"
        )
    }

    struct Opened(RefCell<Vec<String>>);

    impl Opener for Opened {
        fn open(&self, address: &str) {
            self.0.borrow_mut().push(address.to_owned());
        }
    }

    struct Rig {
        window: RefCell<Option<gtk::Window>>,
        tester: ComponentTester<ReaderView>,
        resolver: Arc<Scripted>,
        opened: Rc<Opened>,
        // Last: the runtime goes after the view that its answers feed.
        _runtime: relm4::tokio::runtime::Runtime,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            if let Some(window) = self.window.borrow_mut().take() {
                window.set_child(gtk::Widget::NONE);
                window.destroy();
            }
        }
    }

    impl Rig {
        /// A view on a folder of its own, with the shell of the test that
        /// answers (or not) every article.
        fn new(answers: bool, configure: impl FnOnce(&mut Init, &Scripted)) -> Self {
            start_application();
            let runtime = runtime();
            let resolver = Scripted::new(&runtime);
            resolver.serve(
                "lectern://reader/js/main.js",
                "text/javascript",
                bytes(&shell(answers)),
            );
            // The modules of the other tasks are not in the folder yet: a stub
            // each, so that the real shell finds all it needs and says `ready`.
            let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reader/js");
            for name in ["typography", "themes", "content"] {
                if !folder.join(format!("../css/{name}.css")).exists() {
                    resolver.serve(
                        &format!("lectern://reader/css/{name}.css"),
                        "text/css",
                        bytes(""),
                    );
                }
            }
            for name in ["position", "modes", "keys", "selection", "find", "links"] {
                if !folder.join(format!("{name}.js")).exists() {
                    resolver.serve(
                        &format!("lectern://reader/js/{name}.js"),
                        "text/javascript",
                        bytes("export function install() {}"),
                    );
                }
            }
            resolver.serve_with(
                ARTICLE,
                "text/html; charset=utf-8",
                bytes("<!doctype html><meta charset=utf-8><p id=text>Hello</p>"),
                &[],
            );
            let opened = Rc::new(Opened(RefCell::new(Vec::new())));
            let folder = crate::testing::folder().join(format!("filter-{}", next_folder()));
            let mut init = Init::new(Arc::clone(&resolver) as Arc<dyn Resolver>, folder);
            init.opener = Some(Rc::clone(&opened) as Rc<dyn Opener>);
            init.profile = "Devel";
            configure(&mut init, &resolver);
            let tester = ComponentTester::<ReaderView>::launch(init);
            Self {
                window: RefCell::new(None),
                tester,
                resolver,
                opened,
                _runtime: runtime,
            }
        }

        /// Puts the view in a window of 800 by 600 that is on screen, as the app
        /// does: what needs a size or a picture needs this.
        fn show(&self) {
            let window = gtk::Window::new();
            window.set_default_size(800, 600);
            window.set_child(Some(self.tester.widget()));
            window.present();
            wait_until("the window to be on screen", || window.is_mapped());
            *self.window.borrow_mut() = Some(window);
        }

        /// The view, once every layer is in place.
        fn view(&self) -> WebView {
            wait_until("the view to be built", || {
                self.tester.model().web_view().is_some()
            });
            self.tester.model().web_view().expect("a view")
        }

        /// Waits until the shell said `ready`.
        fn ready(&self) -> WebView {
            let view = self.view();
            let link = self.tester.model().link.clone();
            wait_until("the shell to say ready", || link.is_ready());
            view
        }

        fn handle(&self) -> ViewHandle {
            self.tester.model().handle()
        }

        /// What the view said, until now.
        fn said(&self) -> Vec<Message> {
            self.tester.process_events();
            let mut said = Vec::new();
            while let Some(output) = self.tester.try_recv_output() {
                if let Output::Message(message) = output {
                    said.push(message);
                }
            }
            said
        }

        /// Opens the article and waits for the page to say that it did.
        fn open(&self, address: &str) {
            let seen = Rc::new(RefCell::new(false));
            let flag = Rc::clone(&seen);
            self.handle().subscribe(Box::new(move |message| {
                if matches!(message, Message::Relocate { .. }) {
                    *flag.borrow_mut() = true;
                }
            }));
            self.handle().open(address, None, Dir::Ltr, None);
            wait_until("the article to open", || *seen.borrow());
        }
    }

    fn next_folder() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// The text the shell of the test got last, from the page's own world.
    fn got(view: &WebView) -> String {
        eval(view, "document.documentElement.dataset.got ?? ''", None)
    }

    // --- The layers, one by one ------------------------------------------------------

    #[gtk::test]
    fn the_session_is_ephemeral_the_zoom_is_locked_and_the_page_has_its_colour_and_its_name() {
        let rig = Rig::new(true, |init, _| {
            init.background = gdk::RGBA::parse("#112233").ok();
        });
        let view = rig.ready();
        assert!(view
            .network_session()
            .is_some_and(|session| session.is_ephemeral()));
        view.set_zoom_level(2.0);
        assert!(
            (view.zoom_level() - 1.0).abs() < f64::EPSILON,
            "the zoom comes back"
        );
        let color = view.background_color();
        assert_eq!(color, gdk::RGBA::parse("#112233").expect("a colour"));
        rig.tester.send_input(Input::Background(
            gdk::RGBA::parse("#fafafa").expect("a colour"),
        ));
        rig.tester.process_events();
        assert_eq!(
            view.background_color(),
            gdk::RGBA::parse("#fafafa").expect("a colour")
        );
        // The reader asks for its page before it has any text to show.
        assert_eq!(
            rig.tester.widget().visible_child_name().as_deref(),
            Some(PAGE_VIEW)
        );
    }

    #[gtk::test]
    fn the_options_of_the_table_read_back_in_the_devel_and_in_the_release_build() {
        for (profile, tools) in [("Devel", true), ("", false), ("Release", false)] {
            let rig = Rig::new(true, |init, _| init.profile = profile);
            let settings = WebViewExt::settings(&rig.view()).expect("settings");
            assert!(
                !settings.enables_javascript_markup(),
                "L3: no markup JavaScript ({profile})"
            );
            assert!(
                settings.enables_javascript(),
                "the app's own scripts need it ({profile})"
            );
            assert!(
                !settings.is_javascript_can_open_windows_automatically(),
                "{profile}"
            );
            assert_eq!(settings.enables_developer_extras(), tools, "{profile}");
            // The generic families got the fonts of the system, as the view started.
            let manager = adw::StyleManager::default();
            if let Some(family) = layers::family_of(manager.monospace_font_name().as_str()) {
                assert_eq!(
                    settings.monospace_font_family().as_deref(),
                    Some(family.as_str())
                );
            }
            if let Some(family) = layers::family_of(manager.document_font_name().as_str()) {
                assert_eq!(
                    settings.sans_serif_font_family().as_deref(),
                    Some(family.as_str())
                );
            }
        }
    }

    #[gtk::test]
    fn the_real_shell_loads_says_ready_and_gets_the_command_back() {
        // The real `main.js` of TAR-096, from the folder `reader/`.
        let rig = Rig::new(true, |_, resolver| {
            resolver.forget("lectern://reader/js/main.js");
        });
        rig.show();
        let view = rig.ready();
        assert!(rig.resolver.asked().contains(&SHELL_URL.to_owned()));
        assert!(
            rig.resolver
                .asked()
                .contains(&"lectern://reader/js/main.js".to_owned()),
            "the entry user script imported the module"
        );
        // A command goes to the real shell, which asks for the article. (What it
        // says back is the modules': `position` is another task's.)
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        wait_until("the real shell to ask for the article", || {
            rig.resolver.asked().contains(&ARTICLE.to_owned())
        });
        assert_eq!(
            rig.tester.model().link.counts().1,
            0,
            "nothing the page said was dropped"
        );
        drop(view);
    }

    #[gtk::test]
    fn a_command_goes_to_the_page_and_an_open_puts_the_article_in_its_frame() {
        let rig = Rig::new(true, |_, _| {});
        let view = rig.ready();
        rig.open(ARTICLE);
        assert!(got(&view).contains(r#""type":"open""#));
        assert!(got(&view).contains(ARTICLE));
        assert_eq!(
            eventually(&view, "document.documentElement.dataset.loaded"),
            ARTICLE
        );
        assert!(rig.resolver.asked().contains(&ARTICLE.to_owned()));
        rig.handle().send(Command::Goto { to: Goto::Next });
        wait_until("the goto to arrive", || {
            got(&view).contains(r#""type":"goto""#)
        });
    }

    #[gtk::test]
    fn the_json_of_a_command_arrives_whole_with_quotes_slashes_and_the_line_separators() {
        let rig = Rig::new(true, |_, _| {});
        let view = rig.ready();
        let query = "a \" b \\ c \u{2028} d \u{2029} e </script> ' ` ${x} \u{7f} é 日本";
        rig.handle().send(Command::Find {
            id: 3,
            query: query.to_owned(),
            step: lectern_core::reader::protocol::FindStep::First,
        });
        wait_until("the find to arrive", || got(&view).contains("find"));
        let text = got(&view);
        let back = Command::decode(text.as_bytes()).expect("the page got a command that decodes");
        assert_eq!(
            back,
            Command::Find {
                id: 3,
                query: query.to_owned(),
                step: lectern_core::reader::protocol::FindStep::First
            }
        );
    }

    #[gtk::test]
    fn only_the_isolated_world_can_speak_to_the_app() {
        let rig = Rig::new(true, |_, _| {});
        let view = rig.ready();
        rig.open(ARTICLE);
        rig.said();
        // The page's own world, where an article's scripts would be, has no handler.
        let seen = eval(
            &view,
            "typeof (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.lectern)",
            None,
        );
        assert_eq!(
            seen, "undefined",
            "L3b: the handler is not in the page's world"
        );
        let forged = r"JSON.stringify({v:1,type:'key',visit:1,key:'forged'})";
        eval(&view, &format!("try {{ window.webkit.messageHandlers.lectern.postMessage({forged}); 'sent' }} catch (e) {{ 'refused' }}"), None);
        // The same message from the app's world arrives.
        eval(
            &view,
            &format!("webkit.messageHandlers.lectern.postMessage({forged}); 'sent'"),
            Some(WORLD),
        );
        wait_until("the message of the isolated world", || {
            rig.said()
                .iter()
                .any(|m| matches!(m, Message::Key { key, .. } if key == "forged"))
        });
        // And what the page's world wrote about the shell is out of reach of
        // the handler: `window.lectern` is the isolated world's alone.
        assert_eq!(eval(&view, "typeof window.lectern", None), "undefined");
        assert_eq!(eval(&view, "typeof window.lectern", Some(WORLD)), "object");
    }

    #[gtk::test]
    fn a_message_that_is_not_valid_is_dropped_by_the_bridge_and_the_view_goes_on() {
        let rig = Rig::new(true, |_, _| {});
        let view = rig.ready();
        rig.open(ARTICLE);
        rig.said();
        for text in [
            "not json",
            r#"{"v":9,"type":"ready"}"#,
            r#"{"v":1,"type":"selection","visit":1,"text":"x","rects":[],"collapsed":true}"#
                .replace('x', &"y".repeat(60_000))
                .as_str(),
        ] {
            eval(
                &view,
                &format!(
                    "webkit.messageHandlers.lectern.postMessage({}); 1",
                    serde_text(text)
                ),
                Some(WORLD),
            );
        }
        eval(&view, "webkit.messageHandlers.lectern.postMessage(JSON.stringify({v:1,type:'key',visit:1,key:'after'})); 1", Some(WORLD));
        wait_until("the good message after the bad ones", || {
            rig.said()
                .iter()
                .any(|m| matches!(m, Message::Key { key, .. } if key == "after"))
        });
        let (taken, dropped) = rig.tester.model().link.counts();
        assert!(dropped >= 3, "taken {taken}, dropped {dropped}");
    }

    /// A JavaScript string literal for `text`.
    fn serde_text(text: &str) -> String {
        let mut literal = String::from("\"");
        for character in text.chars() {
            match character {
                '"' => literal.push_str("\\\""),
                '\\' => literal.push_str("\\\\"),
                other => literal.push(other),
            }
        }
        literal.push('"');
        literal
    }

    #[gtk::test]
    fn the_scripts_of_an_article_do_not_run_even_with_no_header_at_all() {
        let rig = Rig::new(true, |_, resolver| {
            resolver.serve(
                ARTICLE,
                "text/html; charset=utf-8",
                bytes(
                    r#"<!doctype html><meta charset=utf-8><p id=text>Hello</p>
                    <script>parent.document.documentElement.dataset.ran = 'script'</script>
                    <img src=x onerror="parent.document.documentElement.dataset.ran = 'onerror'">
                    <svg onload="parent.document.documentElement.dataset.ran = 'svg'"></svg>
                    <a id=a href="javascript:parent.document.documentElement.dataset.ran='href'">x</a>"#,
                ),
            );
        });
        let view = rig.ready();
        rig.open(ARTICLE);
        eventually(&view, "document.documentElement.dataset.loaded");
        // The frame is there and its text is there; nothing of its markup ran.
        assert_eq!(
            eval(&view, "document.querySelector('iframe').contentDocument.getElementById('text')?.textContent", None),
            "Hello"
        );
        settle();
        assert_eq!(
            eval(&view, "String(document.documentElement.dataset.ran)", None),
            "undefined"
        );
    }

    #[gtk::test]
    fn an_article_cannot_move_itself_reload_itself_or_open_another_page() {
        let rig = Rig::new(true, |_, resolver| {
            resolver.serve(
                ARTICLE,
                "text/html; charset=utf-8",
                bytes(
                    r#"<!doctype html><meta charset=utf-8><meta http-equiv=refresh content="0;url=lectern://reader/article/2">
                    <p id=text>Hello</p>
                    <iframe src="lectern://reader/article/3"></iframe>
                    <iframe src="https://example.org/inside"></iframe>
                    <iframe src="file:///etc/passwd"></iframe>
                    <iframe src="javascript:1"></iframe>
                    <object data="lectern://reader/article/4"></object>"#,
                ),
            );
            resolver.serve(OTHER, "text/html", bytes("<p>other</p>"));
        });
        let view = rig.ready();
        rig.open(ARTICLE);
        eventually(&view, "document.documentElement.dataset.loaded");
        // Give the refresh, the frames and the object every chance they have.
        rig.handle().send(Command::FindClear);
        wait_until("the page to settle", || got(&view).contains("find-clear"));
        settle();
        let asked = rig.resolver.asked();
        for never in [
            "lectern://reader/article/2",
            "lectern://reader/article/3",
            "lectern://reader/article/4",
        ] {
            assert!(
                !asked.iter().any(|a| a == never),
                "{never} was asked: {asked:?}"
            );
        }
        assert_eq!(
            asked.iter().filter(|a| *a == ARTICLE).count(),
            1,
            "the article was asked for once"
        );
        assert_eq!(
            eval(
                &view,
                "document.querySelector('iframe').contentWindow.location.href",
                None
            ),
            ARTICLE
        );
    }

    #[test]
    fn the_menu_of_the_reader_has_copy_and_select_all_and_nothing_that_navigates() {
        let menu = webkit6::ContextMenu::new();
        for action in [
            ContextMenuAction::OpenLink,
            ContextMenuAction::OpenLinkInNewWindow,
            ContextMenuAction::DownloadLinkToDisk,
            ContextMenuAction::CopyLinkToClipboard,
            ContextMenuAction::Reload,
            ContextMenuAction::GoBack,
        ] {
            menu.append(&ContextMenuItem::from_stock_action(action));
        }
        own_menu(&menu);
        let kept: Vec<ContextMenuAction> = menu
            .items()
            .iter()
            .map(ContextMenuItem::stock_action)
            .collect();
        assert_eq!(
            kept,
            [ContextMenuAction::Copy, ContextMenuAction::SelectAll]
        );
    }

    // --- The guard (layer L7) --------------------------------------------------------

    const LINKS: &str = r##"<!doctype html><meta charset=utf-8>
        <p id=text>Text</p>
        <a id=web href="https://example.org/web?a=1">web</a>
        <a id=mail href="mailto:somebody@example.org">mail</a>
        <a id=script href="javascript:alert(1)">script</a>
        <a id=note href="#note">note</a>
        <a id=other href="lectern://reader/article/2">other</a>
        <a id=file href="file:///etc/passwd">file</a>
        <form name="addEventListener" id=form><input name="closest"><a id=inside href="https://example.org/inside">inside</a></form>
        <svg width=40 height=20><a id=svg href="https://example.org/svg"><text y=15>svg</text></a></svg>"##;

    /// Clicks the element `id` of the article's frame from the app's world, as a
    /// script does (`isTrusted` is false), and says whether a listener that
    /// runs after the guard saw its default action already prevented.
    fn click(view: &WebView, id: &str) -> String {
        eval(
            view,
            &format!(
                "(() => {{ const w = document.querySelector('iframe').contentWindow; let prevented = 'no listener'; \
                 const note = (e) => {{ prevented = String(e.defaultPrevented); }}; w.addEventListener('click', note); \
                 w.document.getElementById('{id}').dispatchEvent(new w.MouseEvent('click', {{ bubbles: true, cancelable: true, composed: true }})); \
                 w.removeEventListener('click', note); return prevented; }})()"
            ),
            Some(WORLD),
        )
    }

    fn links_rig(guard: Option<String>) -> Rig {
        Rig::new(true, |init, resolver| {
            init.guard = guard;
            resolver.serve(ARTICLE, "text/html; charset=utf-8", bytes(LINKS));
        })
    }

    fn links_said(rig: &Rig) -> Vec<String> {
        rig.said()
            .into_iter()
            .filter_map(|message| match message {
                Message::Link {
                    target: LinkTarget::External { href },
                    ..
                } => Some(href),
                _ => None,
            })
            .collect()
    }

    #[gtk::test]
    fn a_click_that_a_script_makes_has_no_default_action_and_tells_the_app_nothing() {
        let rig = links_rig(None);
        let view = rig.ready();
        rig.open(ARTICLE);
        rig.said();
        for id in [
            "web", "mail", "script", "note", "other", "file", "inside", "svg",
        ] {
            assert_eq!(
                click(&view, id),
                "true",
                "the click on {id} has its default action prevented"
            );
        }
        // Nothing was said and nothing was opened: only a person's click counts.
        settle();
        assert_eq!(links_said(&rig), Vec::<String>::new());
        assert!(rig.opened.0.borrow().is_empty());
    }

    #[gtk::test]
    fn a_click_that_a_person_makes_opens_the_browser_once_for_the_web_and_for_mail_only() {
        // The line that asks for a person is taken out, to see what the rest does.
        let changed = layers::GUARD.replace("if (!event.isTrusted) return;", "");
        assert_ne!(changed, layers::GUARD, "the line is in the guard");
        let rig = links_rig(Some(changed));
        let view = rig.ready();
        rig.open(ARTICLE);
        rig.said();
        for id in [
            "web", "web", "mail", "script", "note", "other", "file", "inside", "svg",
        ] {
            click(&view, id);
        }
        wait_until("the links", || rig.opened.0.borrow().len() >= 4);
        settle();
        assert_eq!(
            *rig.opened.0.borrow(),
            [
                "https://example.org/web?a=1",
                "mailto:somebody@example.org",
                "https://example.org/inside",
                "https://example.org/svg",
            ]
        );
    }

    #[gtk::test]
    fn a_link_that_the_page_says_and_the_app_cannot_open_is_not_opened() {
        let rig = Rig::new(true, |_, _| {});
        let view = rig.ready();
        rig.open(ARTICLE);
        for href in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,x",
            "lectern://reader/article/2",
            "ftp://example.org/",
        ] {
            eval(
                &view,
                &format!("webkit.messageHandlers.lectern.postMessage(JSON.stringify({{v:1,type:'link',visit:1,target:{{kind:'external',href:'{href}'}}}})); 1"),
                Some(WORLD),
            );
        }
        eval(&view, "webkit.messageHandlers.lectern.postMessage(JSON.stringify({v:1,type:'link',visit:1,target:{kind:'external',href:'https://example.org/ok'}})); 1", Some(WORLD));
        wait_until("the good link", || !rig.opened.0.borrow().is_empty());
        assert_eq!(*rig.opened.0.borrow(), ["https://example.org/ok"]);
    }

    // --- The style, the fall, the time limit and the layers that did not start --------

    #[gtk::test]
    fn the_style_goes_before_the_open_and_the_view_takes_the_colour_of_the_page() {
        let rig = Rig::new(true, |_, _| {});
        let view = rig.ready();
        let style = crate::webview::testing::style(":root { --reader-test: 1 }");
        let Command::Style { attrs, .. } = &style else {
            return;
        };
        let attrs = *attrs;
        rig.handle().send(style);
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        wait_until("the two commands", || {
            eval(&view, "document.documentElement.dataset.log ?? ''", None) == "style,open"
        });
        assert_eq!(view.background_color(), page_background(&attrs));
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a channel of a colour is between 0 and 1, and rounded it is a byte"
    )]
    fn byte(channel: f32) -> u8 {
        (channel * 255.0).round() as u8
    }

    #[test]
    fn the_background_of_each_choice_is_the_one_of_the_design() {
        let attrs = |background, theme| {
            let mut value = serde_attrs();
            value.background = background;
            value.theme = theme;
            value
        };
        let hex = |color: gdk::RGBA| {
            format!(
                "#{:02x}{:02x}{:02x}",
                byte(color.red()),
                byte(color.green()),
                byte(color.blue())
            )
        };
        for (background, theme, want) in [
            (Background::System, Theme::Light, "#ffffff"),
            (Background::System, Theme::Dark, "#1d1d20"),
            (Background::Light, Theme::Dark, "#ffffff"),
            (Background::Sepia, Theme::Light, "#f5edda"),
            (Background::Dark, Theme::Light, "#1d1d20"),
            (Background::Black, Theme::Dark, "#000000"),
        ] {
            assert_eq!(
                hex(page_background(&attrs(background, theme))),
                want,
                "{background:?} {theme:?}"
            );
        }
    }

    fn serde_attrs() -> PageAttrs {
        match crate::webview::testing::style("") {
            Command::Style { attrs, .. } => attrs,
            _ => unreachable!("the style example is a style"),
        }
    }

    fn shells(rig: &Rig) -> usize {
        rig.resolver
            .asked()
            .iter()
            .filter(|a| *a == SHELL_URL)
            .count()
    }

    #[gtk::test]
    fn a_web_process_that_falls_is_replaced_once_and_the_article_is_opened_again() {
        let rig = Rig::new(true, |_, _| {});
        let view = rig.ready();
        rig.handle()
            .send(crate::webview::testing::style(":root { --reader-test: 1 }"));
        rig.open(ARTICLE);
        assert_eq!(shells(&rig), 1);
        for round in 2..=3 {
            // An article opened in between: the count of falls starts again.
            view.terminate_web_process();
            wait_until("the shell to be loaded again", || shells(&rig) == round);
            wait_until("the style and then the article again", || {
                eval(&view, "document.documentElement.dataset.log ?? ''", None) == "style,open"
            });
            wait_until("the article to open again", || {
                eval(&view, "document.documentElement.dataset.loaded ?? ''", None) == ARTICLE
            });
            // The person reads on: a fall after this is the first one again.
            post(
                &view,
                &format!("JSON.stringify({{v:1,type:'relocate',visit:{round},place:0.8,seen:0.85,end_in_view:false,moved:true,columns:1}})"),
            );
            wait_until("the page to say it moved", || {
                rig.said()
                    .iter()
                    .any(|m| matches!(m, Message::Relocate { moved: true, .. }))
            });
        }
        assert_eq!(
            rig.tester.widget().visible_child_name().as_deref(),
            Some(PAGE_VIEW)
        );
    }

    #[gtk::test]
    fn a_web_process_that_falls_twice_with_no_article_between_stops_the_reader_with_a_page_that_says_so(
    ) {
        let rig = Rig::new(false, |_, _| {});
        let view = rig.ready();
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        wait_until("the article to be asked for", || {
            eval(&view, "document.documentElement.dataset.log ?? ''", None) == "open"
        });
        view.terminate_web_process();
        wait_until("the shell to be loaded again", || shells(&rig) == 2);
        wait_until("the article to be asked again", || {
            eval(&view, "document.documentElement.dataset.log ?? ''", None) == "open"
        });
        view.terminate_web_process();
        wait_until("the reader to stop", || {
            rig.tester.process_events();
            rig.tester.widget().visible_child_name().as_deref() == Some(PAGE_STOPPED)
        });
        assert_eq!(shells(&rig), 2, "no third load: no loop");
        let stopped = rig.tester.model().stopped.clone();
        assert_eq!(stopped.title().as_str(), "The Reader Stopped");
        let mut outputs = Vec::new();
        while let Some(output) = rig.tester.try_recv_output() {
            outputs.push(output);
        }
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, Output::Stopped(Stop::Fell))),
            "{outputs:?}"
        );
        // A command now goes nowhere, and "Try Again" begins again.
        rig.handle().send(Command::FindClear);
        rig.tester.process_events();
        rig.tester.send_input(Input::Retry);
        wait_until("the shell to be loaded for the third time", || {
            shells(&rig) == 3
        });
        assert_eq!(
            rig.tester.widget().visible_child_name().as_deref(),
            Some(PAGE_VIEW)
        );
        wait_until("the article again", || {
            eval(&view, "document.documentElement.dataset.log ?? ''", None) == "open"
        });
    }

    #[gtk::test]
    fn an_article_that_does_not_answer_in_time_ends_the_web_process_and_the_shell_comes_back() {
        let rig = Rig::new(false, |init, _| {
            init.open_limit = Duration::from_millis(300);
        });
        let view = rig.ready();
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        // The silent shell never says `relocate`: the limit ends the process,
        // the shell is loaded again and the article is asked again; the
        // second time it is the same, and the reader stops.
        wait_until("the shell to be loaded again", || shells(&rig) == 2);
        wait_until("the reader to stop", || {
            rig.tester.process_events();
            rig.tester.widget().visible_child_name().as_deref() == Some(PAGE_STOPPED)
        });
        drop(view);
    }

    #[gtk::test]
    fn a_filter_that_cannot_be_made_means_no_view_no_shell_and_no_article() {
        let blocker = crate::testing::folder().join(format!("a-file-{}", next_folder()));
        std::fs::write(&blocker, b"not a folder").expect("a file");
        let rig = Rig::new(true, |init, _| init.filter_folder = blocker.join("filter"));
        wait_until("the reader to say so", || {
            rig.tester.process_events();
            rig.tester.widget().visible_child_name().as_deref() == Some(PAGE_STOPPED)
        });
        assert!(
            rig.tester.model().web_view().is_none(),
            "no WebView was made"
        );
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        rig.tester.process_events();
        settle();
        assert!(
            rig.resolver.asked().is_empty(),
            "nothing was asked of the core: {:?}",
            rig.resolver.asked()
        );
        let mut outputs = Vec::new();
        while let Some(output) = rig.tester.try_recv_output() {
            outputs.push(output);
        }
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, Output::Stopped(Stop::Layer(Failure::FilterFolder)))),
            "{outputs:?}"
        );
        assert_eq!(
            rig.tester.model().stopped.title().as_str(),
            "The Reader Did Not Start"
        );
    }

    // --- What the isolated world has (asked by the manager) ---------------------------

    /// How many pixels of the view's picture the colour test `wanted` takes,
    /// given as `(red, green, blue)`.
    fn pixels(view: &WebView, wanted: impl Fn(u8, u8, u8) -> bool) -> usize {
        let texture = Rc::new(RefCell::new(None));
        let sink = Rc::clone(&texture);
        view.snapshot(
            webkit6::SnapshotRegion::Visible,
            webkit6::SnapshotOptions::NONE,
            gtk::gio::Cancellable::NONE,
            move |result| *sink.borrow_mut() = Some(result),
        );
        wait_until("the snapshot", || texture.borrow().is_some());
        let texture = texture
            .borrow_mut()
            .take()
            .expect("a result")
            .expect("a snapshot");
        let (width, height) = (
            usize::try_from(texture.width()).unwrap_or(0),
            usize::try_from(texture.height()).unwrap_or(0),
        );
        let stride = width * 4;
        let mut data = vec![0_u8; stride * height];
        texture.download(&mut data, stride);
        // The default memory format is B, G, R, A, premultiplied.
        data.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| wanted(p[2], p[1], p[0]))
            .count()
    }

    fn red_pixels(view: &WebView) -> usize {
        pixels(view, |r, g, b| r > 200 && g < 60 && b < 60)
    }

    #[gtk::test]
    fn the_isolated_world_paints_highlights_takes_sheets_for_the_article_and_has_message_channels()
    {
        let rig = Rig::new(true, |_, resolver| {
            resolver.serve(
                ARTICLE,
                "text/html; charset=utf-8",
                bytes("<!doctype html><meta charset=utf-8><body style='margin:0;background:#fff'><p id=t style='font:40px sans-serif;color:#000'>Highlight this text</p>"),
            );
        });
        rig.show();
        let view = rig.ready();
        rig.open(ARTICLE);
        eventually(&view, "document.documentElement.dataset.loaded");
        settle();
        let before = red_pixels(&view);
        let probe = r"(() => {
            const out = {};
            const frame = document.querySelector('iframe');
            const doc = frame.contentDocument, win = frame.contentWindow;
            const range = doc.createRange(); range.selectNodeContents(doc.getElementById('t'));
            try { const h = new win.Highlight(range); win.CSS.highlights.set('found', h); out.highlight_frame_realm = win.CSS.highlights.size; } catch (e) { out.highlight_frame_realm = 'ERR ' + e.name + ': ' + e.message; }
            try { const h = new Highlight(range); out.highlight_own_realm = typeof h; } catch (e) { out.highlight_own_realm = 'ERR ' + e.name + ': ' + e.message; }
            try { const sheet = new win.CSSStyleSheet(); sheet.replaceSync('::highlight(found) { background-color: rgb(255, 0, 0); color: rgb(255, 255, 255); }'); doc.adoptedStyleSheets = [...doc.adoptedStyleSheets, sheet]; out.adopted_frame_realm = doc.adoptedStyleSheets.length; } catch (e) { out.adopted_frame_realm = 'ERR ' + e.name + ': ' + e.message; }
            try { const sheet = new CSSStyleSheet(); sheet.replaceSync('p {}'); doc.adoptedStyleSheets = [...doc.adoptedStyleSheets, sheet]; out.adopted_own_realm = doc.adoptedStyleSheets.length; } catch (e) { out.adopted_own_realm = 'ERR ' + e.name + ': ' + e.message; }
            try { const channel = new MessageChannel(); channel.port1.onmessage = (event) => { globalThis.__channel = event.data; }; channel.port2.postMessage('ping'); out.channel = 'made'; } catch (e) { out.channel = 'ERR ' + e.name + ': ' + e.message; }
            return JSON.stringify(out);
        })()";
        let seen = eval(&view, probe, Some(WORLD));
        std::eprintln!("ISOLATED WORLD {seen}");
        assert!(seen.contains(r#""highlight_frame_realm":1"#), "{seen}");
        assert!(
            seen.contains(r#""adopted_frame_realm":"#)
                && !seen.contains("adopted_frame_realm\":\"ERR"),
            "{seen}"
        );
        assert!(seen.contains(r#""channel":"made""#), "{seen}");
        wait_until("the channel to deliver", || {
            eval(&view, "String(globalThis.__channel)", Some(WORLD)) == "ping"
        });
        wait_until("the highlight to paint", || {
            red_pixels(&view) > before + 500
        });
    }

    // --- The page's policy, with the shell's stylesheets (asked by the manager) -------

    /// The shell policy of TAR-091 with the two directives for the sheets, and
    /// the article's own: to be replaced by `reader/csp.rs` when it is merged.
    const SHELL_POLICY: &str = "default-src 'none'; \
         script-src lectern://reader/js/ lectern://reader/vendor/foliate-js/; \
         connect-src lectern://reader/css/; style-src lectern://reader/css/ 'unsafe-inline'; \
         frame-src lectern://reader/article/; base-uri 'none'; form-action 'none'";
    const ARTICLE_POLICY: &str = "default-src 'none'; img-src lectern://image/; \
         font-src lectern://fonts/; base-uri 'none'; form-action 'none'";

    const HEADERS: [(&str, &str); 1] = [("X-Content-Type-Options", "nosniff")];

    /// What the page's own world and the app's isolated world each get when they
    /// try to fetch these: `{ name: status | "refused" }`.
    const TRIES: &str = r"(() => { globalThis.__tries = undefined; const out = {};
        const list = [['css', 'lectern://reader/css/typography.css'], ['article', 'lectern://reader/article/1'],
            ['image', 'lectern://image/aa'], ['script', 'lectern://reader/js/main.js'],
            ['font', 'lectern://fonts/a.woff2'], ['sheet404', 'lectern://reader/css/other'], ['web', 'https://example.org/']];
        Promise.all(list.map(async ([name, address]) => {
            try { out[name] = (await fetch(address)).status; } catch (e) { out[name] = 'refused'; }
        })).then(() => { globalThis.__tries = JSON.stringify(out); }); return 1; })()";

    #[gtk::test]
    fn under_the_real_policies_the_article_is_painted_with_our_sheets_and_with_nothing_of_its_own()
    {
        let rig = Rig::new(true, |_, resolver| {
            let index = std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reader/index.html"),
            )
            .expect("the shell page");
            resolver.forget("lectern://reader/js/main.js");
            let mut headers = HEADERS.to_vec();
            headers.push(("Content-Security-Policy", SHELL_POLICY));
            resolver.serve_with(SHELL_URL, "text/html; charset=utf-8", index, &headers);
            resolver.serve(
                "lectern://reader/css/typography.css",
                "text/css",
                bytes("p { color: rgb(255, 0, 0); }"),
            );
            resolver.serve(
                "lectern://reader/css/themes.css",
                "text/css",
                bytes("body { background-color: rgb(255, 255, 255); }"),
            );
            resolver.serve(
                "lectern://reader/css/content.css",
                "text/css",
                bytes("h1 { color: rgb(255, 0, 0); }"),
            );
            let mut headers = HEADERS.to_vec();
            headers.push(("Content-Security-Policy", ARTICLE_POLICY));
            resolver.serve_with(
                ARTICLE,
                "text/html; charset=utf-8",
                bytes(
                    r#"<!doctype html><html><head><meta charset=utf-8>
                    <style>h2 { color: rgb(0, 0, 255); background-color: rgb(0, 0, 255); font-size: 40px; }</style>
                    <link rel=stylesheet href="lectern://reader/css/other.css">
                    </head><body><h1>Title in our sheet</h1><p>Paragraph in our sheet</p>
                    <h2>Heading in the article's own style</h2>
                    <h3 style="color: rgb(0, 255, 0); background-color: rgb(0, 255, 0); font-size: 40px">Inline style</h3></body></html>"#,
                ),
                &headers,
            );
        });
        rig.show();
        let view = rig.ready();
        rig.handle()
            .send(crate::webview::testing::style(":root { --reader-test: 1 }"));
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        let _ = crate::testing::display::settle_at_most(Duration::from_secs(6));
        // Under the narrow policy (`script-src` the folder of the modules and the
        // folder of foliate-js) every module and the lazy ones of foliate-js loaded:
        // no `error` came, and all that was asked was answered.
        let errors: Vec<_> = rig
            .said()
            .into_iter()
            .filter(|message| matches!(message, Message::Error { .. }))
            .collect();
        assert!(errors.is_empty(), "something did not load: {errors:?}");
        let asked = rig.resolver.asked();
        for wanted in [
            "lectern://reader/vendor/foliate-js/view.js",
            "lectern://reader/vendor/foliate-js/paginator.js",
            "lectern://reader/js/links.js",
        ] {
            assert!(
                asked.iter().any(|a| a == wanted),
                "{wanted} was not loaded: {asked:?}"
            );
        }
        wait_until("our sheets to paint the article", || {
            red_pixels(&view) > 200
        });
        assert_eq!(
            pixels(&view, |r, g, b| b > 200 && r < 60 && g < 60),
            0,
            "the article's <style> paints nothing"
        );
        assert_eq!(
            pixels(&view, |r, g, b| g > 200 && r < 60 && b < 60),
            0,
            "the article's style attribute paints nothing"
        );
        assert!(
            !rig.resolver
                .asked()
                .iter()
                .any(|a| a.ends_with("/other.css")),
            "the <link> was never asked for: {:?}",
            rig.resolver.asked()
        );
        // What each world may fetch: the sheets, and nothing else.
        eval(&view, TRIES, None);
        wait_until("the fetches of the page's world", || {
            eval(&view, "String(globalThis.__tries)", None) != "undefined"
        });
        let page_world = eval(&view, "globalThis.__tries", None);
        eval(&view, TRIES, Some(WORLD));
        wait_until("the fetches of the isolated world", || {
            eval(&view, "String(globalThis.__tries)", Some(WORLD)) != "undefined"
        });
        let isolated = eval(&view, "globalThis.__tries", Some(WORLD));
        std::eprintln!("FETCH page world {page_world}");
        std::eprintln!("FETCH isolated world {isolated}");
        assert!(page_world.contains(r#""css":200"#), "{page_world}");
        assert!(
            page_world.contains(r#""sheet404":404"#),
            "inside the allowed folder: {page_world}"
        );
        for refused in ["article", "image", "script", "font", "web"] {
            assert!(
                page_world.contains(&format!(r#""{refused}":"refused""#)),
                "{refused}: {page_world}"
            );
        }
        // The isolated world goes around the policy of the page (measured: the
        // fetch of an article and of a script, which `connect-src` does not
        // allow, is answered). What stops it from another origin is the scheme's
        // CORS (no `Access-Control-Allow-Origin`), and from the web, the filter
        // and the dead proxy: so the policy is not what stops our own code.
        assert!(isolated.contains(r#""css":200"#), "{isolated}");
        assert!(
            isolated.contains(r#""article":200"#) && isolated.contains(r#""script":200"#),
            "bypass: {isolated}"
        );
        for refused in ["image", "font", "web"] {
            assert!(
                isolated.contains(&format!(r#""{refused}":"refused""#)),
                "{refused}: {isolated}"
            );
        }
    }

    // --- A flood, and a page that does not start ----------------------------------------

    fn outputs(rig: &Rig) -> Vec<Output> {
        rig.tester.process_events();
        let mut all = Vec::new();
        while let Some(output) = rig.tester.try_recv_output() {
            all.push(output);
        }
        all
    }

    fn stopped_page(rig: &Rig) -> bool {
        rig.tester.process_events();
        rig.tester.widget().visible_child_name().as_deref() == Some(PAGE_STOPPED)
    }

    #[gtk::test]
    fn a_page_that_does_not_stop_talking_loses_its_process_and_the_reader_says_so() {
        let rig = Rig::new(true, |init, _| {
            init.turn_limits = TurnLimits {
                messages: 4,
                flooded_turns: 3,
                ..TurnLimits::default()
            };
        });
        let view = rig.ready();
        rig.open(ARTICLE);
        eval(
            &view,
            r"(() => { let n = 0; globalThis.__flood = setInterval(() => { for (let i = 0; i < 50; i++) {
                webkit.messageHandlers.lectern.postMessage(JSON.stringify({ v: 1, type: 'selection', visit: 1, text: 'x' + (n++), rects: [], collapsed: false }));
            } }, 5); return 1; })()",
            Some(WORLD),
        );
        wait_until("the reader to stop", || stopped_page(&rig));
        let all = outputs(&rig);
        assert!(
            all.iter()
                .any(|o| matches!(o, Output::Stopped(Stop::Flood))),
            "{all:?}"
        );
        assert_eq!(
            rig.tester.model().stopped.title().as_str(),
            "The Reader Stopped"
        );
        // The turns heard the last selection of each, never all of them.
        let heard = all
            .iter()
            .filter(|o| matches!(o, Output::Message(Message::Selection { .. })))
            .count();
        assert!(heard < 40, "{heard} selections heard");
        // And "Try Again" loads the shell on a process of its own.
        let before = shells(&rig);
        rig.tester.send_input(Input::Retry);
        wait_until("the shell to be loaded again", || {
            shells(&rig) == before + 1
        });
        assert_eq!(
            rig.tester.widget().visible_child_name().as_deref(),
            Some(PAGE_VIEW)
        );
    }

    #[gtk::test]
    fn an_essential_part_that_does_not_load_means_the_reader_could_not_start_and_try_again_starts_it(
    ) {
        let rig = Rig::new(true, |_, resolver| {
            resolver.forget("lectern://reader/js/main.js");
            // The core fails on it: the request fails, and the network keeps no answer.
            resolver.fail(
                "lectern://reader/js/position.js",
                lectern_core::facade::FacadeError::Closed,
            );
        });
        wait_until("the reader to stop", || stopped_page(&rig));
        let all = outputs(&rig);
        assert!(
            all.iter()
                .any(|o| matches!(o, Output::Stopped(Stop::Start))),
            "{all:?}"
        );
        assert_eq!(
            rig.tester.model().stopped.title().as_str(),
            "The Reader Could Not Start"
        );
        // Mended, and tried again: a new process, the shell, and `ready`.
        rig.resolver.serve(
            "lectern://reader/js/position.js",
            "text/javascript",
            bytes("export function install() {}"),
        );
        let before = shells(&rig);
        rig.tester.send_input(Input::Retry);
        wait_until("the shell to be loaded again", || {
            shells(&rig) == before + 1
        });
        let link = rig.tester.model().link.clone();
        wait_until("ready", || link.is_ready());
        assert_eq!(
            rig.tester.widget().visible_child_name().as_deref(),
            Some(PAGE_VIEW)
        );
    }

    #[gtk::test]
    fn a_shell_that_never_says_ready_is_the_reader_that_could_not_start() {
        let rig = Rig::new(true, |init, resolver| {
            init.load_limit = Duration::from_millis(300);
            resolver.serve(
                "lectern://reader/js/main.js",
                "text/javascript",
                bytes("export {};"),
            );
        });
        wait_until("the reader to stop", || stopped_page(&rig));
        let all = outputs(&rig);
        assert!(
            all.iter()
                .any(|o| matches!(o, Output::Stopped(Stop::Start))),
            "{all:?}"
        );
    }

    #[gtk::test]
    fn an_error_after_ready_is_only_a_line_of_the_log() {
        let rig = Rig::new(true, |_, _| {});
        let view = rig.ready();
        eval(
            &view,
            "webkit.messageHandlers.lectern.postMessage(JSON.stringify({ v: 1, type: 'error', module: 'find', text: 'late' })); 1",
            Some(WORLD),
        );
        wait_until("the error to be heard", || {
            outputs(&rig)
                .iter()
                .any(|o| matches!(o, Output::Message(Message::Error { .. })))
        });
        assert!(!stopped_page(&rig));
    }

    #[gtk::test]
    fn a_sheet_that_answers_404_is_a_reader_that_could_not_start_and_a_module_that_answers_404_is_not(
    ) {
        // An essential part, a sheet of the page: no `ready`, and the reader says so.
        let rig = Rig::new(true, |_, resolver| {
            resolver.forget("lectern://reader/js/main.js");
            resolver.missing("lectern://reader/css/themes.css");
        });
        wait_until("the reader to stop", || stopped_page(&rig));
        let all = outputs(&rig);
        assert!(
            all.iter()
                .any(|o| matches!(o, Output::Stopped(Stop::Start))),
            "{all:?}"
        );
        assert!(!rig.tester.model().link.is_ready());
        drop(rig);
        // A module that is not essential: only a line, and the article opens.
        let rig = Rig::new(true, |_, resolver| {
            resolver.forget("lectern://reader/js/main.js");
            resolver.missing("lectern://reader/js/find.js");
        });
        rig.show();
        let view = rig.ready();
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        wait_until("the article to be asked for", || {
            rig.resolver.asked().contains(&ARTICLE.to_owned())
        });
        assert!(!stopped_page(&rig));
        assert!(view.uri().is_some());
        let all = outputs(&rig);
        assert!(
            all.iter().any(|o| matches!(o, Output::Message(Message::Error { module: Some(module), .. }) if module == "find")),
            "{all:?}"
        );
    }

    #[gtk::test]
    fn a_person_who_goes_past_a_bad_article_to_another_is_not_stopped_for_the_first() {
        let rig = Rig::new(true, |init, resolver| {
            init.open_limit = Duration::from_millis(500);
            resolver.serve_with(
                "lectern://reader/article/bad",
                "text/html; charset=utf-8",
                bytes("<p>bad"),
                &[],
            );
            resolver.serve_with(
                "lectern://reader/article/worse/bad",
                "text/html; charset=utf-8",
                bytes("<p>worse"),
                &[],
            );
        });
        let _view = rig.ready();
        rig.handle()
            .open("lectern://reader/article/bad", None, Dir::Ltr, None);
        wait_until("the first fall to load the shell again", || {
            shells(&rig) == 2
        });
        // Another bad article, at once: it is its first fall and not the second.
        rig.handle()
            .open("lectern://reader/article/worse/bad", None, Dir::Ltr, None);
        wait_until(
            "the fall of the other article to load the shell again",
            || shells(&rig) == 3,
        );
        assert!(
            !stopped_page(&rig),
            "two different articles are not one that falls twice"
        );
        // The same one, again and again, is the second fall: stopped, no loop.
        wait_until("the reader to stop", || stopped_page(&rig));
        assert_eq!(shells(&rig), 3);
        // A good one afterwards, with "Try Again", opens.
        rig.tester.send_input(Input::Retry);
        wait_until("the shell once more", || shells(&rig) == 4);
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        wait_until("the page to move", || {
            rig.said()
                .iter()
                .any(|m| matches!(m, Message::Relocate { .. }))
        });
        assert!(!stopped_page(&rig));
    }

    #[gtk::test]
    fn a_drag_that_ends_on_a_link_does_not_open_it_and_a_click_does_once() {
        let changed = layers::GUARD.replace("if (!event.isTrusted) return;", "");
        let rig = links_rig(Some(changed));
        let view = rig.ready();
        rig.open(ARTICLE);
        // A selection that is still there at the click: a drag ended on the link.
        eval(
            &view,
            "(() => { const w = document.querySelector('iframe').contentWindow; w.getSelection().selectAllChildren(w.document.getElementById('text')); return String(w.getSelection()); })()",
            Some(WORLD),
        );
        click(&view, "web");
        settle();
        assert!(
            rig.opened.0.borrow().is_empty(),
            "a drag opens nothing: {:?}",
            rig.opened.0.borrow()
        );
        // The click on it, with nothing selected: once, though the page's own `links`
        // module and the guard may both say it.
        eval(
            &view,
            "(() => { const w = document.querySelector('iframe').contentWindow; w.getSelection().removeAllRanges(); return 1; })()",
            Some(WORLD),
        );
        click(&view, "web");
        click(&view, "web");
        wait_until("the link", || !rig.opened.0.borrow().is_empty());
        settle();
        assert_eq!(*rig.opened.0.borrow(), ["https://example.org/web?a=1"]);
    }

    // --- What a reader of the review found ----------------------------------------------

    /// Says `what` (a JavaScript expression) to the app from the isolated world.
    fn post(view: &WebView, what: &str) {
        eval(
            view,
            &format!("webkit.messageHandlers.lectern.postMessage({what}); 1"),
            Some(WORLD),
        );
    }

    /// Runs the main loop for `time`.
    fn pump(time: Duration) {
        let end = Instant::now() + time;
        let context = glib::MainContext::default();
        while Instant::now() < end {
            if !context.iteration(false) {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    #[gtk::test]
    fn after_a_fall_the_article_comes_back_where_the_person_had_read_to() {
        let rig = Rig::new(true, |_, _| {});
        let view = rig.ready();
        rig.handle().open(ARTICLE, None, Dir::Ltr, Some(0.1));
        wait_until("the page to move", || {
            rig.said()
                .iter()
                .any(|m| matches!(m, Message::Relocate { .. }))
        });
        post(
            &view,
            "JSON.stringify({v:1,type:'relocate',visit:1,place:0.8,seen:0.85,end_in_view:false,moved:true,columns:1})",
        );
        wait_until("the person to have read on", || {
            rig.said()
                .iter()
                .any(|m| matches!(m, Message::Relocate { place, .. } if *place > 0.7))
        });
        view.terminate_web_process();
        wait_until("the shell again", || shells(&rig) == 2);
        wait_until("the open again", || got(&view).contains("\"open\""));
        assert!(
            got(&view).contains("\"place\":0.8"),
            "the place is where they were: {}",
            got(&view)
        );
    }

    #[gtk::test]
    fn an_article_that_opens_and_falls_again_and_again_is_a_loop_that_stops() {
        let rig = Rig::new(true, |_, _| {});
        let view = rig.ready();
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        for round in 1..=4 {
            wait_until("the page to move", || {
                rig.said()
                    .iter()
                    .any(|m| matches!(m, Message::Relocate { .. }))
            });
            assert_eq!(shells(&rig), round);
            view.terminate_web_process();
            wait_until("a shell or a stop", || {
                shells(&rig) == round + 1 || stopped_page(&rig)
            });
            if stopped_page(&rig) {
                break;
            }
        }
        // It opened every time, nobody read it, and it fell: one more load and it stops.
        assert!(stopped_page(&rig));
        assert_eq!(shells(&rig), 2, "{} loads", shells(&rig));
    }

    #[gtk::test]
    fn another_article_after_the_reader_stopped_is_opened_without_asking_twice() {
        let rig = Rig::new(true, |init, resolver| {
            init.open_limit = Duration::from_millis(500);
            resolver.serve(
                "lectern://reader/article/1/bad",
                "text/html",
                bytes("<p>bad"),
            );
            resolver.serve(OTHER, "text/html", bytes("<p>good"));
        });
        let _view = rig.ready();
        rig.handle()
            .open("lectern://reader/article/1/bad", None, Dir::Ltr, None);
        wait_until("the reader to stop", || stopped_page(&rig));
        rig.handle().open(OTHER, None, Dir::Ltr, None);
        wait_until("the other article to be asked for", || {
            rig.resolver.asked().iter().any(|a| a == OTHER)
        });
        wait_until("the page to move", || {
            rig.said()
                .iter()
                .any(|m| matches!(m, Message::Relocate { .. }))
        });
        assert!(!stopped_page(&rig));
    }

    #[gtk::test]
    fn what_the_old_article_says_in_the_turn_the_app_goes_to_another_is_not_heard() {
        let rig = Rig::new(true, |_, resolver| {
            resolver.serve(OTHER, "text/html", bytes("<p>other"));
        });
        let view = rig.ready();
        let heard = Rc::new(RefCell::new(Vec::new()));
        let (log, handle) = (Rc::clone(&heard), rig.handle());
        rig.handle()
            .subscribe(Box::new(move |message| match message {
                Message::Key { .. } => handle.open(OTHER, None, Dir::Ltr, None),
                Message::Relocate { place, .. } => log.borrow_mut().push(*place),
                _ => {}
            }));
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        wait_until("the first", || !heard.borrow().is_empty());
        heard.borrow_mut().clear();
        // The key that changes article, and the place of the article that it leaves, in one turn.
        eval(
            &view,
            "for (const m of [{v:1,type:'key',visit:1,key:'n'},{v:1,type:'relocate',visit:1,place:0.9,seen:0.95,end_in_view:false,moved:true,columns:1}]) webkit.messageHandlers.lectern.postMessage(JSON.stringify(m)); 1",
            Some(WORLD),
        );
        pump(Duration::from_millis(800));
        assert!(
            !heard.borrow().contains(&0.9),
            "the place of the old article was told: {:?}",
            heard.borrow()
        );
    }

    #[gtk::test]
    fn the_same_article_opened_twice_at_once_is_opened_once() {
        let rig = Rig::new(true, |_, _| {});
        let _view = rig.ready();
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        wait_until("the page to move", || {
            rig.said()
                .iter()
                .any(|m| matches!(m, Message::Relocate { .. }))
        });
        pump(Duration::from_millis(300));
        let asked = rig
            .resolver
            .asked()
            .iter()
            .filter(|a| *a == ARTICLE)
            .count();
        assert_eq!(asked, 1, "the second open was ignored");
        assert!(!stopped_page(&rig));
        assert_eq!(shells(&rig), 1);
    }

    // --- The network: a page with every kind of request, against a listener -------------

    /// An article that asks for the network in every way that a page can. `PORT`
    /// is the listener's; a request that reaches it is a connection.
    const HOSTILE: &str = r#"<!doctype html><html><head><meta charset=utf-8>
<link rel=dns-prefetch href="http://127.0.0.1:PORT/dns"><link rel=preconnect href="http://127.0.0.1:PORT/pre">
<link rel=stylesheet href="http://127.0.0.1:PORT/css"><link rel=preload as=image href="http://127.0.0.1:PORT/preload">
<link rel=prefetch href="http://127.0.0.1:PORT/prefetch"><link rel=icon href="http://127.0.0.1:PORT/icon">
<meta http-equiv=refresh content="0;url=http://127.0.0.1:PORT/refresh">
<style>@import url(http://127.0.0.1:PORT/import); @font-face{font-family:x;src:url(http://127.0.0.1:PORT/font)} p{font-family:x;background:url(http://127.0.0.1:PORT/bg)}</style></head>
<body><p id=text>Hello</p><img src="http://127.0.0.1:PORT/img"><img srcset="http://127.0.0.1:PORT/srcset 1x"><picture><source srcset="http://127.0.0.1:PORT/source"><img></picture>
<video src="http://127.0.0.1:PORT/video" autoplay poster="http://127.0.0.1:PORT/poster"></video><audio src="http://127.0.0.1:PORT/audio" autoplay></audio>
<iframe src="http://127.0.0.1:PORT/frame"></iframe><object data="http://127.0.0.1:PORT/object"></object><embed src="http://127.0.0.1:PORT/embed">
<svg><image href="http://127.0.0.1:PORT/svgimage"/><use href="http://127.0.0.1:PORT/use#a"/></svg><input type=image src="http://127.0.0.1:PORT/input">
<script>new Image().src='http://127.0.0.1:PORT/script'; fetch('http://127.0.0.1:PORT/fetch', {mode:'no-cors'}); new WebSocket('ws://127.0.0.1:PORT/ws');</script>
<a id=ping ping="http://127.0.0.1:PORT/ping" href="http://127.0.0.1:PORT/click" target=_blank>ping</a>
</body></html>"#;

    /// A listener on the loopback of the sandbox: the first line of every connection.
    fn listener() -> (u16, Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let socket = std::net::TcpListener::bind("127.0.0.1:0").expect("a listener");
        let port = socket.local_addr().expect("an address").port();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in socket.incoming().flatten() {
                let log = Arc::clone(&log);
                std::thread::spawn(move || {
                    let mut stream = stream;
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buffer = [0_u8; 512];
                    let count = stream.read(&mut buffer).unwrap_or(0);
                    let text = String::from_utf8_lossy(&buffer[..count]).into_owned();
                    let line = text.lines().next().unwrap_or("(nothing said)").to_owned();
                    log.lock().expect("the log").push(line);
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n");
                });
            }
        });
        (port, seen)
    }

    /// The hostile page, served by a fake door, and a listener that it is aimed at.
    fn hostile() -> (
        relm4::tokio::runtime::Runtime,
        Arc<Scripted>,
        Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        let (port, seen) = listener();
        let runtime = runtime();
        let resolver = Scripted::new(&runtime);
        resolver.serve(
            ARTICLE,
            "text/html; charset=utf-8",
            bytes(&HOSTILE.replace("PORT", &port.to_string())),
        );
        (runtime, resolver, seen)
    }

    fn connections(seen: &Arc<std::sync::Mutex<Vec<String>>>) -> Vec<String> {
        seen.lock().expect("the log").clone()
    }

    #[gtk::test]
    fn the_hostile_page_with_no_layer_reaches_the_network_which_is_what_the_layers_are_for() {
        start_application();
        let (_runtime, resolver, seen) = hostile();
        let bare = crate::webview::testing::Bare::new(resolver);
        bare.view.load_uri(ARTICLE);
        wait_until("the control to reach the listener", || {
            !connections(&seen).is_empty()
        });
        pump(Duration::from_secs(1));
        assert!(
            connections(&seen).len() >= 3,
            "the control: {:?}",
            connections(&seen)
        );
    }

    #[gtk::test]
    fn the_dead_proxy_alone_keeps_the_hostile_page_from_the_network() {
        start_application();
        let (_runtime, resolver, seen) = hostile();
        let bare = crate::webview::testing::Bare::with(resolver, layers::session(), None);
        bare.view.load_uri(ARTICLE);
        pump(Duration::from_secs(3));
        assert_eq!(connections(&seen), Vec::<String>::new());
    }

    #[gtk::test]
    fn the_content_filter_alone_keeps_the_hostile_page_from_the_network() {
        start_application();
        let (_runtime, resolver, seen) = hostile();
        let folder = crate::testing::folder().join(format!("filter-{}", next_folder()));
        let filter = glib::MainContext::default()
            .block_on(layers::filter(&folder))
            .expect("a filter");
        let manager = webkit6::UserContentManager::new();
        manager.add_filter(&filter);
        // The session is a plain one: no proxy, no filter but this.
        let bare = crate::webview::testing::Bare::with(
            resolver,
            webkit6::NetworkSession::new_ephemeral(),
            Some(&manager),
        );
        bare.view.load_uri(ARTICLE);
        pump(Duration::from_secs(3));
        assert_eq!(connections(&seen), Vec::<String>::new());
    }

    #[gtk::test]
    fn the_whole_view_makes_no_connection_for_the_hostile_page_and_opens_nothing() {
        let (port, seen) = listener();
        let rig = Rig::new(true, |_, resolver| {
            resolver.serve(
                ARTICLE,
                "text/html; charset=utf-8",
                bytes(&HOSTILE.replace("PORT", &port.to_string())),
            );
        });
        rig.show();
        let view = rig.ready();
        rig.handle().open(ARTICLE, None, Dir::Ltr, None);
        pump(Duration::from_secs(3));
        eval(
            &view,
            "document.querySelector('iframe').contentDocument.getElementById('ping')?.click(); 1",
            Some(WORLD),
        );
        pump(Duration::from_secs(1));
        assert_eq!(connections(&seen), Vec::<String>::new());
        assert!(
            rig.opened.0.borrow().is_empty(),
            "{:?}",
            rig.opened.0.borrow()
        );
    }
}
