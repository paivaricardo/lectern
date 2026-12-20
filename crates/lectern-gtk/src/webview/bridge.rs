// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The bridge: what the app says to the page and what the page says back, in
//! the messages of `reader/PROTOCOL.md`, with no WebKit in the way the screens
//! see it (TAR-100, part 2).
//!
//! A screen talks to a [`PageLink`]: it sends a `Command` and hears each
//! `Message`. Behind it, [`Link`] is the whole of the bridge, and
//! [`Transport`] is the one place that knows how a text reaches the page: the
//! `WebView` today ([`crate::webview::view`]), another toolkit's in 2028 (DEC-013),
//! with no screen changed.
//!
//! - **In.** The text of a message is hostile (the page shows somebody else's
//!   article): [`Link::receive`] hands it to the core's `Intake`, which decodes
//!   it with its limits, counts what it drops and logs the rule, never the text.
//!   A message that does not decode is gone and nothing else happens.
//! - **Out.** A command is encoded by the core (which refuses what the page
//!   would refuse) and written into one JavaScript call, with the JSON as a
//!   literal that no character of the text can break out of ([`call`]).
//! - **Order.** The page takes commands only after it said `ready`. What is sent
//!   before waits, in order, in a short queue; a new `open` makes the commands
//!   that waited for the article before it pointless, and they go.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

use lectern_core::reader::protocol::{Command, Intake, Message, ProtocolError};

/// How many commands wait for `ready`. A page that does not say it is for
/// seconds, and the app that is sending is a person pressing keys.
pub const QUEUE_LIMIT: usize = 16;

/// How many messages of the page one turn of the loop takes in.
pub const TURN_MESSAGES: usize = 64;

/// How long one turn of the loop spends decoding what the page said: a message
/// of one MiB costs about a tenth of a second, so this is about one big
/// message, and the interface keeps its frames.
pub const TURN_BUDGET: Duration = Duration::from_millis(100);

/// How many turns in a row may be cut short (too many messages, or too slow)
/// before the page is a flood and loses its process.
pub const FLOODED_TURNS: u32 = 20;

/// What one turn of the loop is allowed to take in.
#[derive(Debug, Clone, Copy)]
pub struct TurnLimits {
    pub messages: usize,
    pub budget: Duration,
    pub flooded_turns: u32,
}

impl Default for TurnLimits {
    fn default() -> Self {
        Self {
            messages: TURN_MESSAGES,
            budget: TURN_BUDGET,
            flooded_turns: FLOODED_TURNS,
        }
    }
}

/// What came of one turn.
#[derive(Debug, Default, PartialEq)]
pub struct Turn {
    /// The valid messages that were heard, in order.
    pub heard: Vec<Message>,
    /// How many were not read: over the number or the time of the turn.
    pub unread: usize,
    /// How many `relocate` and `selection` were not heard: a newer one of the
    /// same turn took their place.
    pub replaced: usize,
    /// The turns in a row that were cut short reached the limit: the page does
    /// not stop, and its process is to end.
    pub flood: bool,
}

/// Who hears the messages of the page.
pub type Listener = Rc<dyn Fn(&Message)>;

/// What a screen sees of the page.
pub trait PageLink {
    /// Tells the page. It never blocks and never fails the caller: a command
    /// that cannot be written, or that the queue has no room for, is dropped
    /// and logged.
    fn send(&self, command: Command);

    /// Calls `listener` with every valid message, in the order they came, for
    /// as long as the link lives. It is called on the thread of the interface,
    /// and may send a command from inside.
    fn subscribe(&self, listener: Box<dyn Fn(&Message)>);
}

/// How a text gets to the page: the single place that is not the protocol.
pub trait Transport {
    /// Runs `script`, the call that [`call`] wrote, in the page's world of the
    /// app. Nothing comes back: the page answers with a message.
    fn run(&self, script: &str);
}

/// The JavaScript that hands `json`, the text of one command, to the shell:
/// `window.lectern.receive("...")`, with the text as one string literal (the
/// shell takes the text of the message, as it gives it, `reader/js/transport-webkit.js`).
/// Nothing in the text can end the literal or the line: the quote, the backslash
/// and every control character leave as escapes, and so do U+2028 and U+2029, the
/// line terminators that an old parser still counts.
pub fn call(json: &str) -> String {
    let mut script = String::with_capacity(json.len() + 40);
    script.push_str("window.lectern.receive(\"");
    for character in json.chars() {
        match character {
            '"' => script.push_str("\\\""),
            '\\' => script.push_str("\\\\"),
            '\u{2028}' => script.push_str("\\u2028"),
            '\u{2029}' => script.push_str("\\u2029"),
            control if control < ' ' || control == '\u{7f}' => {
                let _ = write!(script, "\\u{:04x}", u32::from(control));
            }
            other => script.push(other),
        }
    }
    script.push_str("\")");
    script
}

