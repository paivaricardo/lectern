// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The bench of the JavaScript of the reader (TAR-089): every
//! `reader/tests/*.test.js` runs in a `WebView` with no screen, which is the
//! engine of the app, and a failure of one fails this test, with the file and
//! the line. No Node: the page is served from the disk through a scheme of the
//! test (`lectern://reader/...`, read only), and the result comes back through
//! a script message handler.
//!
//! One process and one network session for all the files, one `WebView` for
//! each file (nothing of one is left for the next). `reader/tests/README.md`
//! says how to write a file; `reader/tests/support.js` is what it imports.

// A test stops loudly, as `clippy.toml` allows in the unit tests.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{gio, glib};
use gtk4 as gtk;
use webkit6::{
    prelude::*, soup, NetworkSession, URISchemeResponse, UserContentManager, WebContext, WebView,
};

/// The most that one file may take, from loading it to its last result. It is
/// a bound against a hang and never what makes a file pass: the file ends when
/// it says so. A test of the file that does not end in its own 10 seconds
/// fails by itself, well before this.
/// The size of the window of every file: what the page measures as `innerWidth`
/// and `innerHeight`.
const WINDOW_WIDTH: i32 = 800;
const WINDOW_HEIGHT: i32 = 600;

const FILE_LIMIT: Duration = Duration::from_secs(120);

// --- What the page may read ---------------------------------------------------

/// The files of the page: the folder `reader/` on the disk, read only, and some
/// files that a test puts in memory in front of it.
struct Source {
    root: PathBuf,
    memory: HashMap<String, Vec<u8>>,
}

impl Source {
    fn reader() -> Self {
        Self {
            root: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reader"),
            memory: HashMap::new(),
        }
    }

    /// The bytes of `path`, a path inside the folder with no `..`, no empty
    /// part and no backslash; or `None`.
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let clean = Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        if path.is_empty() || !clean || path.contains(['\\', '\0']) || path.contains("//") {
            return None;
        }
        self.memory
            .get(path)
            .cloned()
            .or_else(|| fs::read(self.root.join(path)).ok())
    }

    /// The tests of the folder, by name.
    fn test_files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.root.join("tests"))
            .expect("reader/tests exists")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.ends_with(".test.js"))
            .collect();
        names.sort();
        names
    }
}

/// The policy of the document of an article (`reader::csp`, from `plans/TAR-083.md`,
/// part 3): the page of an article runs no script and reaches nothing.
const ARTICLE_POLICY: &str = "default-src 'none'; img-src lectern://image/; \
    font-src lectern://fonts/; base-uri 'none'; form-action 'none'";

/// The page that runs one file: it only calls `runFile` of the bench.
const RUN_PAGE: &str = r#"<!doctype html>
<meta charset="utf-8">
<title>bench</title>
<script type="module">
const query = new URLSearchParams(location.search);
const file = query.get('file');
const tell = (fields) => webkit.messageHandlers.bench.postMessage(new URLSearchParams(fields).toString());
try {
    const { runFile } = await import('../tests/support.js');
    await runFile(file, { timeoutMs: Number(query.get('timeout')) || undefined });
} catch (error) {
    // The bench itself did not load: say so, or the host would wait for it.
    tell({ kind: 'fatal', file, message: `the bench did not run: ${error}` });
    tell({ kind: 'finished', file, count: 0 });
}
</script>
"#;

