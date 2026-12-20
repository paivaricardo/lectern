// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Code highlighting, with `syntect`: the spans of a block of code, with
//! classes and no colors. Written by TAR-092.
//!
//! The classes carry the prefix `hl-` and no color, so that **one highlighting
//! serves every background**: the colors are in the style sheets (TAR-097),
//! from the mockup (`design/mockups/reader.css`, "Syntax colors"), not from a
//! theme of `syntect` (`plans/TAR-085.md`, part 2, "Facts behind the table").
//! The languages are the pack of the reader, `syntaxes.packdump` (DEC-071),
//! loaded from the binary the first time a block is highlighted.
//!
//! The classes are a closed list ([`CLASSES`]), not the names that `syntect`
//! would write from the scopes of a language (which are as many as the
//! languages): a scope of the grammar is put in the first class of the list that
//! it belongs to, outermost scope first, so that the quotes of a string are
//! part of the string and the words of a comment are part of the comment.
//!
//! The text of a block is somebody else's: it comes out escaped and inside
//! `<span class="hl-…">` and nothing else. A block over a limit of size or of
//! time comes out plain and whole, never cut: the limits are in [`LIMITS`].

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use syntect::dumps::from_uncompressed_data;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use super::ReaderError;

/// The pack of languages, 84 of them (TAR-087).
const PACK: &[u8] = include_bytes!("syntaxes.packdump");

/// The limits of a block (`plans/TAR-085.md`, "Facts behind the table", and the
/// note of TAR-092): past any of them the block is shown plain and whole.
struct Limits {
    /// The size of the block, in bytes.
    bytes: usize,
    /// The number of lines.
    lines: usize,
    /// The length of one line, in characters.
    line_chars: usize,
    /// The time the caller waits for a block. The work is on a thread of its
    /// own, so the limit holds inside a line too: past the limit of backtracking
    /// of its regex engine, `syntect` 5.3.0 does not fail but goes on as if
    /// nothing matched, and one line of 1 000 tabs took 7 s in `Sass` (debug
    /// build, loaded machine; a line of 2 000 characters is the limit above, so
    /// it does not bound this). The thread stops at the next line, so what a
    /// block that is over the time costs afterwards is one line.
    time: Duration,
    /// How many blocks may be on their threads at once, the ones that were left
    /// behind included: past it a block is shown plain.
    running: usize,
}

const LIMITS: Limits = Limits {
    bytes: 200 * 1024,
    lines: 5_000,
    line_chars: 2_000,
    time: Duration::from_secs(1),
    running: 4,
};

/// The classes that a span of highlighted code may have, each with what it
/// is. It is the whole list: the style sheet (TAR-097) paints these and no
/// others.
pub const CLASSES: &[(&str, &str)] = &[
    ("hl-comment", "a comment, with its markers"),
    (
        "hl-string",
        "a string or a regular expression, with its quotes",
    ),
    ("hl-number", "a number"),
    (
        "hl-constant",
        "a constant of the language: true, null, a named constant",
    ),
    (
        "hl-keyword",
        "a keyword, a storage word (fn, let, class) or self and this",
    ),
    (
        "hl-operator",
        "an operator: + - = && and the words that act as one",
    ),
    ("hl-function", "the name of a function or a call"),
    (
        "hl-type",
        "the name of a type, a class, a trait or a built-in type",
    ),
    (
        "hl-tag",
        "the name of a tag (HTML, XML) or a key of a YAML mapping",
    ),
    (
        "hl-attribute",
        "an attribute of a tag, a decorator or an annotation",
    ),
    ("hl-property", "the name of a property: a CSS property"),
    ("hl-variable", "a variable or a parameter"),
    (
        "hl-punctuation",
        "punctuation that is not part of a string or a comment",
    ),
    ("hl-inserted", "a line added, in a diff"),
    ("hl-deleted", "a line removed, in a diff"),
];