/// A command that waits for the page: its text, and whether it is a `style`,
/// which belongs to the page and not to an article.
struct Waiting {
    style: bool,
    json: String,
}

/// The link: shared by whoever holds a clone, on the thread of the interface.
#[derive(Clone)]
pub struct Link {
    inner: Rc<Inner>,
}

struct Inner {
    transport: Rc<dyn Transport>,
    ready: Cell<bool>,
    queue: RefCell<VecDeque<Waiting>>,
    intake: RefCell<Intake>,
    listeners: RefCell<Vec<Listener>>,
    /// Commands dropped for the queue or for their limits.
    refused: Cell<u64>,
    cut_turns: Cell<u32>,
}

impl Link {
    /// A link that has not heard `ready` yet.
    pub fn new(transport: Rc<dyn Transport>) -> Self {
        Self {
            inner: Rc::new(Inner {
                transport,
                ready: Cell::new(false),
                queue: RefCell::new(VecDeque::new()),
                intake: RefCell::new(Intake::new()),
                listeners: RefCell::new(Vec::new()),
                refused: Cell::new(0),
                cut_turns: Cell::new(0),
            }),
        }
    }

    /// A message that came from the page: its text, as the page sent it.
    /// Returns the message when it was valid (listeners have heard it).
    pub fn receive(&self, bytes: &[u8]) -> Option<Message> {
        let message = self.inner.intake.borrow_mut().receive(bytes)?;
        self.deliver(&message);
        Some(message)
    }

    /// What `texts`, all that the page said since the last turn of the loop,
    /// come to. This is where a flood is stopped: at most `limits.messages` are
    /// read and for at most `limits.budget`; of a burst only the last
    /// `relocate` and the last `selection` are heard, since a newer one says
    /// what an older one said; and when `limits.flooded_turns` turns in a row
    /// were cut short, [`Turn::flood`] says the page does not stop.
    pub fn take_turn(&self, texts: &[String], limits: TurnLimits) -> Turn {
        let start = Instant::now();
        let mut turn = Turn::default();
        let mut decoded = Vec::new();
        for text in texts {
            if decoded.len() >= limits.messages
                || (start.elapsed() > limits.budget && !decoded.is_empty())
            {
                turn.unread += 1;
                continue;
            }
            // Counted by the intake, whose decode refuses what is too big
            // before it reads it.
            if let Some(message) = self.inner.intake.borrow_mut().receive(text.as_bytes()) {
                decoded.push(message);
            }
        }
        let last_of = |wanted: fn(&Message) -> bool| decoded.iter().rposition(wanted);
        let last_relocate = last_of(|m| matches!(m, Message::Relocate { .. }));
        let last_selection = last_of(|m| matches!(m, Message::Selection { .. }));
        for (index, message) in decoded.into_iter().enumerate() {
            let replaced = match message {
                Message::Relocate { .. } => Some(index) != last_relocate,
                Message::Selection { .. } => Some(index) != last_selection,
                _ => false,
            };
            if replaced {
                turn.replaced += 1;
                continue;
            }
            self.deliver(&message);
            turn.heard.push(message);
        }
        let cut = turn.unread > 0;
        self.inner.cut_turns.set(if cut {
            self.inner.cut_turns.get() + 1
        } else {
            0
        });
        turn.flood = self.inner.cut_turns.get() >= limits.flooded_turns;
        if cut {
            tracing::debug!(
                unread = turn.unread,
                "the page said more than a turn takes in"
            );
        }
        turn
    }

    /// A valid message is heard: `ready` opens the door, the listeners hear it.
    fn deliver(&self, message: &Message) {
        if *message == Message::Ready {
            self.inner.ready.set(true);
            self.flush();
        }
        // A copy, so that a listener that subscribes or sends does not borrow.
        let listeners: Vec<_> = self.inner.listeners.borrow().clone();
        for listener in listeners {
            listener(message);
        }
    }

