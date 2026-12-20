// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the tests of the secure view share: a resolver that answers from a
//! script (and, for the real shell, from the folder `reader/`), a bare
//! `WebView` with the scheme and nothing else, and the small things that wait
//! for a state (never for a time: LIC-011).

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use lectern_core::facade::testing::Release;
use lectern_core::facade::{Attempt, FacadeError, ReaderDoor};
use lectern_core::reader::scheme::Response;
use relm4::gtk::{gio, glib};
use relm4::tokio::runtime::{Builder, Handle, Runtime};
use webkit6::prelude::*;
use webkit6::{LoadEvent, NetworkSession, WebContext, WebView};

use super::scheme::{self, Resolver, Scheme};
use crate::testing::display::wait_until;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The runtime that `Attempt::held` needs: the core's, in a test.
pub fn runtime() -> Runtime {
    Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("a runtime")
}

/// The type of a file of `reader/`.
fn media_type(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// A resolver that answers from a script: files in memory first, then the
/// folder `reader/` for `lectern://reader/...` (the real shell), then `404`.
pub struct Scripted {
    runtime: Handle,
    root: PathBuf,
    answers: Mutex<HashMap<String, Result<Response, FacadeError>>>,
    held: Mutex<Vec<String>>,
    released: Mutex<Vec<(String, Release<Response>)>>,
    asked: Mutex<Vec<String>>,
}

impl Scripted {
    pub fn new(runtime: &Runtime) -> Arc<Self> {
        Arc::new(Self {
            runtime: runtime.handle().clone(),
            root: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reader"),
            answers: Mutex::default(),
            held: Mutex::default(),
            released: Mutex::default(),
            asked: Mutex::default(),
        })
    }

    /// `address` answers with `body` of type `mime`.
    pub fn serve(&self, address: &str, mime: &str, body: impl Into<Vec<u8>>) {
        self.serve_with(address, mime, body, &[]);
    }

    pub fn serve_with(
        &self,
        address: &str,
        mime: &str,
        body: impl Into<Vec<u8>>,
        headers: &[(&str, &str)],
    ) {
        let response = Response {
            status: 200,
            mime: mime.to_owned(),
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            body: body.into(),
        };
        lock(&self.answers).insert(address.to_owned(), Ok(response));
    }

    /// `address` is not in memory any more: it is read from `reader/`, or it is a `404`.
    /// `address` answers a `404`, whatever the folder `reader/` holds.
    pub fn missing(&self, address: &str) {
        let response = Response {
            status: 404,
            mime: "text/plain".to_owned(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        lock(&self.answers).insert(address.to_owned(), Ok(response));
    }

    pub fn forget(&self, address: &str) {
        lock(&self.answers).remove(address);
    }

    /// `address` fails with `error`.
    pub fn fail(&self, address: &str, error: FacadeError) {
        lock(&self.answers).insert(address.to_owned(), Err(error));
    }

    /// Every request for an address that starts with `prefix` waits until
    /// [`Self::release_all`].
    pub fn hold(&self, prefix: &str) {
        lock(&self.held).push(prefix.to_owned());
    }

    /// How many held requests wait now.
    pub fn waiting(&self) -> usize {
        lock(&self.released).len()
    }

    /// How many held requests were stopped because their asker is gone.
    pub fn abandoned(&self) -> usize {
        lock(&self.released)
            .iter()
            .filter(|(_, release)| release.is_dropped())
            .count()
    }

    /// Answers every held request with `body`.
    pub fn release_all(&self, mime: &str, body: &[u8]) {
        for (_, release) in lock(&self.released).drain(..) {
            let _ = release.answer(Ok(Response {
                status: 200,
                mime: mime.to_owned(),
                headers: Vec::new(),
                body: body.to_vec(),
            }));
        }
    }

    /// The addresses that were asked, in order.
    pub fn asked(&self) -> Vec<String> {
        lock(&self.asked).clone()
    }

    fn read_disk(&self, address: &str) -> Option<Response> {
        let path = address.strip_prefix("lectern://reader/")?;
        let path = path.split(['?', '#']).next()?;
        let clean = Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        if path.is_empty() || !clean {
            return None;
        }
        let body = std::fs::read(self.root.join(path)).ok()?;
        Some(Response {
            status: 200,
            mime: media_type(path).to_owned(),
            headers: Vec::new(),
            body,
        })
    }
}

fn not_found() -> Response {
    Response {
        status: 404,
        mime: "text/plain".to_owned(),
        headers: Vec::new(),
        body: Vec::new(),
    }
}

impl Resolver for Scripted {
    fn resolve(&self, address: String) -> Attempt<Response> {
        lock(&self.asked).push(address.clone());
        if lock(&self.held)
            .iter()
            .any(|prefix| address.starts_with(prefix))
        {
            let (attempt, release) = Attempt::held(&self.runtime);
            lock(&self.released).push((address, release));
            return attempt;
        }
        if let Some(answer) = lock(&self.answers).get(&address) {
            return Attempt::ready(answer.clone());
        }
        Attempt::ready(Ok(self.read_disk(&address).unwrap_or_else(not_found)))
    }
}

/// A view with the scheme and nothing else: what the tests of the scheme load.
pub struct Bare {
    pub view: WebView,
    pub scheme: Scheme,
    pub context: WebContext,
    _session: NetworkSession,
}

impl Bare {
    pub fn new(resolver: Arc<dyn Resolver>) -> Self {
        Self::with(resolver, NetworkSession::new_ephemeral(), None)
    }

    /// A view on `session`, with the content manager that the caller makes (the
    /// filter, for a test that looks at one layer alone).
    pub fn with(
        resolver: Arc<dyn Resolver>,
        session: NetworkSession,
        manager: Option<&webkit6::UserContentManager>,
    ) -> Self {
        let context = WebContext::new();
        let scheme = scheme::register(&context, resolver);
        let mut builder = WebView::builder()
            .web_context(&context)
            .network_session(&session);
        if let Some(manager) = manager {
            builder = builder.user_content_manager(manager);
        }
        let view = builder.build();
        Self {
            view,
            scheme,
            context,
            _session: session,
        }
    }

    /// Loads `address` and waits until it finished.
    pub fn load(&self, address: &str) {
        let done = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = std::rc::Rc::clone(&done);
        let id = self.view.connect_load_changed(move |_, event| {
            if event == LoadEvent::Finished {
                flag.set(true);
            }
        });
        self.view.load_uri(address);
        wait_until("the page to load", || done.get());
        self.view.disconnect(id);
    }
}

/// Runs `script` in the world `world` (`None` is the page's own) and waits for
/// what it returns, as text.
pub fn eval(view: &WebView, script: &str, world: Option<&str>) -> String {
    let out = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    let sink = std::rc::Rc::clone(&out);
    view.evaluate_javascript(script, world, None, gio::Cancellable::NONE, move |result| {
        *sink.borrow_mut() = Some(match result {
            Ok(value) => value.to_str().to_string(),
            Err(error) => format!("error: {error}"),
        });
    });
    wait_until("a script to answer", || out.borrow().is_some());
    let answer = out.borrow().clone().unwrap_or_default();
    answer
}

/// Waits until `script`, run in the page's world, is not `undefined`, and gives it.
pub fn eventually(view: &WebView, script: &str) -> String {
    let mut last = String::new();
    wait_until(script, || {
        last = eval(view, script, None);
        last != "undefined" && last != "null" && !last.starts_with("error")
    });
    last
}

pub fn bytes(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

/// A PNG of one pixel.
pub fn pixel() -> Vec<u8> {
    glib::base64_decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")
}

/// The `style` command of the protocol's own example, with the sheet `css`.
pub fn style(css: &str) -> lectern_core::reader::protocol::Command {
    use lectern_core::reader::protocol::Command;
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reader/protocol/golden");
    let text = std::fs::read_to_string(folder.join("command-style.json")).expect("the example");
    match Command::decode(text.as_bytes()).expect("a command") {
        Command::Style { attrs, .. } => Command::Style {
            css: css.to_owned(),
            attrs,
        },
        other => panic!("not a style: {other:?}"),
    }
}

/// What answers `lectern://` in the tests: the shell and its scripts and sheets
/// come from the folder `reader/` of the repository (the core of a test has no
/// package folder), and the article, the images and the fonts from the core.
pub struct Front {
    files: Arc<crate::webview::testing::Scripted>,
    core: Arc<dyn ReaderDoor>,
    /// The addresses of the articles that the page asked for, in order.
    asked: Asked,
    _runtime: relm4::tokio::runtime::Runtime,
}

/// The addresses of the fonts that the pages of this process asked for.
static FONTS_ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The fonts that the pages of this process asked of the core, by address.
pub fn fonts_asked() -> Vec<String> {
    lock(&FONTS_ASKED).clone()
}

/// What the page asked of the core: the articles, by address.
pub type Asked = Arc<std::sync::Mutex<Vec<String>>>;

impl Front {
    pub fn new(core: &lectern_core::facade::AppCore, asked: Asked) -> Self {
        let runtime = crate::webview::testing::runtime();
        Self {
            files: crate::webview::testing::Scripted::new(&runtime),
            core: Arc::new(core.clone()),
            asked,
            _runtime: runtime,
        }
    }
}

impl crate::webview::scheme::Resolver for Front {
    fn resolve(
        &self,
        address: String,
    ) -> lectern_core::facade::Attempt<lectern_core::reader::scheme::Response> {
        use lectern_core::reader::scheme::Route;
        match Route::parse(&address) {
            Ok(Route::Article(_)) => {
                self.asked.lock().expect("a lock").push(address.clone());
                self.core.resolve(address)
            }
            Ok(Route::Font(_)) => {
                lock(&FONTS_ASKED).push(address.clone());
                self.core.resolve(address)
            }
            Ok(Route::Image(_)) => self.core.resolve(address),
            _ => self.files.resolve(address),
        }
    }
}
