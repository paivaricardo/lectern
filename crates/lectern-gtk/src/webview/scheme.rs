// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `lectern://` scheme in the `WebContext`: WebKit asks, the core answers
//! (TAR-100, part 1; `plans/TAR-083.md`, part 2 and "The final table").
//!
//! - **What is registered.** The scheme is secure and CORS-enabled, never
//!   `no_access` (the page would have no origin) and never `empty_document` (it
//!   would not load): they say what the scheme is, nothing more.
//! - **Who works.** The handler runs on the thread of the interface and does
//!   almost nothing there: it asks the [`Resolver`] (the core's `resolve`, whose
//!   work begins on the core's own runtime) and waits for the answer as a
//!   future of the main loop, so 200 images in flight are 200 futures and no
//!   thread of the interface is held. The core decides everything about an
//!   answer (the type, the status, the headers: the narrow CSP, `nosniff`,
//!   `Cross-Origin-Resource-Policy`) and the handler puts it on the wire as it
//!   is.
//! - **What goes wrong.** What is not there, and what is not a route, the core
//!   answers as a `404` response itself. When the core itself fails (closed,
//!   not built, a file that cannot be read) there is no answer to give: the
//!   request is failed, the page sees a network error and learns nothing of the
//!   cause, and the log has the kind of error and no address. Only a read
//!   (`GET`, `HEAD`) is answered; the rest is a `405`.
//! - **Who leaves.** A [`Scheme`] stops what is in flight when it is dropped
//!   (the view is gone: nobody reads the answers), and an answer that arrives
//!   for a page that has gone is given to WebKit, which drops it, with no panic.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use lectern_core::facade::{Attempt, FacadeError, ReaderDoor};
use lectern_core::reader::scheme::Response;
use lectern_core::reader::ReaderError;
use relm4::gtk::{gio, glib};
use webkit6::{soup, URISchemeRequest, URISchemeResponse, WebContext};

/// The name of the scheme, as the page writes it before `://`.
pub const NAME: &str = "lectern";

/// Whoever answers for the reader: the core in the app, a script in a test.
pub trait Resolver: Send + Sync {
    /// The answer for `address`: an address of the scheme as WebKit gave it.
    /// The work must not run on the thread that asks.
    fn resolve(&self, address: String) -> Attempt<Response>;
}

/// The core's door, as a [`Resolver`].
pub struct Door(pub Arc<dyn ReaderDoor>);

impl Resolver for Door {
    fn resolve(&self, address: String) -> Attempt<Response> {
        self.0.resolve(address)
    }
}

/// What goes to WebKit for one request, before it is in WebKit's own types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    /// Both the content type of the response and its `Content-Type` header.
    pub mime: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The headers of an answer that is ours and not the core's: the page may not
/// sniff a body that is not there.
const OUR_HEADERS: [(&str, &str); 2] = [
    ("X-Content-Type-Options", "nosniff"),
    ("Content-Security-Policy", "default-src 'none'"),
];

impl Reply {
    /// A status with no body and no word.
    fn bare(status: u16) -> Self {
        Self {
            status,
            mime: "text/plain; charset=utf-8".to_owned(),
            headers: OUR_HEADERS
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            body: Vec::new(),
        }
    }
}

/// The words of a status for the line of the answer.
fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        304 => "Not Modified",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

/// A header that can be written on a line: the core's own are fine, and this
/// is the last wall if one ever has a line break.
fn writable(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        && !value.bytes().any(|byte| matches!(byte, b'\r' | b'\n' | 0))
}

/// What to do for what the core said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Answer with this.
    Reply(Reply),
    /// The core failed: fail the request. Nothing is said to the page.
    Fail,
}

/// What to do for what the core said.
pub fn answer(result: Result<Response, FacadeError>) -> Answer {
    match result {
        Ok(response) => {
            if !(200..=599).contains(&response.status) || !writable("Content-Type", &response.mime)
            {
                return Answer::Fail;
            }
            Answer::Reply(Reply {
                status: response.status,
                mime: response.mime,
                headers: response
                    .headers
                    .into_iter()
                    .filter(|(name, value)| writable(name, value))
                    .collect(),
                body: response.body,
            })
        }
        // The core answers a 404 for what is not a route; this is the old
        // answer of the contract, and it is still a 404.
        Err(FacadeError::Reader(ReaderError::Address)) => Answer::Reply(Reply::bare(404)),
        Err(_) => Answer::Fail,
    }
}

