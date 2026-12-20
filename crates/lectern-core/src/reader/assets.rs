// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The files of the reader itself, `reader/` at the root of the repository
//! (the shell, its scripts, foliate-js and the style sheets), read from the
//! folder that the app installed (`Paths::reader`; in development, the
//! repository's). Written by TAR-091; TAR-087 puts the files in the build.
//!
//! Only what the table names is served: a file whose extension is not in it is
//! not there, whatever it holds. The type of each file is the table of
//! `plans/TAR-083.md`, part 2: scripts and modules are `text/javascript` (a
//! module needs a JavaScript type), styles `text/css`, the shell `text/html;
//! charset=utf-8`.
//!
//! The path is checked again here, though `Route::parse` checked it: this is
//! the one place that opens a file for an address, and it holds without the
//! other. It is a path of `is_asset_path` (names of letters, digits, `.`, `-`
//! and `_`, none empty or beginning with a dot) of no more than sixteen names.
//! The file is opened by [`open_inside`], which checks the open handle: a link
//! on the way, a device, a pipe and a name swapped for a link while the file is
//! opened all end in "not there", the same answer as a file that is missing,
//! so that the page cannot tell the two apart.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Component, Path};

use super::csp::{
    AVIF, BMP, CSS, GIF, HTML, ICO, JAVASCRIPT, JPEG, JSON, JXL, OTF, PNG, SVG, TTF, WEBP, WOFF,
    WOFF2,
};
use super::scheme::{is_asset_path, Found, MAX_BODY};
use super::ReaderError;

/// The longest path, in segments: a folder of the reader is not deeper.
const MAX_DEPTH: usize = 16;

/// The type of a file by its extension, from the closed table, or `None` when
/// the table does not have it. The extension is the part after the last dot,
/// in lower case as written: `a.JS` is not a script.
pub fn mime_of(name: &str) -> Option<&'static str> {
    let (stem, extension) = name.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    Some(match extension {
        "html" => HTML,
        "js" | "mjs" => JAVASCRIPT,
        "css" => CSS,
        "json" => JSON,
        "svg" => SVG,
        "png" => PNG,
        "jpeg" | "jpg" => JPEG,
        "gif" => GIF,
        "webp" => WEBP,
        "avif" => AVIF,
        "jxl" => JXL,
        "bmp" => BMP,
        "ico" => ICO,
        "woff2" => WOFF2,
        "woff" => WOFF,
        "ttf" => TTF,
        "otf" => OTF,
        _ => return None,
    })
}

/// Whether an error of the disk says that the file is not there: it is not, or
/// a name on the way is a file.
fn is_missing(kind: std::io::ErrorKind) -> bool {
    matches!(
        kind,
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    )
}

/// The file of the reader at `path` (what follows `lectern://reader/`) inside
/// `folder`, or `None` when there is none: a missing file, a folder, a link, a
/// file that is not of the table, or a path that is not one of the reader's.
/// Reads at most [`MAX_BODY`] bytes and one more, so that the answer can tell
/// a body that is over the ceiling without having read it all.
pub fn find(folder: &Path, path: &str) -> Result<Option<Found>, ReaderError> {
    let segments: Vec<&str> = path.split('/').collect();
    if segments.len() > MAX_DEPTH || !is_asset_path(path) {
        return Ok(None);
    }
    let Some(mime) = segments.last().and_then(|name| mime_of(name)) else {
        return Ok(None);
    };
    Ok(read_inside(folder, Path::new(path))?.map(|body| Found {
        mime: mime.to_owned(),
        body,
    }))
}

/// `O_NONBLOCK` of Linux, the same on every architecture the Flatpak is built
/// for (`x86_64`, `aarch64`): the open of a pipe does not wait for a writer.
const O_NONBLOCK: i32 = 0o4000;