/// Which scopes of a grammar go in which class (the number is the place in
/// [`CLASSES`]): the first rule whose scope is a prefix of the scope of the
/// grammar wins, so a more particular scope comes before the more general one
/// that it belongs to.
const RULES: &[(&str, usize)] = &[
    ("comment", 0),
    ("string", 1),
    ("constant.numeric", 2),
    ("constant", 3),
    ("support.constant", 3),
    ("keyword.operator", 5),
    ("keyword", 4),
    ("storage.type.numeric", 7),
    ("storage.type.primitive", 7),
    ("storage.modifier.attribute", 9),
    ("storage", 4),
    ("variable.language", 4),
    ("variable.function", 6),
    ("entity.name.function", 6),
    ("support.function", 6),
    ("entity.name.tag", 8),
    ("entity.other.attribute-name", 9),
    ("meta.annotation", 9),
    ("meta.decorator", 9),
    ("entity.name", 7),
    ("entity.other.inherited-class", 7),
    ("support.type.property-name", 10),
    ("support.type", 7),
    ("support.class", 7),
    ("variable.other.property", 10),
    ("variable", 11),
    ("markup.inserted", 13),
    ("markup.deleted", 14),
    ("punctuation", 12),
];

/// The code `code` as HTML spans of the class `hl-…`, with everything escaped,
/// in the syntax named `language` (the name or the extension that the fence of
/// the Markdown gave) or, when there is none or it is unknown, as plain text.
/// A block over a limit is plain text too. Written by TAR-092.
///
/// Fails only if the pack of languages cannot be read, which the tests of the
/// committed pack rule out: the page then writes the block as plain text.
pub fn highlight(code: &str, language: Option<&str>) -> Result<String, ReaderError> {
    highlight_with(&WORKERS, code, language, LIMITS.time)
}

/// [`highlight`] with the time and the places given, so that a test can spend
/// no time and take no place.
fn highlight_with(
    workers: &'static Workers,
    code: &str,
    language: Option<&str>,
    time: Duration,
) -> Result<String, ReaderError> {
    let Some(token) = language.and_then(token_of) else {
        return Ok(escape(code));
    };
    if over_a_limit(code) {
        return Ok(escape(code));
    }
    let set = pack()?;
    let Some(syntax) = find_syntax(set, &token) else {
        return Ok(escape(code));
    };
    // A block that fails half way is plain and whole, not half colored.
    Ok(spans_in_time(workers, code, syntax, set, time).unwrap_or_else(|| escape(code)))
}

/// The names that fences use and that are not the name or the extension of a
/// syntax of the pack, with the extension that is.
const NICKNAMES: &[(&str, &str)] = &[
    ("shell", "sh"),
    ("console", "sh"),
    ("zsh", "sh"),
    ("golang", "go"),
    ("csharp", "cs"),
    ("objc", "m"),
    ("objectivec", "m"),
    ("jsx", "js"),
    ("python3", "py"),
    ("docker", "dockerfile"),
    ("jsonc", "json"),
    ("plaintext", "txt"),
];

/// The syntax of a fence's language: by its name or extension, or by the
/// nickname that fences use.
fn find_syntax<'a>(set: &'a SyntaxSet, token: &str) -> Option<&'a SyntaxReference> {
    set.find_syntax_by_token(token).or_else(|| {
        let lower = token.to_ascii_lowercase();
        NICKNAMES
            .iter()
            .find(|(nickname, _)| *nickname == lower)
            .and_then(|(_, token)| set.find_syntax_by_token(token))
    })
}

/// The name of the language in the info string of a fence: its first word
/// (`rust,ignore`, `rust ignore` and `{.rust}` are all `rust`).
fn token_of(info: &str) -> Option<String> {
    let first = info
        .trim()
        .trim_start_matches('{')
        .trim_start_matches('.')
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | '}'))
        .next()?;
    (!first.is_empty()).then(|| first.to_owned())
}