fn media_type(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        Some("md" | "txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn answer(source: &Source, request: &webkit6::URISchemeRequest) {
    let uri = request.uri().map_or_default(|uri| uri.to_string());
    let path = uri
        .strip_prefix("lectern://reader/")
        .map(|rest| rest.split(['?', '#']).next().unwrap_or(""));
    // An article is served as the app serves one: at `lectern://reader/article/<id>`,
    // from `reader/tests/articles/<id>.html`, with the policy of an article.
    let article = path
        .and_then(|path| path.strip_prefix("article/"))
        .filter(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()));
    let found = match (path, article) {
        (Some("_bench/run.html"), _) => Some(RUN_PAGE.as_bytes().to_vec()),
        (_, Some(id)) => source.read(&format!("tests/articles/{id}.html")),
        (Some(path), None) if !path.starts_with("article/") => source.read(path),
        _ => None,
    };
    let (status, body, kind) = match (path, found) {
        (Some(_), Some(body)) if article.is_some() => (200, body, media_type(".html")),
        (Some(path), Some(body)) => (200, body, media_type(path)),
        _ => (404, b"not found".to_vec(), "text/plain"),
    };
    let length = i64::try_from(body.len()).unwrap_or(0);
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(body));
    let response = URISchemeResponse::new(&stream, length);
    response.set_content_type(kind);
    response.set_status(status, None);
    if status == 200 && article.is_some() {
        let headers = soup::MessageHeaders::new(soup::MessageHeadersType::Response);
        headers.append("Content-Security-Policy", ARTICLE_POLICY);
        headers.append("X-Content-Type-Options", "nosniff");
        response.set_http_headers(headers);
    }
    request.finish_with_response(&response);
}

// --- What the page says --------------------------------------------------------

#[derive(Debug, Default)]
struct Report {
    file: String,
    /// `(test, ok, where, message)`
    results: Vec<(String, bool, String, String)>,
    /// The file as a whole failed: it did not load, threw outside a test, or the
    /// web process went away.
    fatal: Vec<(String, String)>,
    logs: Vec<String>,
    finished: bool,
}

impl Report {
    fn ok(&self) -> bool {
        self.finished && self.fatal.is_empty() && self.results.iter().all(|r| r.1)
    }

    fn take(&mut self, message: &str) {
        let fields: HashMap<String, String> = url::form_urlencoded::parse(message.as_bytes())
            .into_owned()
            .collect();
        let get = |key: &str| fields.get(key).cloned().unwrap_or_default();
        match get("kind").as_str() {
            "result" => {
                self.results
                    .push((get("name"), get("ok") == "1", get("where"), get("message")));
            }
            "fatal" => self.fatal.push((get("where"), get("message"))),
            "log" => self.logs.push(get("text")),
            "finished" => self.finished = true,
            other => self
                .fatal
                .push((String::new(), format!("the page said {other:?}"))),
        }
    }

    /// `file:line` of what failed, or only the file when the page did not say.
    fn at(&self, place: &str) -> String {
        if place.is_empty() {
            self.file.clone()
        } else {
            place.to_owned()
        }
    }

    /// One line for the file, and under it each failure, as `file:line: ...`.
    fn print(&self, seconds: f64, out: &mut String) {
        let failed = self.results.iter().filter(|r| !r.1).count();
        let state = if self.ok() { "ok    " } else { "FAILED" };
        let _ = writeln!(
            out,
            "{state} {:<32} {:>3} tests, {failed} failed, {seconds:.2} s",
            self.file,
            self.results.len()
        );
        for (name, ok, place, message) in &self.results {
            if !ok {
                let _ = writeln!(out, "    {}: {name}: {message}", self.at(place));
            }
        }
        for (place, message) in &self.fatal {
            let _ = writeln!(out, "    {}: the file failed: {message}", self.at(place));
        }
        if !self.finished {
            let _ = writeln!(out, "    {}: it did not report in time", self.file);
        }
        if !self.ok() {
            for line in &self.logs {
                let _ = writeln!(out, "    console: {line}");
            }
        }
    }
}

// --- The bench -------------------------------------------------------------------

/// Turns the main loop until `done` is true or `limit` has passed; whether it
/// is. It wakes on every event of the loop, and the `limit` is a source of the
/// loop too: nothing here sleeps.
fn turn_until(done: impl Fn() -> bool, limit: Duration) -> bool {
    let context = glib::MainContext::default();
    let expired = Rc::new(Cell::new(false));
    let flag = expired.clone();
    let source = glib::timeout_add_local_once(limit, move || flag.set(true));
    while !done() && !expired.get() {
        context.iteration(true);
    }
    if done() {
        source.remove();
    }
    done()
}