/// Opens the plain file at `path`, a path that is relative to `root`, with the
/// guarantee that it is inside `root`: `None` when there is no such file, or
/// what is there is not a plain file (a folder, a pipe, a device) or the way
/// to it goes through a link.
///
/// The check is made on the handle that was opened, and not on the name
/// before it is opened, so that nothing that changes on the disk can come
/// between the check and the reading: the kernel says where the file that was
/// opened really is (`/proc/self/fd`), and that must be the place that was
/// asked for, written out with no link in it. A name that is looked at and
/// then opened can be swapped for a link in between. The open does not wait
/// for a pipe (`O_NONBLOCK`), and the handle is looked at before any read. A
/// `path` with anything but plain names (`..`, `.`, a root) is not there.
pub fn open_inside(root: &Path, path: &Path) -> std::io::Result<Option<File>> {
    if path.as_os_str().is_empty()
        || !path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Ok(None);
    }
    // A folder that is not there has no files; one that cannot be used (a
    // file on its way, a loop of links) is a failure of the disk.
    let root = match fs::canonicalize(root) {
        Ok(root) => root,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let place = root.join(path);
    // A device is not opened, not even to look at it.
    match fs::symlink_metadata(&place) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Ok(None),
        Err(error) if is_missing(error.kind()) => return Ok(None),
        Err(error) => return Err(error),
    }
    open_place(&place)
}

/// Opens `place`, a path with no `..` and no link in it as far as the caller
/// knows, and checks the handle: it is a plain file, and the kernel says it is
/// at `place`. The part of [`open_inside`] that comes after the look at the
/// name, which is what a swap after the look gets to.
fn open_place(place: &Path) -> std::io::Result<Option<File>> {
    use std::os::fd::AsRawFd as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let file = match File::options()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(place)
    {
        Ok(file) => file,
        Err(error) if is_missing(error.kind()) => return Ok(None),
        Err(error) => return Err(error),
    };
    let real = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    if real != place || !file.metadata()?.is_file() {
        return Ok(None);
    }
    Ok(Some(file))
}

/// The bytes of the plain file `path` of `root` (see [`open_inside`]), up to
/// one over [`MAX_BODY`]. The size of the file is reserved before the
/// reading, so that a body is not grown by doubling.
fn read_inside(root: &Path, path: &Path) -> Result<Option<Vec<u8>>, ReaderError> {
    let io = |error: std::io::Error| ReaderError::Io(error.kind());
    let Some(file) = open_inside(root, path).map_err(io)? else {
        return Ok(None);
    };
    let size = usize::try_from(file.metadata().map_err(io)?.len()).unwrap_or(MAX_BODY);
    let mut body = Vec::with_capacity(size.min(MAX_BODY) + 1);
    file.take(MAX_BODY as u64 + 1)
        .read_to_end(&mut body)
        .map_err(io)?;
    Ok(Some(body))
}