/// Is the block over a limit of size?
fn over_a_limit(code: &str) -> bool {
    code.len() > LIMITS.bytes
        || code.lines().nth(LIMITS.lines).is_some()
        || code
            .lines()
            .any(|line| line.chars().nth(LIMITS.line_chars).is_some())
}

/// The pack of the reader, loaded once.
fn pack() -> Result<&'static SyntaxSet, ReaderError> {
    static SET: OnceLock<Result<SyntaxSet, ReaderError>> = OnceLock::new();
    SET.get_or_init(|| load_pack(PACK))
        .as_ref()
        .map_err(Clone::clone)
}

fn load_pack(bytes: &[u8]) -> Result<SyntaxSet, ReaderError> {
    from_uncompressed_data(bytes).map_err(|_| ReaderError::Page)
}

/// The scopes of the rules, made once.
fn rules() -> &'static [(Scope, usize)] {
    static MADE: OnceLock<Vec<(Scope, usize)>> = OnceLock::new();
    MADE.get_or_init(|| {
        RULES
            .iter()
            .filter_map(|(scope, class)| Some((Scope::new(scope).ok()?, *class)))
            .collect()
    })
}

/// The class of a stack of scopes: the first scope of the stack, from the
/// outermost, that a rule knows.
fn class_of(stack: &ScopeStack) -> Option<usize> {
    stack.as_slice().iter().find_map(|scope| {
        rules()
            .iter()
            .find(|(rule, _)| rule.is_prefix_of(*scope))
            .map(|(_, class)| *class)
    })
}

/// The threads that are highlighting a block, those that nobody waits for
/// included.
struct Workers {
    running: AtomicUsize,
    /// How many may run at once.
    most: usize,
}

static WORKERS: Workers = Workers {
    running: AtomicUsize::new(0),
    most: LIMITS.running,
};