/// Whether the method is a read: only a read is answered.
fn is_read(method: Option<&str>) -> bool {
    method.is_none_or(|method| {
        method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD")
    })
}

/// Puts `reply` in `request`.
fn finish(request: &URISchemeRequest, reply: Reply) {
    let length = i64::try_from(reply.body.len()).unwrap_or(-1);
    // The bytes that the core gave are the ones that WebKit reads: no copy.
    let bytes = glib::Bytes::from_owned(reply.body);
    let stream = gio::MemoryInputStream::from_bytes(&bytes);
    let response = URISchemeResponse::new(&stream, length);
    response.set_content_type(&reply.mime);
    // `set_content_type` alone is not seen by `fetch`: the header goes too
    // (`plans/TAR-083.md`, part 2, question 5).
    let headers = soup::MessageHeaders::new(soup::MessageHeadersType::Response);
    headers.append("Content-Type", &reply.mime);
    for (name, value) in &reply.headers {
        headers.append(name, value);
    }
    response.set_http_headers(headers);
    response.set_status(u32::from(reply.status), Some(reason(reply.status)));
    request.finish_with_response(&response);
}

type Pending = Rc<RefCell<HashMap<u64, glib::JoinHandle<()>>>>;

/// The scheme in a context, and what it has in flight.
pub struct Scheme {
    pending: Pending,
}

impl Scheme {
    /// How many requests wait for the core.
    pub fn in_flight(&self) -> usize {
        self.pending.borrow().len()
    }
}

impl Drop for Scheme {
    fn drop(&mut self) {
        // Their futures own the attempts: dropping them stops the queries.
        for (_, handle) in self.pending.borrow_mut().drain() {
            handle.abort();
        }
    }
}

/// Registers `lectern` in `context`, answered by `resolver`.
pub fn register(context: &WebContext, resolver: Arc<dyn Resolver>) -> Scheme {
    if let Some(security) = context.security_manager() {
        security.register_uri_scheme_as_secure(NAME);
        security.register_uri_scheme_as_cors_enabled(NAME);
    }
    let pending: Pending = Rc::default();
    let counter = Rc::new(Cell::new(0_u64));
    let table = Rc::clone(&pending);
    context.register_uri_scheme(NAME, move |request| {
        let method = request.http_method();
        if !is_read(method.as_deref()) {
            finish(request, Reply::bare(405));
            return;
        }
        let Some(address) = request.uri().map(|uri| uri.to_string()) else {
            finish(request, Reply::bare(404));
            return;
        };
        let id = counter.get();
        counter.set(id + 1);
        let attempt = resolver.resolve(address);
        let request = request.clone();
        let done = Rc::clone(&table);
        let handle = glib::MainContext::default().spawn_local(async move {
            let result = attempt.await;
            match &result {
                Err(error) if !matches!(error, FacadeError::Reader(ReaderError::Address)) => {
                    // The kind of the error: it holds no address.
                    tracing::warn!(%error, "the reader could not answer a request");
                }
                _ => {}
            }
            match answer(result) {
                Answer::Reply(reply) => finish(&request, reply),
                Answer::Fail => request.finish_error(&mut glib::Error::new(
                    gio::IOErrorEnum::Failed,
                    "the reader could not answer",
                )),
            }
            done.borrow_mut().remove(&id);
        });
        table.borrow_mut().insert(id, handle);
    });
    Scheme { pending }
}

#[cfg(test)]
mod tests {
    use relm4::gtk;

    use super::*;
    use crate::testing::display::wait_until;
    use crate::webview::testing::{bytes, eval, eventually, pixel, runtime, Bare, Scripted};

    fn response(status: u16, mime: &str) -> Response {
        Response {
            status,
            mime: mime.to_owned(),
            headers: vec![
                ("X-Content-Type-Options".to_owned(), "nosniff".to_owned()),
                (
                    "Cross-Origin-Resource-Policy".to_owned(),
                    "same-origin".to_owned(),
                ),
            ],
            body: b"body".to_vec(),
        }
    }

    fn reply_of(result: Result<Response, FacadeError>) -> Option<Reply> {
        match answer(result) {
            Answer::Reply(reply) => Some(reply),
            Answer::Fail => None,
        }
    }

