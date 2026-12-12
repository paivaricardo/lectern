// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the tests of any module of the core share: the capture of the log.
//! `library/testing.rs` has what the tests of the library share, and
//! `instapaper/client.rs` what those of the API do.

use std::fmt::Debug;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tracing::field::{Field, Visit};
use tracing::subscriber::{self, DefaultGuard, NoSubscriber};
use tracing::{span, Dispatch, Event, Metadata, Subscriber};

/// Captures what this crate logs on this thread, from
/// [`start`](Self::start) until it is dropped.
pub struct LogCapture {
    log: Log,
    _default: DefaultGuard,
    _second: Dispatch,
}

impl LogCapture {
    pub fn start() -> Self {
        // With one dispatcher registered, tracing works out whether a callsite
        // is wanted from the default of the thread that reaches it first: a
        // test running in parallel, with none, would make it "never" for every
        // thread. A second registered dispatcher makes tracing ask each
        // registered one instead, the capture included (LIC-007).
        let second = Dispatch::new(NoSubscriber::default());
        let log = Log::default();
        Self {
            _default: subscriber::set_default(log.clone()),
            log,
            _second: second,
        }
    }

    /// The fields of every event and span so far, as text: a line for each
    /// one, such as `message=the server refused status=503`.
    pub fn text(&self) -> String {
        self.log.text().clone()
    }
}

/// Runs `f`, and returns its answer with what it logged on this thread.
pub fn logged<T>(f: impl FnOnce() -> T) -> (T, String) {
    let log = LogCapture::start();
    let answer = f();
    (answer, log.text())
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<String>>);

impl Log {
    fn text(&self) -> MutexGuard<'_, String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds the line of one event or span, unless it has no fields.
    fn line(&self, record: impl FnOnce(&mut Fields)) {
        let mut fields = Fields::default();
        record(&mut fields);
        if !fields.0.is_empty() {
            let mut text = self.text();
            text.push_str(&fields.0.join(" "));
            text.push('\n');
        }
    }
}

#[derive(Default)]
struct Fields(Vec<String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0.push(format!("{field}={value:?}"));
    }
}

impl Subscriber for Log {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("lectern_core")
    }

    fn new_span(&self, span: &span::Attributes<'_>) -> span::Id {
        self.line(|fields| span.record(fields));
        span::Id::from_u64(1)
    }

    fn record(&self, _: &span::Id, values: &span::Record<'_>) {
        self.line(|fields| values.record(fields));
    }

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        self.line(|fields| event.record(fields));
    }

    fn enter(&self, _: &span::Id) {}

    fn exit(&self, _: &span::Id) {}
}