/// The bytes of a plain file, up to one over [`MAX_BODY`], or `None` when it is
/// not a plain file (a link, a folder, a pipe) or is not there: the file at
/// `path` is read as a file of its own folder, by [`open_inside`].
pub fn read_plain(path: &Path) -> Result<Option<Vec<u8>>, ReaderError> {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => read_inside(folder, Path::new(name)),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::symlink;

    use super::super::csp::probe::{allows, FETCH};
    use super::super::csp::{self, Kind};
    use super::super::scheme::{self, Route};
    use super::*;

    /// The longest name that `is_asset_path` takes (and a file system does).
    const MAX_NAME: usize = 255;

    const SHELL: &[u8] = include_bytes!("fixtures/scheme/shell.html");
    const SVG_FILE: &[u8] = include_bytes!("fixtures/scheme/evil.svg");
    const SCRIPT: &[u8] = include_bytes!("fixtures/scheme/run.js");
    const STYLE: &[u8] = include_bytes!("fixtures/scheme/style.css");

    /// A folder of the reader with the fixtures, and a folder beside it.
    struct Reader {
        outer: tempfile::TempDir,
    }

    impl Reader {
        fn new() -> Self {
            let outer = tempfile::tempdir().expect("a folder");
            let reader = outer.path().join("reader");
            fs::create_dir_all(reader.join("vendor/foliate-js")).expect("folders");
            fs::write(reader.join("shell.html"), SHELL).expect("a file");
            fs::write(reader.join("evil.svg"), SVG_FILE).expect("a file");
            fs::write(reader.join("run.js"), SCRIPT).expect("a file");
            fs::write(reader.join("style.css"), STYLE).expect("a file");
            fs::write(reader.join("vendor/foliate-js/view.js"), b"export {}").expect("a file");
            fs::write(outer.path().join("secret.js"), b"SECRET").expect("a file");
            fs::create_dir_all(outer.path().join("elsewhere")).expect("a folder");
            fs::write(outer.path().join("elsewhere/secret.js"), b"SECRET").expect("a file");
            Self { outer }
        }

        fn folder(&self) -> std::path::PathBuf {
            self.outer.path().join("reader")
        }

        fn find(&self, path: &str) -> Option<Found> {
            find(&self.folder(), path).expect("no failure")
        }
    }

    #[test]
    fn each_type_of_the_table_is_the_type_of_its_extension() {
        let table = [
            ("a.html", HTML),
            ("a.js", JAVASCRIPT),
            ("a.mjs", JAVASCRIPT),
            ("a.css", CSS),
            ("a.json", JSON),
            ("a.svg", SVG),
            ("a.png", PNG),
            ("a.jpeg", JPEG),
            ("a.jpg", JPEG),
            ("a.gif", GIF),
            ("a.webp", WEBP),
            ("a.avif", AVIF),
            ("a.jxl", JXL),
            ("a.bmp", BMP),
            ("a.ico", ICO),
            ("a.woff2", WOFF2),
            ("a.woff", WOFF),
            ("a.ttf", TTF),
            ("a.otf", OTF),
            ("a.b.c.js", JAVASCRIPT),
        ];
        for (name, mime) in table {
            assert_eq!(mime_of(name), Some(mime), "{name}");
        }
        for name in [
            "a",
            "a.",
            ".js",
            "a.JS",
            "a.Js",
            "a.md",
            "a.txt",
            "a.map",
            "a.js.map",
            "a.js.bak",
            "a.wasm",
            "a.xml",
            "a.xhtml",
            "a.htm",
            "a.shtml",
            "a.php",
            "a.py",
            "a.sh",
            "a.exe",
            "a.tiff",
            "a.pdf",
            "a.eot",
            "a.js ",
            "a.js\0",
            "a.js/",
            "LICENSE",
            "SHA256SUMS",
        ] {
            assert_eq!(mime_of(name), None, "{name}");
        }
    }

    #[test]
    fn a_file_of_the_folder_is_found_with_its_bytes_and_its_type() {
        let reader = Reader::new();
        let shell = reader.find("shell.html").expect("the shell");
        assert_eq!(shell.mime, HTML);
        assert_eq!(shell.body, SHELL);
        let script = reader.find("vendor/foliate-js/view.js").expect("a script");
        assert_eq!(script.mime, JAVASCRIPT);
        assert_eq!(script.body, b"export {}");
        // Bytes that are not text are bytes.
        fs::write(reader.folder().join("a.png"), [0x89, b'P', 0xff, 0x00]).expect("a file");
        assert_eq!(
            reader.find("a.png").expect("an image").body,
            [0x89, b'P', 0xff, 0x00]
        );
        fs::write(reader.folder().join("empty.css"), b"").expect("a file");
        assert_eq!(reader.find("empty.css").expect("empty").body, b"");
    }

    #[test]
    fn what_is_missing_or_is_not_a_file_is_not_there() {
        let reader = Reader::new();
        for path in [
            "missing.js",
            "vendor/missing.js",
            "missing/view.js",
            "vendor",
            "vendor.js",
            "vendor/foliate-js",
            "shell.html/x.js",
            "shell.html/",
        ] {
            assert_eq!(reader.find(path), None, "{path}");
        }
        // A folder that is not there, or a link in its place, has no files.
        assert_eq!(
            find(&reader.outer.path().join("none"), "shell.html"),
            Ok(None)
        );
        let dangling = reader.outer.path().join("dangling");
        symlink(reader.outer.path().join("gone"), &dangling).expect("a link");
        assert_eq!(find(&dangling, "shell.html"), Ok(None));
        // A folder that a link points to is the folder: that is how it is installed.
        let installed = reader.outer.path().join("installed");
        symlink(reader.folder(), &installed).expect("a link");
        assert!(find(&installed, "shell.html")
            .expect("no failure")
            .is_some());
    }

    #[test]
    fn a_file_that_is_not_of_the_table_is_not_there_whatever_it_holds() {
        let reader = Reader::new();
        for name in [
            "README.md",
            "notes.txt",
            "LICENSE",
            "SHA256SUMS",
            "a.js.map",
            "a.JS",
            "a.exe",
            "a.php",
            "a.xhtml",
            "a.html.bak",
            "a.js.",
        ] {
            fs::write(reader.folder().join(name), b"x").expect("a file");
            assert_eq!(reader.find(name), None, "{name}");
        }
    }

    #[test]
    fn a_link_is_never_followed_whether_it_leaves_the_folder_or_not() {
        let reader = Reader::new();
        let folder = reader.folder();
        let outside = reader.outer.path();
        // A file of the folder that is a link to a file outside.
        symlink(outside.join("secret.js"), folder.join("leak.js")).expect("a link");
        // A folder of the folder that is a link to a folder outside.
        symlink(outside.join("elsewhere"), folder.join("away")).expect("a link");
        // Links that stay inside, which the reader does not use either.
        symlink(folder.join("run.js"), folder.join("same.js")).expect("a link");
        symlink(folder.join("vendor"), folder.join("same")).expect("a link");
        // A link with a relative target, and one that goes up and out.
        symlink("../secret.js", folder.join("up.js")).expect("a link");
        symlink("..", folder.join("parent")).expect("a link");
        // A link to itself and a dangling one.
        symlink("loop.js", folder.join("loop.js")).expect("a link");
        symlink("nothing.js", folder.join("dangling.js")).expect("a link");
        for path in [
            "leak.js",
            "away/secret.js",
            "same.js",
            "same/foliate-js/view.js",
            "up.js",
            "parent/secret.js",
            "parent/reader/shell.html",
            "loop.js",
            "dangling.js",
        ] {
            assert_eq!(reader.find(path), None, "{path}");
        }
        // The files themselves are still served.
        assert!(reader.find("run.js").is_some());
    }

    #[test]
    fn a_path_that_is_not_one_of_the_reader_is_not_there_even_when_the_file_is() {
        let reader = Reader::new();
        let folder = reader.folder();
        fs::write(folder.join(".hidden.js"), b"x").expect("a file");
        fs::create_dir_all(folder.join(".git")).expect("a folder");
        fs::write(folder.join(".git/config.js"), b"x").expect("a file");
        fs::write(folder.join("a b.js"), b"x").expect("a file");
        fs::write(folder.join("a%2eb.js"), b"x").expect("a file");
        fs::write(folder.join("a\\b.js"), b"x").expect("a file");
        fs::write(folder.join("ação.js"), b"x").expect("a file");
        fs::create_dir_all(folder.join("article")).expect("a folder");
        fs::write(folder.join("article/5.js"), b"x").expect("a file");
        let nul = format!("{}/", folder.display());
        for path in [
            "",
            "/",
            "..",
            "../secret.js",
            "../reader/shell.html",
            "vendor/../shell.html",
            "vendor/../../secret.js",
            ".",
            "./shell.html",
            "vendor/./foliate-js/view.js",
            "/shell.html",
            "/etc/passwd",
            &nul,
            "shell.html/",
            "//shell.html",
            "vendor//foliate-js/view.js",
            ".hidden.js",
            ".git/config.js",
            "a b.js",
            "a%20b.js",
            "a%2eb.js",
            "%2e%2e/secret.js",
            "%252e%252e/secret.js",
            "a\\b.js",
            "vendor\\foliate-js\\view.js",
            "ação.js",
            "a\0b.js",
            "shell.html\0",
            "shell.html\0.png",
            "shell.html\n",
            "shell.html?x",
            "shell.html#x",
            "article/5.js",
            "Article/5.js",
            "ARTICLE/5.js",
        ] {
            assert_eq!(reader.find(path), None, "{path:?}");
        }
        // A name that is not text on the disk cannot be named by a path that is.
        let raw = OsStr::from_bytes(b"\xff.js");
        fs::write(folder.join(raw), b"x").expect("a file");
        for path in ["\u{fffd}.js", "\u{ff}.js", "%FF.js", "?.js"] {
            assert_eq!(reader.find(path), None, "{path:?}");
        }
        // A path of more segments than any folder of the reader has.
        let deep = vec!["a"; MAX_DEPTH + 1].join("/") + ".js";
        assert_eq!(reader.find(&deep), None);
        let long = format!("{}.js", "a".repeat(MAX_NAME));
        assert_eq!(reader.find(&long), None);
    }

    #[test]
    fn the_longest_name_and_the_deepest_path_that_the_rules_allow_are_served() {
        let reader = Reader::new();
        let name = format!("{}.js", "a".repeat(MAX_NAME - 3));
        assert_eq!(name.len(), MAX_NAME);
        fs::write(reader.folder().join(&name), b"x").expect("a file");
        assert!(reader.find(&name).is_some());
        let mut path = reader.folder();
        let mut address = vec!["d"; MAX_DEPTH - 1];
        for _ in 0..MAX_DEPTH - 1 {
            path.push("d");
        }
        fs::create_dir_all(&path).expect("folders");
        fs::write(path.join("f.js"), b"x").expect("a file");
        address.push("f.js");
        assert!(reader.find(&address.join("/")).is_some());
    }

    #[test]
    fn a_file_over_the_ceiling_is_read_to_one_byte_over_and_no_more() {
        let reader = Reader::new();
        let big = File::create(reader.folder().join("big.js")).expect("a file");
        big.set_len(MAX_BODY as u64 + 4096).expect("a size");
        let found = reader.find("big.js").expect("a file");
        assert_eq!(found.body.len(), MAX_BODY + 1);
        // And the answer to it is the refusal.
        let route = Route::Asset("big.js".to_owned());
        let got = scheme::answer(&route, Some(found)).expect("an answer");
        assert_eq!(got.status, 413);
        // One that is exactly at the ceiling is served.
        let at = File::create(reader.folder().join("at.js")).expect("a file");
        at.set_len(MAX_BODY as u64).expect("a size");
        let found = reader.find("at.js").expect("a file");
        assert_eq!(found.body.len(), MAX_BODY);
        let route = Route::Asset("at.js".to_owned());
        assert_eq!(
            scheme::answer(&route, Some(found))
                .expect("an answer")
                .status,
            200
        );
    }

    #[test]
    fn read_plain_reads_a_plain_file_and_nothing_that_is_not() {
        let reader = Reader::new();
        let outside = reader.outer.path();
        assert_eq!(
            read_plain(&outside.join("secret.js")),
            Ok(Some(b"SECRET".to_vec()))
        );
        assert_eq!(read_plain(&outside.join("none")), Ok(None));
        assert_eq!(read_plain(&outside.join("elsewhere")), Ok(None));
        symlink(outside.join("secret.js"), outside.join("link")).expect("a link");
        assert_eq!(read_plain(&outside.join("link")), Ok(None));
        symlink(outside.join("none"), outside.join("dangling")).expect("a link");
        assert_eq!(read_plain(&outside.join("dangling")), Ok(None));
        // A path through a file is not there.
        assert_eq!(read_plain(&outside.join("secret.js/x")), Ok(None));
    }

    #[test]
    fn the_whole_of_a_fixture_is_served_with_a_policy_that_denies_what_it_asks_for() {
        // The fixtures ask for the network in every way that a page can. Each
        // is served by the real functions, and every outside address in it
        // must be refused by the policy that its answer carries (or, for a
        // script or a style sheet, by the shell's, which is the page that
        // loads them).
        let reader = Reader::new();
        for (path, bytes, page) in [
            ("shell.html", SHELL, true),
            ("evil.svg", SVG_FILE, true),
            ("run.js", SCRIPT, false),
            ("style.css", STYLE, false),
        ] {
            let found = reader.find(path).expect("a fixture");
            let route = Route::Asset(path.to_owned());
            let got = scheme::answer(&route, Some(found)).expect("an answer");
            assert_eq!(got.status, 200, "{path}");
            assert_eq!(got.body, bytes);
            let policy = got
                .headers
                .iter()
                .find(|(name, _)| name == "Content-Security-Policy")
                .map(|(_, value)| value.as_str())
                .expect("every answer has a policy");
            let own = if path == "shell.html" {
                csp::SHELL_POLICY
            } else {
                csp::INERT_POLICY
            };
            assert_eq!(policy, own, "{path}");
            // A script or a style sheet is loaded by the shell, whose policy
            // governs what it asks for.
            let mut policies = vec![policy];
            if !page {
                policies.push(csp::SHELL_POLICY);
            }
            let text = String::from_utf8_lossy(bytes);
            let outside = outside_addresses(&text);
            assert!(!outside.is_empty(), "{path} asks for nothing");
            for url in outside {
                for policy in &policies {
                    for name in FETCH {
                        assert!(!allows(policy, name, &url), "{path}: {name} lets {url}");
                    }
                }
            }
        }
        // The shell is the shell, the SVG is sandboxed.
        let shell = scheme::answer(
            &Route::Asset("shell.html".to_owned()),
            reader.find("shell.html"),
        )
        .expect("an answer");
        assert_eq!(shell.headers, csp::headers_of(Kind::Shell));
        let svg = scheme::answer(
            &Route::Asset("evil.svg".to_owned()),
            reader.find("evil.svg"),
        )
        .expect("an answer");
        assert_eq!(svg.headers, csp::headers_of(Kind::Inert));
    }

    /// How many times each reader reads, while a thread swaps the place under
    /// it: enough that a check made on the name before the open is caught (the
    /// review's probes got a byte of the secret in a few hundred reads).
    const READS: usize = 4_000;

    /// Runs `swap` in a loop on a thread while four threads each call `read`
    /// [`READS`] times, and says whether any of them got `SECRET`.
    fn leaks_while_swapped(
        swap: impl Fn() + Send + Sync,
        read: impl Fn() -> Option<Vec<u8>> + Send + Sync,
    ) -> bool {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        let leaked = AtomicBool::new(false);
        let readers = AtomicUsize::new(4);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while readers.load(SeqCst) > 0 {
                    swap();
                }
            });
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..READS {
                        if read().is_some_and(|body| body.starts_with(b"SECRET")) {
                            leaked.store(true, SeqCst);
                        }
                    }
                    readers.fetch_sub(1, SeqCst);
                });
            }
        });
        leaked.load(SeqCst)
    }

    /// A folder with a good file `x.js`, a folder `d` with a good `f.js`, and
    /// beside it a folder `out` that has the secret.
    fn raced() -> (tempfile::TempDir, std::path::PathBuf) {
        let outer = tempfile::tempdir().expect("a folder");
        let reader = outer.path().join("reader");
        fs::create_dir_all(reader.join("d")).expect("folders");
        fs::create_dir_all(outer.path().join("out")).expect("folders");
        fs::write(reader.join("d/f.js"), b"GOOD").expect("a file");
        fs::write(reader.join("x.js"), b"GOOD").expect("a file");
        fs::write(outer.path().join("good"), b"GOOD").expect("a file");
        fs::write(outer.path().join("out/f.js"), b"SECRET").expect("a file");
        (outer, reader)
    }

    /// Puts at `place` a link to `target`, then a plain file, each by a rename.
    fn swap_file(outer: &Path, place: &Path, target: &Path) {
        let next = outer.join("next");
        let _ = symlink(target, &next);
        let _ = fs::rename(&next, place);
        let _ = fs::hard_link(outer.join("good"), &next);
        let _ = fs::rename(&next, place);
    }

    #[test]
    fn a_file_swapped_for_a_link_while_it_is_read_never_gives_the_secret() {
        let (outer, reader) = raced();
        let (outer, place) = (outer.path(), reader.join("x.js"));
        let swap = || swap_file(outer, &place, &outer.join("out/f.js"));
        let found = || find(&reader, "x.js").ok().flatten().map(|found| found.body);
        assert!(!leaks_while_swapped(swap, found));
        let plain = || read_plain(&place).ok().flatten();
        assert!(!leaks_while_swapped(swap, plain));
    }

    #[test]
    fn a_folder_swapped_for_a_link_while_it_is_read_never_gives_the_secret() {
        let (outer, reader) = raced();
        let (outer, place) = (outer.path(), reader.join("d"));
        let swap = || {
            let _ = fs::rename(&place, outer.join("away"));
            let _ = symlink(outer.join("out"), &place);
            let _ = fs::remove_file(&place);
            let _ = fs::rename(outer.join("away"), &place);
        };
        let found = || {
            find(&reader, "d/f.js")
                .ok()
                .flatten()
                .map(|found| found.body)
        };
        assert!(!leaks_while_swapped(swap, found));
    }

    /// A pipe, which the open of a file waits on until a writer comes.
    fn pipe(folder: &Path) -> std::path::PathBuf {
        let pipe = folder.join("pipe.js");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .expect("mkfifo");
        assert!(made.success());
        pipe
    }

    #[test]
    fn the_open_of_what_is_not_a_file_does_not_wait_and_is_not_there() {
        let reader = Reader::new();
        let folder = fs::canonicalize(reader.folder()).expect("a folder");
        let pipe = pipe(&folder);
        fs::create_dir_all(folder.join("dir.js")).expect("a folder");
        symlink(folder.join("run.js"), folder.join("link.js")).expect("a link");
        // `open_place` is what runs after the look at the name, so it is what
        // a pipe swapped in after the look reaches. A wait is turned into a
        // failure here: a thread opens the pipe, and is let go by a writer.
        let (sender, receiver) = std::sync::mpsc::channel();
        let place = pipe.clone();
        let waiting = std::thread::spawn(move || {
            sender
                .send(open_place(&place).map(|file| file.is_some()))
                .expect("a receiver");
        });
        let answer = receiver.recv_timeout(std::time::Duration::from_secs(30));
        // Let go of the thread if it waits, so that it ends in any case.
        drop(File::options().read(true).write(true).open(&pipe));
        waiting.join().expect("the thread");
        assert!(matches!(answer, Ok(Ok(false))), "{answer:?}");
        // What is on the disk but is not a plain file of that place.
        for name in ["dir.js", "link.js", "pipe.js"] {
            assert!(matches!(open_place(&folder.join(name)), Ok(None)), "{name}");
        }
        assert!(matches!(open_place(&folder.join("run.js")), Ok(Some(_))));
        assert!(matches!(open_place(&folder.join("missing.js")), Ok(None)));
        // The same, by the whole of the function, with no wait either.
        assert!(matches!(
            open_inside(&folder, Path::new("pipe.js")),
            Ok(None)
        ));
        assert_eq!(reader.find("pipe.js"), None);
        assert_eq!(reader.find("dir.js"), None);
        assert_eq!(read_plain(&pipe), Ok(None));
    }

    #[test]
    fn a_way_through_a_link_is_not_the_place_that_was_asked_for() {
        let reader = Reader::new();
        let folder = fs::canonicalize(reader.folder()).expect("a folder");
        let outside = fs::canonicalize(reader.outer.path()).expect("a folder");
        // The handle of a file reached by a link is the file's, not the link's:
        // the place that the kernel gives is another, which is how it is known.
        symlink(folder.join("run.js"), folder.join("inside.js")).expect("a link");
        symlink(folder.join("vendor"), folder.join("inside")).expect("a link");
        symlink(outside.join("secret.js"), folder.join("outside.js")).expect("a link");
        symlink("..", folder.join("up")).expect("a link");
        for place in [
            folder.join("inside.js"),
            folder.join("inside/foliate-js/view.js"),
            folder.join("outside.js"),
            folder.join("up/secret.js"),
        ] {
            assert!(matches!(open_place(&place), Ok(None)), "{place:?}");
        }
        assert!(matches!(
            open_place(&folder.join("vendor/foliate-js/view.js")),
            Ok(Some(_))
        ));
    }

    #[test]
    fn only_plain_names_are_a_path_inside_a_folder() {
        let reader = Reader::new();
        let (outside, folder) = (reader.outer.path(), reader.folder());
        for path in [
            "",
            ".",
            "..",
            "../secret.js",
            "vendor/../shell.html",
            "./shell.html",
            "/shell.html",
        ] {
            assert!(
                matches!(open_inside(&folder, Path::new(path)), Ok(None)),
                "{path:?}"
            );
        }
        let absolute = outside.join("secret.js");
        assert!(matches!(open_inside(&folder, &absolute), Ok(None)));
        let body = open_inside(&folder, Path::new("vendor/foliate-js/view.js"))
            .expect("no failure")
            .expect("a file");
        assert_eq!(body.metadata().expect("metadata").len(), 9);
        // The folder may be a link to the folder: that is how it is installed,
        // and the open file is still the place that was asked for.
        let installed = outside.join("installed");
        symlink(&folder, &installed).expect("a link");
        assert!(matches!(
            open_inside(&installed, Path::new("shell.html")),
            Ok(Some(_))
        ));
        assert!(matches!(
            open_inside(&outside.join("none"), Path::new("a.js")),
            Ok(None)
        ));
    }

    #[test]
    fn a_failure_of_the_disk_is_an_error_and_what_is_not_there_is_not() {
        let reader = Reader::new();
        let folder = fs::canonicalize(reader.folder()).expect("a folder");
        // Two links that lead to each other: the disk answers "too many
        // levels of links", which is no answer about the file.
        symlink("b", folder.join("a")).expect("a link");
        symlink("a", folder.join("b")).expect("a link");
        assert!(matches!(find(&folder, "a/x.js"), Err(ReaderError::Io(_))));
        // So is a folder that cannot be named.
        assert!(matches!(
            read_plain(&folder.join("a/x.js")),
            Err(ReaderError::Io(_))
        ));
        assert!(open_inside(&folder, Path::new("a/x.js")).is_err());
        // The open itself, which the look at the name does not come before.
        assert!(open_place(&folder.join("a/x.js")).is_err());
        // A file on the way is a path that is not there, as is a missing one.
        assert_eq!(find(&folder, "shell.html/x.js"), Ok(None));
        assert_eq!(find(&folder, "missing/x.js"), Ok(None));
        assert_eq!(read_plain(&folder.join("shell.html/x.js")), Ok(None));
        assert!(matches!(
            open_place(&folder.join("shell.html/x.js")),
            Ok(None)
        ));
    }

    #[test]
    fn a_name_of_an_article_is_not_a_file_whatever_its_case() {
        let reader = Reader::new();
        let folder = reader.folder();
        for name in ["article", "Article", "ARTICLE", "aRtIcLe"] {
            fs::create_dir_all(folder.join(name)).expect("a folder");
            fs::write(folder.join(name).join("5.js"), b"x").expect("a file");
            assert_eq!(reader.find(&format!("{name}/5.js")), None, "{name}");
        }
        // Another name, which is served, so that the refusal is of the name.
        fs::create_dir_all(folder.join("articles")).expect("a folder");
        fs::write(folder.join("articles/5.js"), b"x").expect("a file");
        assert!(reader.find("articles/5.js").is_some());
    }

    #[test]
    fn a_path_deeper_than_the_reader_has_is_not_there_though_the_file_is() {
        let reader = Reader::new();
        let mut place = reader.folder();
        for _ in 0..MAX_DEPTH {
            place.push("d");
        }
        fs::create_dir_all(&place).expect("folders");
        fs::write(place.join("f.js"), b"x").expect("a file");
        let deep = vec!["d"; MAX_DEPTH].join("/") + "/f.js";
        assert_eq!(deep.split('/').count(), MAX_DEPTH + 1);
        assert_eq!(reader.find(&deep), None);
        let just = vec!["d"; MAX_DEPTH - 1].join("/") + "/f.js";
        fs::write(place.parent().expect("a parent").join("f.js"), b"x").expect("a file");
        assert!(reader.find(&just).is_some());
    }

    #[test]
    fn the_body_of_a_file_takes_no_more_memory_than_the_file() {
        let reader = Reader::new();
        let place = reader.folder().join("big.js");
        for size in [5_u64 * 1024 * 1024 + 7, 17 * 1024 * 1024 + 7] {
            File::create(&place)
                .expect("a file")
                .set_len(size)
                .expect("a size");
            let body = read_plain(&place).expect("no failure").expect("a file");
            assert_eq!(body.len() as u64, size);
            assert!(body.capacity() <= body.len() + 4096, "{}", body.capacity());
        }
    }

    /// The addresses in a text that go to another place than the reader's:
    /// whatever starts like a network address, up to a quote, a space or a
    /// bracket.
    fn outside_addresses(text: &str) -> Vec<String> {
        let mut found = Vec::new();
        for start in ["http://", "https://", "//evil", "ftp://", "data:", "blob:"] {
            for (at, _) in text.match_indices(start) {
                // `xmlns="http://www.w3.org/..."` names a vocabulary, not a
                // request.
                if text[..at].ends_with("xmlns=\"") || text[..at].ends_with("xmlns:xlink=\"") {
                    continue;
                }
                let rest = &text[at..];
                let end = rest
                    .find(['"', '\'', ' ', ')', '>', '<', '\n'])
                    .unwrap_or(rest.len());
                found.push(rest[..end].to_owned());
            }
        }
        found
    }
}