    #[test]
    fn what_the_core_answers_goes_to_the_page_as_it_is() {
        let shown = reply_of(Ok(response(200, "text/javascript"))).expect("a reply");
        assert_eq!(shown.status, 200);
        assert_eq!(shown.mime, "text/javascript");
        assert_eq!(shown.body, b"body");
        assert_eq!(shown.headers.len(), 2);
        // A 404 of the core is an answer, with the headers it gave.
        let missing = reply_of(Ok(response(404, "text/plain"))).expect("a reply");
        assert_eq!(missing.status, 404);
    }

    #[test]
    fn a_core_that_fails_fails_the_request_and_one_that_says_address_is_a_404() {
        let not_there = reply_of(Err(FacadeError::Reader(ReaderError::Address))).expect("a 404");
        assert_eq!(not_there.status, 404);
        assert!(not_there.body.is_empty());
        for error in [
            FacadeError::Closed,
            FacadeError::Reader(ReaderError::NotBuilt),
            FacadeError::Reader(ReaderError::Page),
            FacadeError::Io(std::io::ErrorKind::NotFound),
        ] {
            assert_eq!(answer(Err(error)), Answer::Fail);
        }
    }

    #[test]
    fn an_answer_that_cannot_be_written_fails_and_a_bad_header_is_left_out() {
        for bad in [
            response(99, "text/html"),
            response(600, "text/html"),
            response(200, "text/html\r\nX: y"),
        ] {
            assert_eq!(answer(Ok(bad)), Answer::Fail);
        }
        let mut with_bad_header = response(200, "text/html");
        with_bad_header
            .headers
            .push(("X-Bad".to_owned(), "a\r\nSet-Cookie: x=1".to_owned()));
        with_bad_header
            .headers
            .push(("Bad Name".to_owned(), "x".to_owned()));
        let shown = reply_of(Ok(with_bad_header)).expect("a reply");
        assert_eq!(shown.status, 200);
        assert_eq!(shown.headers.len(), 2, "the two good ones stay");
    }

    #[test]
    fn only_a_read_is_answered() {
        assert!(is_read(None) && is_read(Some("GET")) && is_read(Some("head")));
        assert!(!is_read(Some("POST")) && !is_read(Some("PUT")) && !is_read(Some("DELETE")));
    }

    #[gtk::test]
    fn the_scheme_is_secure_and_cors_enabled_and_never_the_two_that_break_the_page() {
        let runtime = runtime();
        let bare = Bare::new(Scripted::new(&runtime));
        let security = bare.context.security_manager().expect("a security manager");
        assert!(security.uri_scheme_is_secure("lectern"));
        assert!(security.uri_scheme_is_cors_enabled("lectern"));
        assert!(!security.uri_scheme_is_no_access("lectern"));
        assert!(!security.uri_scheme_is_empty_document("lectern"));
    }

    #[gtk::test]
    fn a_module_arrives_with_its_type_an_image_with_its_pixels_and_a_missing_thing_is_a_404() {
        let runtime = runtime();
        let resolver = Scripted::new(&runtime);
        resolver.serve(
            "lectern://reader/m.js",
            "text/javascript",
            bytes("export const x = 41;"),
        );
        resolver.serve_with(
            "lectern://reader/p.html",
            "text/html; charset=utf-8",
            bytes(
                r#"<!doctype html><meta charset=utf-8><script type=module>
                import { x } from 'lectern://reader/m.js';
                window.r = { x: x + 1 };
                const a = await fetch('lectern://reader/m.js');
                r.type = a.headers.get('content-type'); r.nosniff = a.headers.get('x-content-type-options');
                const b = await fetch('lectern://reader/nothing.js');
                r.missing = b.status; r.empty = (await b.text()).length;
                const c = await fetch('lectern://reader/m.js', { method: 'POST' });
                r.post = c.status;
                window.done = true;
                </script><img id=i src="lectern://image/aa">"#,
            ),
            &[("X-Content-Type-Options", "nosniff")],
        );
        resolver.serve("lectern://image/aa", "image/png", pixel());
        let bare = Bare::new(Arc::clone(&resolver) as Arc<dyn Resolver>);
        bare.load("lectern://reader/p.html");
        assert_eq!(eventually(&bare.view, "window.done"), "true");
        assert_eq!(
            eval(&bare.view, "String(r.x)", None),
            "42",
            "the module ran"
        );
        assert!(eval(&bare.view, "r.type", None).starts_with("text/javascript"));
        assert_eq!(eval(&bare.view, "r.missing + ':' + r.empty", None), "404:0");
        assert_eq!(eval(&bare.view, "String(r.post)", None), "405");
        wait_until("the image", || {
            eval(
                &bare.view,
                "String(document.getElementById('i').naturalWidth)",
                None,
            ) == "1"
        });
        // The page's own request for the asset that has no answer is not an error of ours.
        assert!(resolver
            .asked()
            .iter()
            .any(|asked| asked == "lectern://image/aa"));
    }