/// A place on a thread, given back when the thread ends, however it ends.
struct Place(&'static Workers);

impl Workers {
    fn take(&'static self) -> Option<Place> {
        self.running
            .try_update(Ordering::AcqRel, Ordering::Acquire, |running| {
                (running < self.most).then_some(running + 1)
            })
            .ok()
            .map(|_| Place(self))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The block as spans, or `None` if it is not done in `time`, if the parser
/// fails or if too many blocks are on their threads. The work is on a thread of
/// its own, which the caller waits for no longer than `time`: a line that does
/// not end is left to its thread, which stops at the next line.
fn spans_in_time(
    workers: &'static Workers,
    code: &str,
    syntax: &'static SyntaxReference,
    set: &'static SyntaxSet,
    time: Duration,
) -> Option<String> {
    let place = workers.take()?;
    let code = code.to_owned();
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("lectern-highlight".to_owned())
        .stack_size(8 << 20)
        .spawn(move || {
            let _place = place;
            // The caller may be gone: nobody has to hear the result.
            let _ = sender.send(spans(&code, syntax, set, time));
        })
        .ok()?;
    // Past the time the thread is left to stop by itself, at its next line.
    receiver.recv_timeout(time).ok().flatten()
}

/// The block as spans, or `None` if it takes more time than `time` or the
/// parser fails.
fn spans(code: &str, syntax: &SyntaxReference, set: &SyntaxSet, time: Duration) -> Option<String> {
    let started = Instant::now();
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut out = Writer::default();
    for line in LinesWithEndings::from(code) {
        if started.elapsed() >= time {
            return None;
        }
        let operations = state.parse_line(line, set).ok()?;
        let mut from = 0;
        for (at, operation) in &operations {
            // `get`: a cut that is not on a character would panic, and the
            // message of the panic holds the text of the article.
            out.text(line.get(from..*at)?, class_of(&stack));
            stack.apply(operation).ok()?;
            from = *at;
        }
        out.text(line.get(from..)?, class_of(&stack));
    }
    Some(out.finish())
}

/// Writes the text of the block, in spans: the runs of one class (also across
/// lines) in one span, and the text of no class with none.
#[derive(Default)]
struct Writer {
    out: String,
    class: Option<usize>,
    pending: String,
}

impl Writer {
    fn text(&mut self, text: &str, class: Option<usize>) {
        if text.is_empty() {
            return;
        }
        if class != self.class {
            self.flush();
            self.class = class;
        }
        self.pending.push_str(text);
    }

    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let text = escape(&self.pending);
        match self.class.and_then(|class| CLASSES.get(class)) {
            Some((name, _)) => {
                // Writing into a string never fails.
                let _ = write!(self.out, "<span class=\"{name}\">{text}</span>");
            }
            None => self.out.push_str(&text),
        }
        self.pending.clear();
    }

    fn finish(mut self) -> String {
        self.flush();
        self.out
    }
}

/// The text as HTML text: `&`, `<`, `>` and the quotes escaped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// The highlighting with all the time in the world, for the tests that are
    /// not about time.
    fn colored(code: &str, language: &str) -> Result<String, ReaderError> {
        // The tests run side by side: they do not share the four places.
        static MANY: Workers = Workers {
            running: AtomicUsize::new(0),
            most: 10_000,
        };
        highlight_with(&MANY, code, Some(language), Duration::from_secs(3600))
    }

    /// The text of a highlighted block, with the spans out and the escapes
    /// undone: it must be the code, whatever the language.
    fn text_of(html: &str) -> String {
        let mut text = String::new();
        let mut rest = html;
        while let Some(at) = rest.find('<') {
            text.push_str(&rest[..at]);
            rest = &rest[rest[at..].find('>').map_or(rest.len(), |end| at + end + 1)..];
        }
        text.push_str(rest);
        text.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&")
    }

    /// Only `<span class="hl-…">` of the list and `</span>` are tags, and no
    /// text holds a `<`, a `>` or a bare `&`.
    fn assert_the_list(html: &str) {
        let mut depth = 0_usize;
        for (n, piece) in html.split('<').enumerate() {
            if n == 0 {
                assert!(!piece.contains('>'), "a raw > in {piece}");
                continue;
            }
            let (tag, text) = piece.split_once('>').expect("a tag with an end");
            if tag == "/span" {
                depth = depth.checked_sub(1).expect("a span that was open");
            } else {
                let class = tag
                    .strip_prefix("span class=\"")
                    .and_then(|rest| rest.strip_suffix('"'))
                    .expect("a span with a class and nothing else");
                assert!(
                    CLASSES.iter().any(|(name, _)| *name == class),
                    "the class {class}"
                );
                depth += 1;
            }
            assert!(!text.contains('>'), "a raw > in {text}");
            assert!(!text.contains('"') && !text.contains('\''), "a raw quote");
            for (at, _) in text.match_indices('&') {
                let reference = &text[at..];
                assert!(
                    ["&amp;", "&lt;", "&gt;", "&quot;", "&#39;"]
                        .iter()
                        .any(|r| reference.starts_with(r)),
                    "a bare & in {text}"
                );
            }
        }
        assert_eq!(depth, 0, "a span left open");
        assert!(!html.contains("style="));
    }

    /// Is `word` in a span of `class`?
    fn is_in(html: &str, class: &str, word: &str) -> bool {
        html.contains(&format!("<span class=\"{class}\">{word}</span>"))
    }

    const RUST: &str =
        "fn main() {\n    let width = 62; // the measure\n    println!(\"a < b\");\n}\n";

    #[test]
    fn rust_comes_out_with_its_keywords_numbers_comments_and_strings() -> TestResult {
        let html = colored(RUST, "rust")?;
        assert_the_list(&html);
        assert_eq!(text_of(&html), RUST);
        assert!(is_in(&html, "hl-keyword", "fn"), "{html}");
        assert!(is_in(&html, "hl-keyword", "let"), "{html}");
        assert!(is_in(&html, "hl-number", "62"), "{html}");
        // What no rule knows is text, with no span of its own.
        assert!(html.contains("</span> width <span"), "{html}");
        // A line comment takes its newline: the span ends with the line.
        assert!(is_in(&html, "hl-comment", "// the measure\n"), "{html}");
        assert!(html.contains("hl-string"), "{html}");
        assert!(html.contains("a &lt; b"), "{html}");
        Ok(())
    }

    #[test]
    fn shell_json_and_the_languages_of_the_pack_come_out_colored() -> TestResult {
        let samples: &[(&str, &str, &str, &str)] = &[
            (
                "sh",
                "echo \"hi\" # greet\nexport A=1\n",
                "hl-comment",
                "# greet\n",
            ),
            (
                "bash",
                "if [ -f a ]; then echo done; fi\n",
                "hl-keyword",
                "if",
            ),
            (
                "json",
                "{\"a\": [1, true, null], \"b\": \"x\"}\n",
                "hl-number",
                "1",
            ),
            (
                "python",
                "def show(title):\n    return 1\n",
                "hl-keyword",
                "def",
            ),
            ("js", "const width = 62;\n", "hl-keyword", "const"),
            (
                "typescript",
                "interface A { id: number }\n",
                "hl-keyword",
                "interface",
            ),
            ("toml", "[package]\nwidth = 62\n", "hl-number", "62"),
            ("sql", "SELECT id FROM articles;\n", "hl-keyword", "SELECT"),
            (
                "dockerfile",
                "FROM rust:1.100\nRUN cargo build\n",
                "hl-keyword",
                "FROM",
            ),
            ("css", "a { color: red; }\n", "hl-property", "color"),
            ("html", "<a href=\"x\">y</a>\n", "hl-tag", "a"),
            ("diff", "+added\n-removed\n", "hl-inserted", "+added\n"),
        ];
        let mut missing = Vec::new();
        for (language, code, class, word) in samples {
            let html = colored(code, language)?;
            assert_the_list(&html);
            assert_eq!(text_of(&html), *code, "{language}");
            if !is_in(&html, class, word) {
                missing.push(format!("{language}: {html}"));
            }
        }
        assert!(missing.is_empty(), "{missing:#?}");
        Ok(())
    }

    #[test]
    fn the_quotes_and_the_markers_belong_to_the_string_and_the_comment() -> TestResult {
        let html = colored("let a = \"x\"; /* y */\n", "rust")?;
        assert!(
            html.contains("<span class=\"hl-string\">&quot;x&quot;</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"hl-comment\">/* y */</span>"),
            "{html}"
        );
        Ok(())
    }

    #[test]
    fn a_comment_over_many_lines_is_one_span() -> TestResult {
        let html = colored("/* a\nb\nc */\nlet x = 1;\n", "rust")?;
        assert!(
            html.starts_with("<span class=\"hl-comment\">/* a\nb\nc */</span>"),
            "{html}"
        );
        assert_eq!(html.matches("hl-comment").count(), 1);
        Ok(())
    }

    #[test]
    fn the_name_of_the_language_is_the_first_word_of_the_fence_and_any_case() -> TestResult {
        let by_name = colored(RUST, "rust")?;
        for info in [
            "Rust",
            "RUST",
            "rs",
            "rust,ignore",
            "rust ignore",
            "{.rust}",
            " rust ",
        ] {
            assert_eq!(colored(RUST, info)?, by_name, "{info}");
        }
        Ok(())
    }

    #[test]
    fn no_language_or_an_unknown_one_is_the_plain_text_escaped() -> TestResult {
        let code = "a < b && c > \"d\" & 'e'\n";
        let plain = "a &lt; b &amp;&amp; c &gt; &quot;d&quot; &amp; &#39;e&#39;\n";
        assert_eq!(highlight(code, None)?, plain);
        assert_eq!(highlight(code, Some(""))?, plain);
        assert_eq!(highlight(code, Some("   "))?, plain);
        assert_eq!(highlight(code, Some("klingon"))?, plain);
        assert_eq!(highlight(code, Some("{}"))?, plain);
        assert_eq!(highlight(code, Some("text"))?, plain);
        Ok(())
    }

    #[test]
    fn the_markup_of_the_code_is_text_in_every_language() -> TestResult {
        let hostile = "</code></pre><script>alert(1)</script><img src=x onerror=alert(1)>\n";
        for language in [
            None,
            Some("rust"),
            Some("html"),
            Some("sh"),
            Some("json"),
            Some("md"),
        ] {
            let html = highlight(hostile, language)?;
            assert_the_list(&html);
            assert_eq!(text_of(&html), hostile, "{language:?}");
            assert!(
                !html.contains("<script") && !html.contains("<img"),
                "{html}"
            );
        }
        let html = colored("let a = \"<script>\"; // </pre><b>\n", "rust")?;
        assert_the_list(&html);
        Ok(())
    }

    #[test]
    fn the_classes_that_come_out_are_the_ones_of_the_list_and_no_style() -> TestResult {
        let mut seen = std::collections::BTreeSet::new();
        for (language, code) in [
            ("rust", RUST),
            ("python", "@decorator\nclass A(B):\n    def f(self, x: int = 1) -> None:\n        return x + 1\n"),
            ("html", "<!DOCTYPE html><a class=\"x\" href=\"y\">z</a><!-- c -->\n"),
            ("yaml", "key: value\nlist:\n  - 1\n  - true\n"),
            ("css", ".a > b:hover { margin: 0 auto; color: #fff }\n"),
            ("java", "@Override public int f(String s) { return s.length(); }\n"),
            ("go", "func main() { fmt.Println(\"x\") }\n"),
            ("c", "#include <stdio.h>\nint main(void) { return 0; }\n"),
        ] {
            let html = colored(code, language)?;
            assert_the_list(&html);
            for piece in html.split("class=\"").skip(1) {
                if let Some((class, _)) = piece.split_once('"') {
                    seen.insert(class.to_owned());
                }
            }
        }
        assert!(seen.len() >= 8, "{seen:?}");
        Ok(())
    }

    #[test]
    fn the_text_is_kept_whole_with_any_line_endings() -> TestResult {
        for code in [
            "",
            "\n",
            "\n\n",
            "let a = 1;",
            "let a = 1;\r\nlet b = 2;\r\n",
            "let é = \"ção — “x”\"; // 😀\n",
            "\tlet a = 1;\t\n",
            "\"unclosed string\nlet a = 1;\n",
        ] {
            let html = colored(code, "rust")?;
            assert_the_list(&html);
            assert_eq!(text_of(&html), code, "{code:?}");
        }
        Ok(())
    }

    // --- The limits ---------------------------------------------------------

    /// `count` lines of `length` bytes each, newline included, of a comment.
    fn comment_lines(count: usize, length: usize) -> String {
        format!("// {}\n", "a".repeat(length - 4)).repeat(count)
    }

    #[test]
    fn a_block_of_two_hundred_kibibytes_is_colored_and_one_byte_more_is_plain() -> TestResult {
        let at_the_limit = comment_lines(3_200, 64);
        assert_eq!(at_the_limit.len(), 200 * 1024);
        let html = colored(&at_the_limit, "rust")?;
        assert!(html.contains("hl-comment"));
        assert_eq!(text_of(&html), at_the_limit);

        let over = format!("{at_the_limit} ");
        let plain = colored(&over, "rust")?;
        assert_eq!(plain, escape(&over));
        assert!(!plain.contains("<span"));
        Ok(())
    }

    #[test]
    fn a_block_of_five_thousand_lines_is_colored_and_one_line_more_is_plain() -> TestResult {
        let at_the_limit = "//\n".repeat(5_000);
        assert!(colored(&at_the_limit, "rust")?.contains("hl-comment"));
        let over = format!("{at_the_limit}//\n");
        assert_eq!(colored(&over, "rust")?, escape(&over));
        // The last line with no newline counts as a line.
        let over = format!("{}//", "//\n".repeat(5_000));
        assert_eq!(colored(&over, "rust")?, escape(&over));
        Ok(())
    }

    #[test]
    fn a_line_of_two_thousand_characters_is_colored_and_one_more_is_plain() -> TestResult {
        let at_the_limit = format!("let a = 1; // {}\n", "é".repeat(2_000 - 14));
        assert_eq!(
            at_the_limit.lines().next().map(|l| l.chars().count()),
            Some(2_000)
        );
        assert!(colored(&at_the_limit, "rust")?.contains("hl-keyword"));
        let over = format!("let a = 1; // {}\n", "é".repeat(2_000 - 13));
        assert_eq!(colored(&over, "rust")?, escape(&over));
        // The rest of the block is plain too, not only the long line.
        let block = format!("let a = 1;\n{over}let b = 2;\n");
        assert_eq!(colored(&block, "rust")?, escape(&block));
        Ok(())
    }

    #[test]
    fn a_block_that_takes_too_long_is_plain_and_whole() -> TestResult {
        let code = "let a = 1;\nlet b = 2;\nlet c = 3;\n";
        let spent = highlight_with(workers(), code, Some("rust"), Duration::ZERO)?;
        assert_eq!(spent, escape(code));
        assert!(colored(code, "rust")?.contains("<span"));
        Ok(())
    }

    #[test]
    fn a_pack_that_is_not_one_is_an_error_and_the_one_of_the_reader_loads() {
        assert_eq!(load_pack(b"not a pack").err(), Some(ReaderError::Page));
        assert_eq!(load_pack(&[]).err(), Some(ReaderError::Page));
        assert!(load_pack(PACK).is_ok());
        assert!(pack().is_ok());
    }

    #[test]
    fn every_rule_of_the_table_points_to_a_class_and_a_scope_that_syntect_reads() {
        assert_eq!(rules().len(), RULES.len());
        for (scope, class) in RULES {
            assert!(*class < CLASSES.len(), "{scope}");
        }
        // Every class of the list has a rule, so none is dead.
        for (class, (name, _)) in CLASSES.iter().enumerate() {
            assert!(RULES.iter().any(|(_, c)| *c == class), "{name}");
        }
    }

    /// A set of places of its own, so that the tests do not take each other's.
    fn workers() -> &'static Workers {
        Box::leak(Box::new(Workers {
            running: AtomicUsize::new(0),
            most: LIMITS.running,
        }))
    }

    /// Waits for the threads to give their places back, until `running` are
    /// left.
    fn wait_for_places(places: &Workers, running: usize) {
        let mut waited = 0;
        while places.running.load(Ordering::Acquire) != running {
            assert!(waited < 12_000, "the thread did not end");
            thread::sleep(Duration::from_millis(10));
            waited += 1;
        }
    }

    #[test]
    fn the_limits_are_the_ones_of_the_note() {
        assert_eq!(LIMITS.bytes, 200 * 1024);
        assert_eq!(LIMITS.lines, 5_000);
        assert_eq!(LIMITS.line_chars, 2_000);
        assert_eq!(LIMITS.time, Duration::from_secs(1));
        assert_eq!(LIMITS.running, 4);
    }

    #[test]
    fn a_line_that_does_not_end_in_time_leaves_the_block_plain_and_whole() -> TestResult {
        // A line of tabs is the worst of the pack in `Sass`: seconds for the
        // regex engine, which does not stop at its limit of backtracking.
        let code = format!("a\n{}\nb: 1\n", "\t".repeat(1_900));
        let places = workers();
        let html = highlight_with(places, &code, Some("sass"), Duration::from_millis(1))?;
        assert_eq!(html, escape(&code));
        // The thread that was left behind ends, and gives its place back.
        wait_for_places(places, 0);
        Ok(())
    }

    #[test]
    fn with_all_the_places_taken_a_block_is_plain_and_with_one_free_it_is_colored() -> TestResult {
        let places = workers();
        places.running.store(LIMITS.running, Ordering::Release);
        let code = "let a = 1;\n";
        let all_taken = highlight_with(places, code, Some("rust"), Duration::from_secs(3600))?;
        assert_eq!(all_taken, escape(code));
        places.running.store(LIMITS.running - 1, Ordering::Release);
        let one_free = highlight_with(places, code, Some("rust"), Duration::from_secs(3600))?;
        assert!(one_free.contains("hl-keyword"));
        // The place is given back when the thread ends.
        wait_for_places(places, LIMITS.running - 1);
        Ok(())
    }

    #[test]
    fn the_names_that_fences_use_find_a_syntax() -> TestResult {
        for (nickname, code, word) in [
            ("shell", "echo hi # c\n", "# c\n"),
            ("console", "echo hi # c\n", "# c\n"),
            ("golang", "func main() { return }\n", "func"),
            ("csharp", "class A { int b; }\n", "class"),
            ("objc", "@interface A : NSObject\n@end\n", "@interface"),
            ("jsx", "const a = <b/>;\n", "const"),
            ("python3", "def a(): return 1\n", "def"),
            ("docker", "FROM rust\nRUN a\n", "FROM"),
            ("jsonc", "{\"a\": 1}\n", "1"),
            ("SHELL", "echo hi # c\n", "# c\n"),
            ("GoLang", "func main() { return }\n", "func"),
        ] {
            let html = colored(code, nickname)?;
            assert!(html.contains("<span class=\"hl-"), "{nickname}: {html}");
            assert!(html.contains(word), "{nickname}: {html}");
        }
        Ok(())
    }

    #[test]
    fn every_class_of_the_list_comes_out_of_some_language_on_the_word_it_should() -> TestResult {
        // (language, code, class, the text of the span)
        let samples: &[(&str, &str, &str, &str)] = &[
            ("rust", "// c\n", "hl-comment", "// c\n"),
            ("rust", "let a = \"s\";\n", "hl-string", "&quot;s&quot;"),
            ("rust", "let a = 7;\n", "hl-number", "7"),
            ("python", "a = True\n", "hl-constant", "True"),
            ("rust", "fn main() {}\n", "hl-keyword", "fn"),
            ("rust", "fn main() {}\n", "hl-function", "main"),
            ("rust", "let a = 1 + 2;\n", "hl-operator", "+"),
            ("rust", "struct Article;\n", "hl-type", "Article"),
            ("html", "<main>x</main>\n", "hl-tag", "main"),
            ("html", "<a href=\"y\">z</a>\n", "hl-attribute", "href"),
            ("css", "a { color: red; }\n", "hl-property", "color"),
            ("sh", "A=1\n", "hl-variable", "A"),
            ("rust", "let a = 1;\n", "hl-punctuation", ";"),
            ("diff", "+added\n", "hl-inserted", "+added\n"),
            ("diff", "-removed\n", "hl-deleted", "-removed\n"),
        ];
        let mut missing = Vec::new();
        for (language, code, class, word) in samples {
            if !is_in(&colored(code, language)?, class, word) {
                missing.push(format!(
                    "{language} {class} {word}: {}",
                    colored(code, language)?
                ));
            }
        }
        assert!(missing.is_empty(), "{missing:#?}");
        // And the samples leave none of the 15 out.
        for (class, _) in CLASSES {
            assert!(samples.iter().any(|(_, _, c, _)| c == class), "{class}");
        }
        Ok(())
    }
}