/// Runs each file in a view of its own, one after the other, and gives the
/// reports with the seconds each took. `query` is added to the page's address.
fn run_bench(source: Source, files: &[String], query: &str) -> Vec<(Report, f64)> {
    let source = Rc::new(source);
    let session = NetworkSession::new_ephemeral();
    let context = WebContext::new();
    let served = source.clone();
    context.register_uri_scheme("lectern", move |request| answer(&served, request));

    let mut reports = Vec::new();
    for file in files {
        let started = Instant::now();
        let report = Rc::new(RefCell::new(Report {
            file: file.clone(),
            ..Report::default()
        }));
        let messages = UserContentManager::new();
        assert!(messages.register_script_message_handler("bench", None));
        let sink = report.clone();
        messages.connect_script_message_received(Some("bench"), move |_, value| {
            sink.borrow_mut().take(&value.to_str());
        });
        let view = WebView::builder()
            .web_context(&context)
            .network_session(&session)
            .user_content_manager(&messages)
            .build();
        // In a window of the size the reader has, as in the app: with none, the
        // page has no size, and `requestAnimationFrame` and `ResizeObserver` do
        // not run (a file took 7.2 s for what takes 0.16 s with one).
        let window = gtk::Window::builder()
            .default_width(WINDOW_WIDTH)
            .default_height(WINDOW_HEIGHT)
            .child(&view)
            .build();
        window.present();
        let sink = report.clone();
        view.connect_web_process_terminated(move |_, why| {
            let mut report = sink.borrow_mut();
            report
                .fatal
                .push((String::new(), format!("the web process ended: {why:?}")));
            report.finished = true;
        });
        let sink = report.clone();
        view.connect_load_failed(move |_, _, uri, error| {
            let mut report = sink.borrow_mut();
            report
                .fatal
                .push((String::new(), format!("could not load {uri}: {error}")));
            report.finished = true;
            true
        });
        view.load_uri(&format!(
            "lectern://reader/_bench/run.html?file={file}{query}"
        ));
        let watched = report.clone();
        turn_until(|| watched.borrow().finished, FILE_LIMIT);
        messages.unregister_script_message_handler("bench", None);
        window.destroy();
        drop(view);
        let report = report.take();
        reports.push((report, started.elapsed().as_secs_f64()));
    }
    reports
}

fn summary(reports: &[(Report, f64)]) -> String {
    let mut out = String::new();
    for (report, seconds) in reports {
        report.print(*seconds, &mut out);
    }
    out
}

/// Every test of the page passes. This is the one that matters: one line for
/// each file, and a failure names the file and the line of its `assert`.
#[gtk::test]
fn every_javascript_test_of_the_page_passes() {
    let source = Source::reader();
    let files = source.test_files();
    assert!(!files.is_empty(), "reader/tests has no *.test.js");
    let started = Instant::now();
    let reports = run_bench(source, &files, "");
    let text = summary(&reports);
    println!(
        "\n{text}{} files in {:.2} s",
        files.len(),
        started.elapsed().as_secs_f64()
    );
    assert!(reports.iter().all(|(report, _)| report.ok()), "\n{text}");
}