    #[gtk::test]
    fn the_core_failing_is_a_failed_request_and_not_a_hang() {
        let runtime = runtime();
        let resolver = Scripted::new(&runtime);
        resolver.serve(
            "lectern://reader/p.html",
            "text/html",
            bytes("<script>Promise.all(['a', 'b', 'c'].map(n => fetch('lectern://reader/' + n).then(r => r.status, () => 'failed'))).then(s => { window.s = s.join(','); });</script>"),
        );
        resolver.fail(
            "lectern://reader/a",
            FacadeError::Reader(ReaderError::Address),
        );
        resolver.fail("lectern://reader/b", FacadeError::Closed);
        resolver.fail(
            "lectern://reader/c",
            FacadeError::Reader(ReaderError::NotBuilt),
        );
        let bare = Bare::new(resolver);
        bare.load("lectern://reader/p.html");
        assert_eq!(eventually(&bare.view, "window.s"), "404,failed,failed");
    }

    #[gtk::test]
    fn a_request_whose_page_has_gone_is_stopped_and_its_answer_is_not_a_panic() {
        let runtime = runtime();
        let resolver = Scripted::new(&runtime);
        resolver.serve(
            "lectern://reader/p.html",
            "text/html",
            bytes("<script>fetch('lectern://slow/one').catch(() => {}); window.started = true;</script>"),
        );
        resolver.hold("lectern://slow/");
        let bare = Bare::new(Arc::clone(&resolver) as Arc<dyn Resolver>);
        bare.load("lectern://reader/p.html");
        wait_until("the request to reach the core", || resolver.waiting() == 1);
        assert_eq!(bare.scheme.in_flight(), 1);
        // The page goes: the scheme is let go with the view.
        let Bare {
            view,
            scheme,
            context,
            ..
        } = bare;
        drop(scheme);
        wait_until("the core to be told nobody waits", || {
            resolver.abandoned() == 1
        });
        // The answer comes late: nothing waits for it, nothing breaks.
        resolver.release_all("text/plain", b"late");
        drop(view);
        drop(context);
        crate::testing::display::settle();
    }

    #[gtk::test]
    fn the_window_does_not_stop_with_two_hundred_requests_on_the_way() {
        let runtime = runtime();
        let resolver = Scripted::new(&runtime);
        resolver.serve(
            "lectern://reader/p.html",
            "text/html",
            bytes(
                "<script>window.ticks = 0; setInterval(() => { window.ticks++; }, 5);
                 window.answered = 0;
                 for (let i = 0; i < 200; i++) fetch('lectern://image/' + i).then(() => { window.answered++; }, () => { window.answered++; });
                 </script>",
            ),
        );
        resolver.hold("lectern://image/");
        let bare = Bare::new(Arc::clone(&resolver) as Arc<dyn Resolver>);
        bare.load("lectern://reader/p.html");
        wait_until("the two hundred to reach the core", || {
            resolver.waiting() == 200
        });
        assert_eq!(bare.scheme.in_flight(), 200);
        // The counter of the page goes on, and so does this main loop: a
        // request does not hold either.
        let before: i64 = eval(&bare.view, "String(window.ticks)", None)
            .parse()
            .unwrap_or(-1);
        wait_until("the counter to go on", || {
            eval(&bare.view, "String(window.ticks)", None)
                .parse::<i64>()
                .unwrap_or(-1)
                > before + 3
        });
        resolver.release_all("image/png", &pixel());
        wait_until("the answers", || {
            eval(&bare.view, "String(window.answered)", None) == "200"
        });
        wait_until("the table to empty", || bare.scheme.in_flight() == 0);
    }
}