    /// The page is gone or going to load again (the shell is loaded anew): what
    /// it said, `ready`, is no longer true. Commands wait for the next one.
    pub fn reset(&self) {
        self.inner.ready.set(false);
        self.inner.cut_turns.set(0);
    }

    /// The visit of the last `open`.
    pub fn visit(&self) -> u64 {
        self.inner.intake.borrow().visit()
    }

    /// Whether the page said `ready` and has not been reset since.
    pub fn is_ready(&self) -> bool {
        self.inner.ready.get()
    }

    /// How many commands wait for `ready`.
    pub fn waiting(&self) -> usize {
        self.inner.queue.borrow().len()
    }

    /// How many messages were taken and how many were dropped.
    pub fn counts(&self) -> (u64, u64) {
        let intake = self.inner.intake.borrow();
        (intake.accepted(), intake.dropped())
    }

    /// Why the last message that was dropped was dropped.
    pub fn last_drop(&self) -> Option<ProtocolError> {
        self.inner.intake.borrow().last_drop()
    }

    /// How many commands this link refused to send.
    pub fn refused(&self) -> u64 {
        self.inner.refused.get()
    }

    /// Sends what waited, in order.
    fn flush(&self) {
        // One at a time, so that a transport that sends again keeps the order.
        loop {
            let next = self.inner.queue.borrow_mut().pop_front();
            let Some(waiting) = next else { break };
            self.inner.transport.run(&call(&waiting.json));
        }
    }
}

impl PageLink for Link {
    fn send(&self, command: Command) {
        // A turn of the wheel that waits for the page is a turn of the wheel
        // that nobody made any more.
        if matches!(command, Command::Wheel { .. }) && !self.inner.ready.get() {
            return;
        }
        let written = match &command {
            // Each `open` is a new visit, which the intake raises only if the
            // command could be written: a refused address leaves the article
            // on the screen heard, and what it says is still taken.
            Command::Open {
                address,
                language,
                dir,
                place,
                ..
            } => self.inner.intake.borrow_mut().open(|visit| Command::Open {
                visit,
                address: address.clone(),
                language: language.clone(),
                dir: *dir,
                place: *place,
            }),
            other => other.encode(),
        };
        let json = match written {
            Ok(json) => json,
            Err(error) => {
                self.inner.refused.set(self.inner.refused.get() + 1);
                tracing::warn!(%error, "a command was not sent: the protocol refuses it");
                return;
            }
        };
        if self.inner.ready.get() && self.inner.queue.borrow().is_empty() {
            self.inner.transport.run(&call(&json));
            return;
        }
        let style = matches!(command, Command::Style { .. });
        let mut queue = self.inner.queue.borrow_mut();
        if matches!(command, Command::Open { .. }) {
            // The article that these were for is not the one that comes next;
            // the style is the page's, and stays.
            queue.retain(|waiting| waiting.style);
        }
        if style {
            // A newer sheet replaces the older one: only the last is ever seen.
            queue.retain(|waiting| !waiting.style);
        }
        if queue.len() >= QUEUE_LIMIT {
            self.inner.refused.set(self.inner.refused.get() + 1);
            tracing::warn!("a command was not sent: too many wait for the page");
            return;
        }
        queue.push_back(Waiting { style, json });
        drop(queue);
        // The page may have said `ready` and left the queue with something
        // that a reset kept: nothing waits for a ready that is already here.
        if self.inner.ready.get() {
            self.flush();
        }
    }

    fn subscribe(&self, listener: Box<dyn Fn(&Message)>) {
        self.inner.listeners.borrow_mut().push(Rc::from(listener));
    }
}

/// A link for the tests of the screens: it keeps the commands that were sent,
/// and lets the test say what the page says.
#[cfg(test)]
pub mod fake {
    use super::*;

    /// The page, as a screen's test sees it.
    #[derive(Clone, Default)]
    pub struct FakeLink {
        sent: Rc<RefCell<Vec<Command>>>,
        listeners: Rc<RefCell<Vec<Listener>>>,
    }

    impl FakeLink {
        pub fn new() -> Self {
            Self::default()
        }

        /// The commands that were sent, in order.
        pub fn sent(&self) -> Vec<Command> {
            self.sent.borrow().clone()
        }

        /// The page says `message`.
        pub fn say(&self, message: &Message) {
            let listeners: Vec<_> = self.listeners.borrow().clone();
            for listener in listeners {
                listener(message);
            }
        }
    }