/// The other half of the proof of the bench: a file that fails fails the run,
/// whatever the way, and says where. The files are in memory.
#[gtk::test]
fn a_failing_file_fails_the_bench_and_names_its_line() {
    let mut source = Source::reader();
    let mut put = |name: &str, text: &str| {
        source
            .memory
            .insert(format!("tests/{name}"), text.as_bytes().to_vec());
    };
    put(
        "false.test.js",
        "import { test, assert } from './support.js';\n\
         test('fine', () => assert(true));\n\
         test('breaks', () => {\n    assert(false, 'on purpose');\n});\n",
    );
    put(
        "throws.test.js",
        "import { test } from './support.js';\n\nthrow new Error('at load');\n",
    );
    put(
        "syntax.test.js",
        "import { test } from './support.js';\ntest('x', ( => {});\n",
    );
    put("missing.test.js", "import './nowhere.js';\n");
    put("empty.test.js", "// no test in here\n");
    put(
        "never.test.js",
        "import { test } from './support.js';\ntest('hangs', () => new Promise(() => {}));\n",
    );
    put(
        "late.test.js",
        "import { test } from './support.js';\n\
         test('rejects later', () => { Promise.reject(new Error('nobody caught it')); });\n",
    );
    put(
        "twice.test.js",
        "import { test } from './support.js';\n\
         test('calls done twice', (done) => { done(); done(); });\n",
    );
    put(
        "unawaited.test.js",
        "import { test, assert } from './support.js';\n\
         test('last', () => { setTimeout(() => assert(false, 'after the end'), 40); });\n",
    );
    // What a test starts and does not wait for must not pass in silence.
    let last = |body: &str| {
        format!(
            "import {{ test, assert }} from './support.js';\n\
             test('last', () => {{ {body} }});\n"
        )
    };
    put(
        "after-done.test.js",
        "import { test, assert } from './support.js';\n\
         test('asserts after done', (done) => { done(); assert(false, 'after done'); });\n",
    );
    put(
        "frame.test.js",
        &last("requestAnimationFrame(() => assert(false, 'in a frame'));"),
    );
    put(
        "fetch.test.js",
        &last(
            "fetch('lectern://reader/_bench/run.html').then(() => assert(false, 'after a fetch'));",
        ),
    );
    put(
        "interval.test.js",
        &last("setInterval(() => assert(false, 'in an interval'), 50);"),
    );
    put(
        "chain.test.js",
        &last("setTimeout(() => setTimeout(() => assert(false, 'in a chain'), 2500), 20);"),
    );
    put(
        "long-timer.test.js",
        &last("setTimeout(() => assert(false, 'in a long timer'), 5000);"),
    );
    put(
        "registered-late.test.js",
        "import { test, assert } from './support.js';\n\
         test('first', () => { assert(true); });\n\
         setTimeout(() => test('too late', () => assert(false, 'never runs')), 0);\n",
    );
    let files: Vec<String> = [
        "false",
        "throws",
        "syntax",
        "missing",
        "empty",
        "never",
        "late",
        "twice",
        "unawaited",
        "after-done",
        "frame",
        "fetch",
        "interval",
        "chain",
        "long-timer",
        "registered-late",
    ]
    .iter()
    .map(|name| format!("{name}.test.js"))
    .collect();
    let reports = run_bench(source, &files, "&timeout=300");
    let text = summary(&reports);
    println!("\n{text}");
    let by = |name: &str| &reports.iter().find(|(r, _)| r.file == name).unwrap().0;
    for (report, _) in &reports {
        assert!(!report.ok(), "{} passed:\n{text}", report.file);
    }
    let false_file = by("false.test.js");
    assert_eq!(
        false_file.results.iter().map(|r| r.1).collect::<Vec<_>>(),
        [true, false]
    );
    assert_eq!(false_file.results[1].2, "false.test.js:4", "{text}");
    assert!(false_file.results[1].3.contains("on purpose"), "{text}");
    assert!(
        by("throws.test.js").fatal[0].1.contains("at load"),
        "{text}"
    );
    assert!(
        by("syntax.test.js").fatal[0].1.contains("could not load"),
        "{text}"
    );
    assert!(
        by("missing.test.js").fatal[0].1.contains("could not load"),
        "{text}"
    );
    assert!(by("empty.test.js").fatal[0].1.contains("no test"), "{text}");
    assert!(
        by("never.test.js").results[0]
            .3
            .contains("did not end in 300 ms"),
        "{text}"
    );
    assert!(
        by("twice.test.js")
            .fatal
            .iter()
            .any(|f| f.1.contains("a second time")),
        "{text}"
    );
    assert!(
        by("unawaited.test.js")
            .fatal
            .iter()
            .any(|f| f.1.contains("after the end")),
        "{text}"
    );
    for (name, what) in [
        ("after-done", "after its done()"),
        ("frame", "in a frame"),
        ("fetch", "after a fetch"),
        ("interval", "still to happen"),
        ("chain", "still to happen"),
        ("long-timer", "still to happen"),
        ("registered-late", "after the file had loaded"),
    ] {
        let file = by(&format!("{name}.test.js"));
        assert!(
            file.fatal.iter().any(|f| f.1.contains(what)),
            "{name} did not fail with {what:?}:\n{text}"
        );
    }
    assert!(
        by("late.test.js")
            .fatal
            .iter()
            .any(|f| f.1.contains("nobody caught it")),
        "{text}"
    );
}