    impl PageLink for FakeLink {
        fn send(&self, command: Command) {
            self.sent.borrow_mut().push(command);
        }

        fn subscribe(&self, listener: Box<dyn Fn(&Message)>) {
            self.listeners.borrow_mut().push(Rc::from(listener));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use lectern_core::reader::protocol::{Dir, FindStep, Goto, MAX_MESSAGE_BYTES};

    use super::*;

    /// A transport that writes what it is given in a list.
    #[derive(Default)]
    struct Recording(RefCell<Vec<String>>);

    impl Transport for Recording {
        fn run(&self, script: &str) {
            self.0.borrow_mut().push(script.to_owned());
        }
    }

    fn link() -> (Link, Rc<Recording>) {
        let transport = Rc::new(Recording::default());
        (
            Link::new(Rc::clone(&transport) as Rc<dyn Transport>),
            transport,
        )
    }

    /// The call as the text of the command that it carries.
    fn unquote(script: &str) -> String {
        script.replace("\\\"", "\"")
    }

    fn open(address: &str) -> Command {
        Command::Open {
            visit: 0,
            address: address.to_owned(),
            language: None,
            dir: Dir::Ltr,
            place: None,
        }
    }

    /// The text of every example of the protocol, by name: the tests of the
    /// core and of the page read the same files.
    fn golden() -> Vec<(String, String)> {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../reader/protocol/golden");
        let mut found: Vec<(String, String)> = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".json"))
            .filter(|entry| entry.file_name().to_string_lossy() != "index.json")
            .map(|entry| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    std::fs::read_to_string(entry.path()).unwrap(),
                )
            })
            .collect();
        found.sort();
        found
    }

    #[test]
    fn every_example_of_the_protocol_becomes_the_message_it_is() {
        let examples = golden();
        let mut messages = 0;
        for (name, text) in &examples {
            // A fresh link for each, on the visit that the message says it is from.
            let (link, _) = link();
            let heard = Rc::new(RefCell::new(Vec::new()));
            let writer = Rc::clone(&heard);
            link.subscribe(Box::new(move |message| {
                writer.borrow_mut().push(message.clone());
            }));
            let expected = Message::decode(text.as_bytes()).ok();
            for _ in 0..expected.as_ref().and_then(Message::visit).unwrap_or(0) {
                link.send(open("lectern://reader/article/1"));
            }
            let taken = link.receive(text.as_bytes());
            if name.starts_with("message-") {
                // The event is the message that the core decodes, the same.
                assert_eq!(taken, expected, "{name}");
                assert!(taken.is_some(), "{name}");
                assert_eq!(heard.borrow().len(), 1, "{name}");
                messages += 1;
            } else {
                // An example of a command is not a message: the page never sends it.
                assert_eq!(taken, None, "{name}");
            }
        }
        assert!(
            messages >= 17,
            "every kind of message of the page: {messages}"
        );
    }

    #[test]
    fn each_open_is_a_new_visit_and_what_an_older_one_says_is_dropped_before_anybody_hears_it() {
        let (link, transport) = link();
        let heard = Rc::new(Cell::new(0));
        let counter = Rc::clone(&heard);
        link.subscribe(Box::new(move |_| counter.set(counter.get() + 1)));
        link.receive(br#"{"v":1,"type":"ready"}"#);
        let said = |visit: u64| {
            format!(
                r#"{{"v":1,"type":"relocate","visit":{visit},"place":0.5,"seen":0.6,"end_in_view":false,"columns":1}}"#
            )
        };
        // Before the first open everything that carries a visit is old.
        assert_eq!(link.receive(said(1).as_bytes()), None);
        link.send(open("lectern://reader/article/1"));
        link.send(open("lectern://reader/article/1"));
        let sent: Vec<String> = transport.0.borrow().iter().map(|s| unquote(s)).collect();
        assert!(
            sent[0].contains(r#""visit":1"#) && sent[1].contains(r#""visit":2"#),
            "{sent:?}"
        );
        assert_eq!(
            link.receive(said(1).as_bytes()),
            None,
            "the first visit is over"
        );
        assert!(link.receive(said(2).as_bytes()).is_some());
        assert_eq!(heard.get(), 2, "the ready and the relocate of now");
    }

    #[test]
    fn an_open_that_is_refused_leaves_the_article_on_the_screen_heard() {
        let (link, _) = link();
        let said = |visit: u64| {
            format!(
                r#"{{"v":1,"type":"relocate","visit":{visit},"place":0.5,"seen":0.6,"end_in_view":false,"columns":1}}"#
            )
        };
        link.send(open("lectern://reader/article/1"));
        link.send(open("https://example.org/not-an-article"));
        assert_eq!(link.refused(), 1);
        assert!(
            link.receive(said(1).as_bytes()).is_some(),
            "the visit did not change"
        );
        assert_eq!(link.receive(said(2).as_bytes()), None);
    }

    #[test]
    fn a_turn_of_the_wheel_waits_for_nobody() {
        let (link, transport) = link();
        let wheel = Command::Wheel {
            x: 1.0,
            y: 2.0,
            dx: 0.0,
            dy: 53.0,
            notch: true,
        };
        link.send(wheel.clone());
        assert_eq!(link.waiting(), 0, "a wheel is not kept for the page");
        link.receive(br#"{"v":1,"type":"ready"}"#);
        assert!(transport.0.borrow().is_empty());
        link.send(wheel);
        assert_eq!(transport.0.borrow().len(), 1);
    }

    #[test]
    fn a_message_that_is_not_valid_is_dropped_and_nothing_else_happens() {
        let (link, transport) = link();
        let heard = Rc::new(Cell::new(0));
        let counter = Rc::clone(&heard);
        link.subscribe(Box::new(move |_| counter.set(counter.get() + 1)));
        for text in [
            &b"not json"[..],
            br#"{"v":1,"type":"nothing-like-it"}"#,
            br#"{"v":2,"type":"ready"}"#,
            br#"{"type":"ready"}"#,
            br#"{"v":1,"type":"relocate","place":2,"seen":3,"end_in_view":false}"#,
            b"\xff\xfe",
            b"[]",
            b"",
        ] {
            assert_eq!(link.receive(text), None);
        }
        assert_eq!(heard.get(), 0);
        assert!(!link.is_ready(), "a bad ready is not a ready");
        assert!(transport.0.borrow().is_empty());
        assert_eq!(link.counts(), (0, 8));
        assert_eq!(link.last_drop(), Some(ProtocolError::Malformed));
    }

    #[test]
    fn a_message_too_big_is_refused_before_it_is_read() {
        let (link, _) = link();
        let big = format!(
            r#"{{"v":1,"type":"error","text":"{}"}}"#,
            "x".repeat(MAX_MESSAGE_BYTES)
        );
        assert_eq!(link.receive(big.as_bytes()), None);
        assert_eq!(link.last_drop(), Some(ProtocolError::TooBig));
        // And a message that is a little too deep for the decoder.
        let deep = format!(
            r#"{{"v":1,"type":"ready","x":{}1{}}}"#,
            "[".repeat(12),
            "]".repeat(12)
        );
        assert_eq!(link.receive(deep.as_bytes()), None);
        assert_eq!(link.last_drop(), Some(ProtocolError::TooDeep));
    }

    #[test]
    fn a_command_before_ready_waits_and_comes_out_in_order() {
        let (link, transport) = link();
        link.send(open("lectern://reader/article/1"));
        link.send(Command::Goto { to: Goto::End });
        link.send(Command::Caret { on: true });
        assert!(transport.0.borrow().is_empty(), "nothing before ready");
        assert_eq!(link.waiting(), 3);

        assert_eq!(
            link.receive(br#"{"v":1,"type":"ready"}"#),
            Some(Message::Ready)
        );
        let sent = transport.0.borrow().clone();
        assert_eq!(sent.len(), 3);
        assert!(
            unquote(&sent[0]).contains(r#""type":"open""#),
            "{}",
            sent[0]
        );
        assert!(
            unquote(&sent[1]).contains(r#""type":"goto""#),
            "{}",
            sent[1]
        );
        assert!(
            unquote(&sent[2]).contains(r#""type":"caret""#),
            "{}",
            sent[2]
        );
        assert_eq!(link.waiting(), 0);

        // After ready a command goes at once.
        link.send(Command::FindClear);
        assert_eq!(transport.0.borrow().len(), 4);
    }

    #[test]
    fn a_reset_makes_the_commands_wait_again_for_the_next_ready() {
        let (link, transport) = link();
        link.receive(br#"{"v":1,"type":"ready"}"#);
        link.reset();
        assert!(!link.is_ready());
        link.send(Command::Caret { on: false });
        assert!(transport.0.borrow().is_empty());
        link.receive(br#"{"v":1,"type":"ready"}"#);
        assert_eq!(transport.0.borrow().len(), 1);
    }

    #[test]
    fn a_new_open_takes_the_commands_of_the_article_before_it_out_of_the_queue() {
        let (link, transport) = link();
        link.send(open("lectern://reader/article/1"));
        link.send(Command::Goto { to: Goto::Next });
        link.send(open("lectern://reader/article/2"));
        link.send(Command::Goto { to: Goto::Start });
        link.receive(br#"{"v":1,"type":"ready"}"#);
        let sent = transport.0.borrow().clone();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert!(unquote(&sent[0]).contains("article/2"));
        assert!(unquote(&sent[1]).contains(r#""type":"goto""#));
    }

    #[test]
    fn the_style_goes_before_the_first_open_and_stays_when_an_open_replaces_another() {
        let (link, transport) = link();
        let style = crate::webview::testing::style;
        link.send(style(":root { --a: 1 }"));
        link.send(open("lectern://reader/article/1"));
        link.send(style(":root { --a: 2 }"));
        link.send(open("lectern://reader/article/2"));
        link.receive(br#"{"v":1,"type":"ready"}"#);
        let sent: Vec<String> = transport.0.borrow().iter().map(|s| unquote(s)).collect();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert!(
            sent[0].contains(r#""type":"style""#) && sent[0].contains("--a: 2"),
            "the newest sheet, first"
        );
        assert!(sent[1].contains("article/2"));
    }

    #[test]
    fn the_queue_is_short_and_what_does_not_fit_is_refused_not_kept() {
        let (link, transport) = link();
        for _ in 0..QUEUE_LIMIT + 5 {
            link.send(Command::FindClear);
        }
        assert_eq!(link.waiting(), QUEUE_LIMIT);
        assert_eq!(link.refused(), 5);
        link.receive(br#"{"v":1,"type":"ready"}"#);
        assert_eq!(transport.0.borrow().len(), QUEUE_LIMIT);
    }

    #[test]
    fn a_command_the_protocol_refuses_is_never_sent() {
        let (link, transport) = link();
        link.receive(br#"{"v":1,"type":"ready"}"#);
        link.send(Command::Find {
            id: 1,
            query: "x".repeat(257),
            step: FindStep::First,
        });
        link.send(open("https://example.org/not-an-article"));
        assert!(transport.0.borrow().is_empty());
        assert_eq!(link.refused(), 2);
    }

    #[test]
    fn a_listener_that_sends_from_inside_keeps_the_order_and_does_not_panic() {
        let (link, transport) = link();
        let inner = link.clone();
        link.subscribe(Box::new(move |message| {
            if *message == Message::Ready {
                inner.send(Command::FindClear);
            }
        }));
        link.send(Command::Caret { on: true });
        link.receive(br#"{"v":1,"type":"ready"}"#);
        let sent = transport.0.borrow().clone();
        assert_eq!(sent.len(), 2);
        assert!(
            unquote(&sent[0]).contains("caret") && unquote(&sent[1]).contains("find-clear"),
            "{sent:?}"
        );
    }

    #[test]
    fn the_json_leaves_as_a_literal_that_the_text_cannot_break_out_of() {
        let hostile = "quote \" backslash \\ line\u{2028}paragraph\u{2029}end </script> ' `${x}` \n\t \u{7f} é";
        let json = Command::Find {
            id: 7,
            query: hostile.to_owned(),
            step: FindStep::Next,
        }
        .encode()
        .unwrap_or_default();
        let script = call(&json);
        assert!(script.starts_with("window.lectern.receive(\""));
        assert!(script.ends_with("\")"));
        let literal = &script["window.lectern.receive(\"".len()..script.len() - 2];
        for bad in ['\u{2028}', '\u{2029}', '\n', '\t', '\u{7f}'] {
            assert!(!script.contains(bad), "{bad:?} leaves as text");
        }
        assert!(literal.contains("\\u2028") && literal.contains("\\u2029"));
        // Every quote of the literal is escaped: reading it back gives the text.
        let mut read = String::new();
        let mut chars = literal.chars();
        while let Some(c) = chars.next() {
            assert_ne!(c, '"', "a bare quote ends the literal");
            if c == '\\' {
                match chars.next() {
                    Some('"') => read.push('"'),
                    Some('\\') => read.push('\\'),
                    Some('u') => {
                        let code: String = chars.by_ref().take(4).collect();
                        read.push(char::from_u32(u32::from_str_radix(&code, 16).unwrap()).unwrap());
                    }
                    other => panic!("an escape that is not ours: {other:?}"),
                }
            } else {
                read.push(c);
            }
        }
        assert_eq!(read, json);
    }

    // --- A turn of the loop, and the flood ---------------------------------------------

    fn relocate(place: f64) -> String {
        format!(
            r#"{{"v":1,"type":"relocate","visit":1,"place":{place},"seen":0.5,"end_in_view":false,"columns":1}}"#
        )
    }

    fn selection(text: &str) -> String {
        format!(
            r#"{{"v":1,"type":"selection","visit":1,"text":"{text}","rects":[],"collapsed":false}}"#
        )
    }

    fn places(turn: &Turn) -> Vec<String> {
        turn.heard
            .iter()
            .map(|message| match message {
                Message::Relocate { place, .. } => format!("relocate {place}"),
                Message::Selection { text, .. } => format!("selection {text}"),
                Message::Ready => "ready".to_owned(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn of_a_burst_the_last_relocate_and_the_last_selection_are_heard_and_the_rest_in_order() {
        let (link, _) = link();
        link.send(open("lectern://reader/article/1"));
        let heard = Rc::new(RefCell::new(0));
        let counter = Rc::clone(&heard);
        link.subscribe(Box::new(move |_| *counter.borrow_mut() += 1));
        let burst: Vec<String> = [
            relocate(0.1),
            selection("a"),
            r#"{"v":1,"type":"ready"}"#.to_owned(),
            relocate(0.2),
            selection("b"),
            relocate(0.3),
        ]
        .to_vec();
        let turn = link.take_turn(&burst, TurnLimits::default());
        assert_eq!(places(&turn), ["ready", "selection b", "relocate 0.3"]);
        assert_eq!(turn.replaced, 3);
        assert_eq!(turn.unread, 0);
        assert!(!turn.flood);
        assert_eq!(*heard.borrow(), 3, "the listeners heard only what was kept");
        assert!(link.is_ready());
    }

    #[test]
    fn what_a_turn_does_not_take_in_is_not_read_and_a_page_that_goes_on_is_a_flood() {
        let (link, _) = link();
        link.send(open("lectern://reader/article/1"));
        let limits = TurnLimits {
            messages: 4,
            flooded_turns: 3,
            ..TurnLimits::default()
        };
        let burst: Vec<String> = (0..10).map(|n| selection(&format!("m{n}"))).collect();
        for expected in [false, false, true] {
            let turn = link.take_turn(&burst, limits);
            assert_eq!(turn.unread, 6);
            assert_eq!(turn.flood, expected);
        }
        // A quiet turn takes the count back to zero.
        let turn = link.take_turn(&[relocate(0.5)], limits);
        assert!(!turn.flood);
        for _ in 0..2 {
            assert!(!link.take_turn(&burst, limits).flood);
        }
        // A new page (the shell loaded again) begins again.
        link.reset();
        assert!(!link.take_turn(&burst, limits).flood);
    }

    #[test]
    fn a_turn_stops_reading_when_its_time_is_spent_but_always_reads_the_first() {
        let (link, _) = link();
        link.send(open("lectern://reader/article/1"));
        let limits = TurnLimits {
            budget: Duration::ZERO,
            ..TurnLimits::default()
        };
        let burst: Vec<String> = (0..5).map(|n| selection(&format!("m{n}"))).collect();
        let turn = link.take_turn(&burst, limits);
        assert_eq!(places(&turn), ["selection m0"]);
        assert_eq!(turn.unread, 4);
    }

    #[test]
    fn a_message_that_is_not_valid_in_a_turn_is_dropped_and_counted() {
        let (link, _) = link();
        link.send(open("lectern://reader/article/1"));
        let turn = link.take_turn(
            &[
                "{".to_owned(),
                relocate(0.2),
                "x".repeat(MAX_MESSAGE_BYTES + 1),
            ],
            TurnLimits::default(),
        );
        assert_eq!(places(&turn), ["relocate 0.2"]);
        assert_eq!(link.counts(), (1, 2));
    }
}
