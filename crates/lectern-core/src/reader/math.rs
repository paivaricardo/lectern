// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Formulas: the TeX of the Markdown (`$x$` and `$$x$$`, DEC-057) made into
//! `MathML` with `pulldown-latex`, and let through a closed list. Written by
//! TAR-092.
//!
//! The list is `plans/TAR-083.md`, part 3, "The generator (L1): a closed list
//! for the formulas": the elements `math mrow mi mn mo mtext mspace msup msub
//! msubsup mfrac msqrt mroot munder mover munderover mtable mtr mtd`, text only
//! inside the token elements, **no element inside a token element**, no
//! `merror`, no `href`, no `on*`. A formula that fails it is shown as its
//! source text. The font of the page names `"DejaVu Math TeX Gyre"`
//! (`plans/TAR-085.md`, question 8).
//!
//! The text of an article is somebody else's, so the output is never the
//! crate's string: the crate's `MathML` is *read* (as the HTML parser would
//! read it) and the output is written again from what was read, element by
//! element, attribute by attribute, with every `<`, `>` and `&` of the text
//! escaped. The crate runs under `catch_unwind` (it panics on some input), with
//! a hook that never prints the message of a panic, which may hold the text.
//!
//! The `style` that the crate writes for a colour, a negative space or a gap
//! between rows is dropped, and the formula goes on (the manager's decision of
//! 2026-12-19): the page's policy would cancel it anyway. Only the exact forms
//! of the crate are dropped; any other `style` refuses the formula.

use std::cell::Cell;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Once;
use std::thread;

use pulldown_latex::config::{DisplayMode, RenderConfig};
use pulldown_latex::mathml::push_mathml;
use pulldown_latex::{Parser, Storage};

use super::ReaderError;

// The conversion is caught by unwinding (`guarded`): with `panic = "abort"` a
// panic of the crate would end the process, and the safety of the formulas
// would be gone.
#[cfg(panic = "abort")]
compile_error!("the formulas of an article need panic = \"unwind\" (reader/math.rs)");

/// The longest TeX that is converted, in characters.
const MAX_TEX_CHARS: usize = 10_000;
/// How deep the groups of the TeX may nest (`{`, `\begin`, `\left`).
const MAX_TEX_DEPTH: usize = 64;
/// The longest `MathML` the crate may write, in bytes.
const MAX_OUTPUT_BYTES: usize = 1 << 20;
/// How deep the elements of the `MathML` may nest.
const MAX_OUTPUT_DEPTH: usize = 256;
/// The stack of the thread of a conversion. It is only address space: the
/// pages the crate does not touch cost nothing.
const STACK_BYTES: usize = 64 << 20;

const ELEMENTS: &[&str] = &[
    "math",
    "mrow",
    "mi",
    "mn",
    "mo",
    "mtext",
    "mspace",
    "msup",
    "msub",
    "msubsup",
    "mfrac",
    "msqrt",
    "mroot",
    "munder",
    "mover",
    "munderover",
    "mtable",
    "mtr",
    "mtd",
];
/// The elements whose content may be text.
const TEXTUAL: &[&str] = &["mi", "mn", "mo", "mtext"];
/// The token elements: the HTML parser reads the content of these as HTML, so
/// an element inside one of them comes out of the parser as another tree.
/// `ms` is not on the list and stays here so that adding it never opens the
/// hole.
const TOKEN: &[&str] = &["mi", "mn", "mo", "ms", "mtext"];
/// The classes the crate writes, which the style sheet of the formulas
/// (TAR-097) knows: a class of any other name is refused, so that a formula can
/// never wear a class of the page.
pub const CLASSES: &[&str] = &[
    "cell-left",
    "cell-right",
    "menv-align",
    "menv-alignlike",
    "menv-arraylike",
    "menv-border-only",
    "menv-cases",
    "menv-cells-left",
    "menv-cells-right",
    "menv-hdashline",
    "menv-hline",
    "menv-left-dashed",
    "menv-left-solid",
    "menv-multline",
    "menv-nonumber",
    "menv-right-dashed",
    "menv-right-solid",
    "menv-with-eqn",
    "mop-negated",
    "small",
];
/// The units of the dimensions that the crate writes, each with the most that
/// a formula may ask for: about 100 em, since a space of a thousand lines
/// serves nothing but a page that is made to be wide.
const UNITS: &[(&str, f64)] = &[
    ("em", 100.0),
    ("ex", 100.0),
    ("mu", 1800.0),
    ("mm", 350.0),
    ("cm", 35.0),
    ("in", 14.0),
    ("pt", 1000.0),
    ("pc", 85.0),
];
/// The only character references the output may hold, with what each is
/// written as.
const ENTITIES: &[(&str, &str)] = &[
    ("&amp;", "&amp;"),
    ("&lt;", "&lt;"),
    ("&gt;", "&gt;"),
    ("&nbsp;", "\u{a0}"),
];

/// The `MathML` of `tex`, as a block (`display`) or inline, or
/// [`ReaderError::Formula`] when the crate cannot read it or the list does not
/// let it through: the page then writes the source as text. Written by
/// TAR-092.
pub fn mathml(tex: &str, display: bool) -> Result<String, ReaderError> {
    if too_big(tex) {
        return Err(ReaderError::Formula);
    }
    let Some(raw) = guarded(|| convert(tex, display)) else {
        tracing::debug!("a formula was refused: the conversion panicked");
        return Err(ReaderError::Formula);
    };
    match sanitize(&raw) {
        Ok(math) => Ok(math),
        Err(why) => {
            tracing::debug!(why, "a formula was refused");
            Err(ReaderError::Formula)
        }
    }
}

/// The commands that define a macro or a name for a command. The crate expands
/// the macros it is given and checks its own limit only after it has allocated:
/// 4 400 characters of them overflow the stack and 2 228 take 1.1 GB, which no
/// `catch_unwind` takes back. No formula of an article needs one (the good
/// formulas of TAR-083 use none), so none is converted.
const MACROS: &[&str] = &[
    "\\def",
    "\\let",
    "\\futurelet",
    "\\newcommand",
    "\\renewcommand",
    "\\providecommand",
];

/// Is the TeX over a limit: too long, nested too deep, or defining a macro?
/// The search for the macros is on the plain text, so that a `%` or a brace
/// hides nothing from it.
fn too_big(tex: &str) -> bool {
    tex.chars().nth(MAX_TEX_CHARS).is_some()
        || MACROS.iter().any(|name| tex.contains(name))
        || nesting(tex) > MAX_TEX_DEPTH
}

/// The deepest nesting of groups in the TeX: braces, `\begin` with `\end`, and
/// `\left` with `\right`. A character after a backslash is not a group (`\{`).
fn nesting(tex: &str) -> usize {
    let bytes = tex.as_bytes();
    let (mut depth, mut deepest, mut at) = (0_usize, 0_usize, 0_usize);
    while at < bytes.len() {
        match bytes[at] {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b'\\' => {
                let name = bytes[at + 1..]
                    .iter()
                    .take_while(|b| b.is_ascii_alphabetic())
                    .count();
                if name == 0 {
                    // `\{`, `\\`, `\,`: one character, never a group.
                    at += 1;
                } else {
                    match &bytes[at + 1..at + 1 + name] {
                        b"begin" | b"left" => depth += 1,
                        b"end" | b"right" => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    at += name;
                    // The name of an environment (`{matrix}`) is no group.
                    if matches!(&bytes[at - name + 1..=at], b"begin" | b"end")
                        && bytes.get(at + 1) == Some(&b'{')
                    {
                        at += bytes[at + 1..]
                            .iter()
                            .position(|b| *b == b'}')
                            .map_or(0, |close| close + 1);
                    }
                }
            }
            _ => {}
        }
        deepest = deepest.max(depth);
        at += 1;
    }
    deepest
}

/// What the crate writes for `tex`. Anything it does not like it writes as an
/// `<merror>`, which the list refuses.
fn convert(tex: &str, display: bool) -> String {
    let storage = Storage::new();
    let config = RenderConfig {
        display_mode: if display {
            DisplayMode::Block
        } else {
            DisplayMode::Inline
        },
        ..RenderConfig::default()
    };
    let mut out = String::new();
    // The crate writes into a string, so the result is always `Ok`; a failure
    // would leave a short output that the list refuses.
    let _ = push_mathml(&mut out, Parser::new(tex, &storage), config);
    out
}

thread_local! {
    /// Is this thread inside a conversion?
    static IN_FORMULA: Cell<bool> = const { Cell::new(false) };
}

static HOOK: Once = Once::new();

/// Runs `work` on a thread of its own, with a stack of its own, and gives
/// `None` if it panicked or the thread did not start. The crate parses the
/// arguments of a command by recursion, so a thousand `\sqrt` in a row can
/// overflow the stack of the caller, which no `catch_unwind` takes back: the
/// process would abort. On this stack the longest TeX that is allowed (10 000
/// characters) fits many times over, and the thread of the caller is never at
/// risk. While `work` runs, the panic hook says where the panic was and never
/// what it said: the message may hold the text of the article.
fn guarded<T: Send>(work: impl FnOnce() -> T + Send) -> Option<T> {
    HOOK.call_once(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            if IN_FORMULA.with(Cell::get) {
                let (file, line) = info.location().map_or(("?", 0), |l| (l.file(), l.line()));
                tracing::warn!(file, line, "formula conversion panicked");
            } else {
                previous(info);
            }
        }));
    });
    thread::scope(|scope| {
        thread::Builder::new()
            .name("lectern-formula".to_owned())
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, || {
                IN_FORMULA.with(|inside| inside.set(true));
                panic::catch_unwind(AssertUnwindSafe(work)).ok()
            })
            .ok()?
            .join()
            .ok()?
    })
}

/// Why the list refuses a `MathML`: a sentence about the rule, never a piece of
/// the text.
type Why = &'static str;

/// Reads the `MathML` of the crate as the HTML parser would, against the closed
/// list, and writes it again: what it gives is made of the elements, the
/// attributes and the text that were read, never of the crate's own string.
fn sanitize(raw: &str) -> Result<String, Why> {
    if raw.len() > MAX_OUTPUT_BYTES {
        return Err("the output is too long");
    }
    if !raw.starts_with("<math ") {
        return Err("the output does not start with <math");
    }
    let mut out = String::with_capacity(raw.len());
    let mut open: Vec<&str> = Vec::new();
    let mut at = 0;
    let mut closed_root = false;
    while at < raw.len() {
        if closed_root {
            return Err("content after </math>");
        }
        let rest = &raw[at..];
        if !starts_markup(rest) {
            // Text. A `<` that the parser reads as text (not followed by a
            // letter, `/`, `!` or `?`) belongs to it: the crate writes the sign
            // `<` as the whole content of an `<mo>`.
            let end = rest
                .char_indices()
                .skip(1)
                .find(|(k, _)| starts_markup(&rest[*k..]))
                .map_or(rest.len(), |(k, _)| k);
            let text = &rest[..end];
            let textual = open.last().is_some_and(|parent| TEXTUAL.contains(parent));
            if textual {
                push_text(&mut out, text)?;
            } else if !text.chars().all(char::is_whitespace) {
                return Err("text inside an element that holds none");
            }
            at += end;
        } else if let Some(closing) = rest.strip_prefix("</") {
            let end = closing.find('>').ok_or("a closing tag with no end")?;
            let name = &closing[..end];
            if open.pop() != Some(name) {
                return Err("a closing tag does not close the open element");
            }
            out.push_str("</");
            out.push_str(name);
            out.push('>');
            at += 2 + end + 1;
            closed_root = open.is_empty();
        } else {
            let (name, length, self_closed) = open_tag(rest, &open, &mut out)?;
            at += length;
            if !self_closed {
                open.push(name);
                if open.len() > MAX_OUTPUT_DEPTH {
                    return Err("the elements nest too deep");
                }
            }
            closed_root = open.is_empty();
        }
    }
    if !open.is_empty() || !closed_root {
        return Err("an element is not closed");
    }
    Ok(out)
}

/// Reads the opening tag at the start of `rest`, writes it into `out` with the
/// attributes that stay, and gives the element, the length of the tag and
/// whether it closes itself.
fn open_tag<'a>(
    rest: &'a str,
    open: &[&str],
    out: &mut String,
) -> Result<(&'a str, usize, bool), Why> {
    let tag = rest.strip_prefix('<').ok_or("not a tag")?;
    let name_end = tag
        .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .ok_or("a tag with no end")?;
    let name = &tag[..name_end];
    if !ELEMENTS.contains(&name) {
        return Err("an element that is not on the list");
    }
    if (name == "math") != open.is_empty() {
        return Err("the root must be one <math> and nothing else");
    }
    if open.last().is_some_and(|parent| TOKEN.contains(parent)) {
        return Err("an element inside a token element");
    }
    out.push('<');
    out.push_str(name);
    let mut at = name_end;
    loop {
        let after = &tag[at..];
        if after.starts_with('>') {
            out.push('>');
            return Ok((name, 1 + at + 1, false));
        }
        if after.starts_with(" />") {
            if name != "mspace" {
                return Err("an element that may not close itself");
            }
            out.push_str(" />");
            return Ok((name, 1 + at + 3, true));
        }
        // ` name="value"`. The crate also writes one attribute right after the
        // quote of the one before (`minsize`), which the parser reads the same
        // way: a missing space is allowed after a closing quote, nowhere else.
        let after_quote = at > name_end && tag.as_bytes()[at - 1] == b'"';
        let attribute = match after.strip_prefix(' ') {
            Some(attribute) => attribute,
            None if after_quote => after,
            None => return Err("an attribute with no space before it"),
        };
        let equals = attribute.find('=').ok_or("an attribute with no value")?;
        let attribute_name = &attribute[..equals];
        let value = attribute[equals + 1..]
            .strip_prefix('"')
            .ok_or("an attribute value with no quote")?;
        let quote = value.find('"').ok_or("an attribute value with no end")?;
        let attribute_value = &value[..quote];
        if attribute_name == "style" {
            // What the crate writes for a colour, a negative space or a gap
            // between rows is dropped; anything else is refused.
            style_is_the_crates(name, attribute_value)?;
        } else {
            attribute_ok(name, attribute_name, attribute_value)?;
            out.push(' ');
            out.push_str(attribute_name);
            out.push_str("=\"");
            out.push_str(attribute_value);
            out.push('"');
        }
        at += (after.len() - attribute.len()) + equals + 2 + quote + 1;
    }
}

/// Would the HTML parser start a tag, an end tag, a comment or a bogus comment
/// here?
fn starts_markup(s: &str) -> bool {
    s.strip_prefix('<')
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
}

/// Writes the text again with `&`, `<` and `>` escaped. The four character
/// references of the list are read, any other is refused, and a control
/// character is refused.
fn push_text(out: &mut String, text: &str) -> Result<(), Why> {
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let mut length = c.len_utf8();
        match c {
            '&' => {
                if let Some((entity, written)) = ENTITIES.iter().find(|(e, _)| rest.starts_with(e))
                {
                    out.push_str(written);
                    length = entity.len();
                } else if rest[1..]
                    .chars()
                    .next()
                    .is_some_and(|next| next.is_ascii_alphanumeric() || next == '#')
                {
                    return Err("a & that is not one of the four references");
                } else {
                    // A `&` that cannot start a reference is plain text
                    // (`a \& b` is written as `<mi>&</mi>`).
                    out.push_str("&amp;");
                }
            }
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c.is_control() && c != '\n' && c != '\t' => {
                return Err("a control character in the text");
            }
            c => out.push(c),
        }
        rest = &rest[length..];
    }
    Ok(())
}

fn attribute_ok(element: &str, name: &str, value: &str) -> Result<(), Why> {
    let allowed = match name {
        "class" => value.split(' ').all(|token| CLASSES.contains(&token)),
        "display" => matches!(value, "block" | "inline"),
        "xmlns" => element == "math" && value == "http://www.w3.org/1998/Math/MathML",
        "displaystyle" | "largeop" | "movablelimits" | "symmetric" | "stretchy" => {
            matches!(value, "true" | "false")
        }
        "scriptlevel" => matches!(value, "0" | "1" | "2"),
        "mathvariant" => value == "normal",
        "linethickness" | "width" | "height" | "depth" | "minsize" | "maxsize" => {
            dimension_ok(value, true)
        }
        _ => return Err("an attribute that is not on the list"),
    };
    if allowed {
        Ok(())
    } else {
        Err("the value of an attribute is not on the list")
    }
}

/// `-?digits(.digits)?` and one of the units the crate writes (a bare number is
/// never written). A negative number only if `negative` says so.
fn dimension_ok(value: &str, negative: bool) -> bool {
    let number = match value.strip_prefix('-') {
        Some(rest) if negative => rest,
        Some(_) => return false,
        None => value,
    };
    let Some((unit, most)) = UNITS.iter().find(|(unit, _)| number.ends_with(unit)) else {
        return false;
    };
    let number = &number[..number.len() - unit.len()];
    // The cap also keeps the whole part short: a number of thirteen digits is
    // over every cap.
    if number.parse::<f64>().is_ok_and(|n| n > *most) {
        return false;
    }
    let (whole, fraction) = number
        .split_once('.')
        .map_or((number, None), |(whole, fraction)| (whole, Some(fraction)));
    !whole.is_empty()
        && whole.bytes().all(|c| c.is_ascii_digit())
        && fraction
            .is_none_or(|f| !f.is_empty() && f.len() <= 12 && f.bytes().all(|c| c.is_ascii_digit()))
}

/// Is `value` a `style` exactly as `pulldown-latex` 0.8.0 writes it on
/// `element`, and so one that is dropped?
///
/// - on any element, in this order and each at most once, joined by `; `: a
///   `color: rgb(R G B)`, a `border: 0.06em solid rgb(R G B)` and a
///   `background-color: rgb(R G B)` (`\color`, `\textcolor`, `\colorbox`,
///   `\fcolorbox`);
/// - on `mspace`: `margin-left: <negative dimension>` (`\!`, `\hspace{-1em}`);
/// - on `mtr`: `height: <dimension>` (`\\[2ex]`).
fn style_is_the_crates(element: &str, value: &str) -> Result<(), Why> {
    let ok = match element {
        "mspace" => value
            .strip_prefix("margin-left: ")
            .is_some_and(|d| d.starts_with('-') && dimension_ok(d, true)),
        "mtr" => value
            .strip_prefix("height: ")
            .is_some_and(|d| dimension_ok(d, false)),
        _ => colors_ok(value),
    };
    if ok {
        Ok(())
    } else {
        Err("a style that is not one of the crate's own")
    }
}

/// The declarations of colour that the crate writes, in its order.
fn colors_ok(value: &str) -> bool {
    const FORMS: [(&str, &str); 3] = [
        ("color: rgb(", ")"),
        ("border: 0.06em solid rgb(", ")"),
        ("background-color: rgb(", ")"),
    ];
    let mut next = 0;
    for declaration in value.split("; ") {
        let Some(place) = FORMS.iter().position(|(start, end)| {
            declaration
                .strip_prefix(start)
                .and_then(|rest| rest.strip_suffix(end))
                .is_some_and(components_ok)
        }) else {
            return false;
        };
        if place < next {
            return false;
        }
        next = place + 1;
    }
    true
}

/// `R G B`: three whole numbers from 0 to 255.
fn components_ok(components: &str) -> bool {
    let mut count = 0;
    for part in components.split(' ') {
        count += 1;
        if part.is_empty()
            || part.len() > 3
            || !part.bytes().all(|c| c.is_ascii_digit())
            || part.parse::<u16>().is_ok_and(|n| n > 255)
        {
            return false;
        }
    }
    count == 3
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// The formulas of a fixture, one a line, with the comment lines out and the
    /// markers of a NUL and of a form feed put back.
    fn corpus(file: &str) -> Vec<String> {
        file.lines()
            .filter(|line| !line.starts_with('%') && !line.trim().is_empty())
            .map(|line| line.replace("\\u{0}", "\0").replace("\\u{c}", "\u{c}"))
            .collect()
    }

    fn good_review() -> Vec<String> {
        corpus(include_str!("fixtures/math/good-review.txt"))
    }

    fn good_own() -> Vec<String> {
        corpus(include_str!("fixtures/math/good-own.txt"))
    }

    fn hostile() -> Vec<String> {
        corpus(include_str!("fixtures/math/hostile.txt"))
    }

    /// A reader of the output that does not share a line with the code above:
    /// it splits on every `<`, so a `<` of the text would show up as a tag.
    /// Every tag must be of the list, every attribute must be of the list, and
    /// no attribute may be `style`, `href` or an `on*`.
    fn assert_the_list(math: &str) {
        assert!(math.starts_with("<math "), "the root: {math}");
        assert!(math.ends_with("</math>"), "the end: {math}");
        let tags_of_the_list = [
            "math",
            "mrow",
            "mi",
            "mn",
            "mo",
            "mtext",
            "mspace",
            "msup",
            "msub",
            "msubsup",
            "mfrac",
            "msqrt",
            "mroot",
            "munder",
            "mover",
            "munderover",
            "mtable",
            "mtr",
            "mtd",
        ];
        let attributes_of_the_list = [
            "class",
            "display",
            "xmlns",
            "displaystyle",
            "largeop",
            "movablelimits",
            "symmetric",
            "stretchy",
            "scriptlevel",
            "mathvariant",
            "linethickness",
            "width",
            "height",
            "depth",
            "minsize",
            "maxsize",
        ];
        for piece in math.split('<').skip(1) {
            let (tag, _) = piece.split_once('>').expect("a tag with an end");
            let tag = tag.trim_end_matches('/').trim_end();
            let (name, attributes) = tag.split_once(' ').unwrap_or((tag, ""));
            let name = name.trim_start_matches('/');
            assert!(tags_of_the_list.contains(&name), "the element {name}");
            // Outside the quotes: ` name=`; inside: the value, which holds no
            // quote, no `<` and no `>` (the check of the values is the code's).
            for (n, part) in attributes.split('"').enumerate() {
                if n % 2 == 0 && !part.trim().is_empty() {
                    let attribute = part.trim().trim_end_matches('=');
                    assert!(
                        attributes_of_the_list.contains(&attribute),
                        "the attribute {attribute}"
                    );
                }
            }
        }
        for forbidden in [" style=", "href", "javascript:", "url(", "<script", "<img"] {
            assert!(!math.contains(forbidden), "{forbidden} in {math}");
        }
    }

    fn inline(tex: &str) -> Result<String, ReaderError> {
        mathml(tex, false)
    }

    // --- What a formula comes out as ----------------------------------------

    #[test]
    fn a_fraction_a_root_a_matrix_and_the_scripts_come_out_as_mathml() -> TestResult {
        let fraction = inline(r"\frac{a}{b}")?;
        assert!(fraction.contains("<mfrac>"), "{fraction}");
        assert_the_list(&fraction);
        let root = inline(r"\sqrt{x^2+1}")?;
        assert!(
            root.contains("<msqrt>") && root.contains("<msup>"),
            "{root}"
        );
        let nth = inline(r"\sqrt[3]{x}")?;
        assert!(nth.contains("<mroot>"), "{nth}");
        let matrix = inline(r"\begin{pmatrix}1&2\\3&4\end{pmatrix}")?;
        assert!(
            matrix.contains("<mtable") && matrix.contains("<mtr") && matrix.contains("<mtd"),
            "{matrix}"
        );
        assert_the_list(&matrix);
        let scripts = inline(r"x_i^2 + a_{n}")?;
        assert!(
            scripts.contains("<msubsup>") && scripts.contains("<msub>"),
            "{scripts}"
        );
        let limits = mathml(r"\sum_{i=1}^{n} i", true)?;
        assert!(limits.contains("<munderover>"), "{limits}");
        assert_the_list(&limits);
        Ok(())
    }

    #[test]
    fn the_block_and_the_inline_formula_differ_in_the_display_attribute() -> TestResult {
        assert!(mathml("x", true)?.starts_with(r#"<math display="block">"#));
        assert!(mathml("x", false)?.starts_with(r#"<math display="inline">"#));
        Ok(())
    }

    #[test]
    fn the_text_of_a_formula_is_escaped() -> TestResult {
        let math = inline(r"a<b>c \& d")?;
        assert!(math.contains("<mo>&lt;</mo>"), "{math}");
        assert!(math.contains("<mo>&gt;</mo>"), "{math}");
        assert!(math.contains("&amp;"), "{math}");
        assert_the_list(&math);
        // What the author wrote as text stays text.
        let text = inline(r"\text{<img src=x onerror=alert(1)>}")?;
        assert!(
            text.contains("&lt;img src=x onerror=alert(1)&gt;"),
            "{text}"
        );
        assert_the_list(&text);
        Ok(())
    }

    // --- The cases that must fail ---------------------------------------------

    #[test]
    fn a_malformed_formula_is_a_typed_error_and_not_a_panic() {
        for tex in [
            r"\frac{a}",
            r"\frac{1}{",
            r"x^",
            r"\begin{pmatrix} 1 & 2",
            r"\left( x",
            r"}{",
            r"\end{pmatrix}",
        ] {
            assert_eq!(inline(tex), Err(ReaderError::Formula), "{tex}");
        }
    }

    #[test]
    fn an_unknown_macro_is_an_error_and_not_a_panic() {
        for tex in [
            r"\nosuchmacro",
            r"\nosuch{x}",
            r"a + \zzz",
            r"\ce{H2O}",
            r"\boxed{x}",
        ] {
            assert_eq!(inline(tex), Err(ReaderError::Formula), "{tex}");
        }
    }

    #[test]
    fn an_empty_formula_is_an_error_or_an_empty_math_and_never_anything_else() {
        if let Ok(math) = inline("") {
            assert_the_list(&math);
        }
    }

    #[test]
    fn tex_over_ten_thousand_characters_is_refused_and_ten_thousand_is_not() -> TestResult {
        let at_the_limit = "x".repeat(10_000);
        assert_the_list(&inline(&at_the_limit)?);
        let over = "x".repeat(10_001);
        assert_eq!(inline(&over), Err(ReaderError::Formula));
        // The limit counts characters, not bytes.
        let wide = "é".repeat(10_000);
        assert_the_list(&inline(&wide)?);
        assert_eq!(inline(&"é".repeat(10_001)), Err(ReaderError::Formula));
        Ok(())
    }

    #[test]
    fn nesting_over_sixty_four_is_refused_and_sixty_four_is_not() -> TestResult {
        let nested = |depth: usize| format!("{}x{}", "{".repeat(depth), "}".repeat(depth));
        assert_the_list(&inline(&nested(64))?);
        assert_eq!(inline(&nested(65)), Err(ReaderError::Formula));
        // The same with the other two ways to open a group.
        let environments = |depth: usize| {
            format!(
                "{}x{}",
                r"\begin{matrix}".repeat(depth),
                r"\end{matrix}".repeat(depth)
            )
        };
        assert_the_list(&inline(&environments(64))?);
        assert_eq!(inline(&environments(65)), Err(ReaderError::Formula));
        let delimiters =
            |depth: usize| format!("{}x{}", r"\left(".repeat(depth), r"\right)".repeat(depth));
        assert_the_list(&inline(&delimiters(64))?);
        assert_eq!(inline(&delimiters(65)), Err(ReaderError::Formula));
        Ok(())
    }

    #[test]
    fn groups_that_close_do_not_add_up() -> TestResult {
        // A hundred groups one after the other are no deeper than one.
        for group in ["{x}", r"\left(x\right)", r"\begin{matrix}x\end{matrix}"] {
            let tex = group.repeat(100);
            assert_the_list(&inline(&tex)?);
        }
        Ok(())
    }

    #[test]
    fn an_escaped_brace_is_not_a_group() -> TestResult {
        let braces = r"\{".repeat(200);
        assert_the_list(&inline(&braces)?);
        Ok(())
    }

    // --- What the crate does that the list does not let through ---------------

    #[test]
    fn what_the_crate_writes_as_an_error_is_refused() {
        // `\boxed`, `\fbox`, `\rule`, `\phantom`, `\mod`, `\tag`: an <merror>.
        for tex in [
            r"\boxed{E=mc^2}",
            r"\fbox{x}",
            r"\rule{1em}{2pt}",
            r"\phantom{x} y",
            r"\mod{n}",
            r"\tag{1} x=y",
            r"\color{rgb(1,2,3)} x",
        ] {
            assert_eq!(inline(tex), Err(ReaderError::Formula), "{tex}");
        }
    }

    #[test]
    fn the_style_the_crate_writes_is_dropped_and_the_formula_goes_on() -> TestResult {
        for tex in [
            r"\color{red} x",
            r"\textcolor{blue}{y}",
            r"\colorbox{yellow}{z}",
            r"\fcolorbox{red}{yellow}{w}",
            r"a \quad b \! c",
            r"\hspace{-0.5em} x",
            r"\begin{aligned} a&=b \\[2ex] c&=d \end{aligned}",
            r"\begin{bmatrix} a \\[1em] b \end{bmatrix}",
        ] {
            let math = inline(tex)?;
            assert_the_list(&math);
        }
        // Only the colour is lost, not the letter that it painted.
        assert!(inline(r"\color{red} x")?.contains(">x</mi>"));
        // A space of the crate's own stays a space.
        assert!(inline(r"\hspace{1em} x")?.contains("<mspace"));
        Ok(())
    }

    #[test]
    fn what_the_crate_makes_of_the_unicode_space_in_a_dimension_is_no_panic() {
        // 402 of the 300 000 random formulas of TAR-083 made the crate panic
        // here: a string cut inside a character.
        assert_eq!(inline("\\hspace{1em\u{a0}}"), Err(ReaderError::Formula));
        assert_eq!(inline("\\hspace{1em\u{a0}} x"), Err(ReaderError::Formula));
        // And the next formula is converted as if nothing had happened.
        assert!(inline("x").is_ok());
        assert!(!IN_FORMULA.with(Cell::get));
    }

    // --- The corpora of TAR-083 ---------------------------------------------

    #[test]
    fn the_fixtures_are_the_ones_of_the_review() {
        assert_eq!(good_review().len(), 94);
        assert_eq!(good_own().len(), 34);
        assert_eq!(hostile().len(), 69);
    }

    /// What the page loses, by the list: the commands that the crate does not
    /// support (it answers with an `<merror>`), among the 94 good formulas.
    const LOST_OF_THE_REVIEW: &[&str] = &[
        r"\boxed{E=mc^2}",
        r"\rule{1em}{2pt}",
        r"\phantom{x} y",
        r"x \mod y \pmod{n} \bmod 2",
        r"\ce{H2O}",
        r"\tag{1} x=y",
        r"\color{rgb(1,2,3)} x",
    ];

    #[test]
    fn the_good_formulas_of_the_review_come_out_but_for_the_ones_the_crate_does_not_support() {
        let mut lost = Vec::new();
        for tex in good_review() {
            match inline(&tex) {
                Ok(math) => assert_the_list(&math),
                Err(why) => {
                    assert_eq!(why, ReaderError::Formula);
                    lost.push(tex);
                }
            }
        }
        assert_eq!(lost, LOST_OF_THE_REVIEW);
    }

    #[test]
    fn the_good_formulas_of_its_own_author_come_out_but_for_the_ones_the_crate_does_not_support() {
        let lost: Vec<String> = good_own()
            .into_iter()
            .filter(|tex| match inline(tex) {
                Ok(math) => {
                    assert_the_list(&math);
                    false
                }
                Err(_) => true,
            })
            .collect();
        assert_eq!(
            lost,
            [r"\rule{1em}{2pt}", r"\fbox{x}"],
            "what the crate does not support"
        );
    }

    #[test]
    fn a_hostile_formula_comes_out_as_text_or_does_not_come_out() {
        let mut passed = 0;
        for tex in hostile() {
            for display in [false, true] {
                match mathml(&tex, display) {
                    Ok(math) => {
                        assert_the_list(&math);
                        // The markup of the author is text, never an element.
                        assert!(!math.contains("<img") && !math.contains("<b>"), "{math}");
                        passed += usize::from(!display);
                    }
                    Err(why) => assert_eq!(why, ReaderError::Formula),
                }
            }
        }
        // Those that pass hold only text: the same 16 of TAR-083.
        assert_eq!(passed, 16);
    }

    #[test]
    fn the_text_of_a_hostile_formula_that_passes_is_escaped() -> TestResult {
        let math = inline(r"\operatorname{&lt;img src=x&gt;}");
        // The crate writes the entities of the author as they are; the output
        // holds them as text, never as an element.
        if let Ok(math) = math {
            assert_the_list(&math);
            assert!(!math.contains("<img"));
        }
        let math = inline(r"\text{</math><img src=x onerror=alert(1)>}")?;
        assert_the_list(&math);
        assert_eq!(math.matches("<math").count(), 1, "{math}");
        Ok(())
    }

    // --- The closed list, one rule at a time ----------------------------------

    /// The output of the crate that the list must refuse, one for each rule.
    const REFUSED: &[(&str, &str)] = &[
        (
            "an element off the list",
            r#"<math display="inline"><mi>x</mi><img src="x"></math>"#,
        ),
        (
            "an element off the list (upper case)",
            r#"<math display="inline"><MI>x</MI></math>"#,
        ),
        (
            "an element off the list (script)",
            r#"<math display="inline"><mi><script>1</script></mi></math>"#,
        ),
        (
            "an on* attribute",
            r#"<math display="inline"><mi onclick="1">x</mi></math>"#,
        ),
        (
            "an href",
            r#"<math display="inline"><mi href="javascript:1">x</mi></math>"#,
        ),
        (
            "an xlink:href",
            r#"<math display="inline"><mi xlink:href="javascript:1">x</mi></math>"#,
        ),
        (
            "a style with a url",
            r#"<math display="inline"><mi style="color: rgb(1 2 3); background: url(http://x/)">x</mi></math>"#,
        ),
        (
            "a style with only a url",
            r#"<math display="inline"><mi style="background-image: url(http://x/)">x</mi></math>"#,
        ),
        (
            "a style with a colour out of range",
            r#"<math display="inline"><mi style="color: rgb(1 2 300)">x</mi></math>"#,
        ),
        (
            "a style with the colour after the background",
            r#"<math display="inline"><mi style="background-color: rgb(1 2 3); color: rgb(1 2 3)">x</mi></math>"#,
        ),
        (
            "a style with the same colour twice",
            r#"<math display="inline"><mi style="color: rgb(1 2 3); color: rgb(1 2 3)">x</mi></math>"#,
        ),
        (
            "a style with two components",
            r#"<math display="inline"><mi style="color: rgb(1 2)">x</mi></math>"#,
        ),
        (
            "a style of space on an element that is not a space",
            r#"<math display="inline"><mi style="margin-left: -1em">x</mi></math>"#,
        ),
        (
            "a positive margin on a space",
            r#"<math display="inline"><mspace width="1em" style="margin-left: 1em" /></math>"#,
        ),
        (
            "a margin with a url on a space",
            r#"<math display="inline"><mspace width="1em" style="margin-left: -1em; background: url(http://x/)" /></math>"#,
        ),
        (
            "a height with a url on a row",
            r#"<math display="inline"><mtable><mtr style="height: 1em; background: url(http://x/)"><mtd><mi>x</mi></mtd></mtr></mtable></math>"#,
        ),
        (
            "a height with no unit on a row",
            r#"<math display="inline"><mtable><mtr style="height: 1"><mtd><mi>x</mi></mtd></mtr></mtable></math>"#,
        ),
        (
            "a dimension with a script",
            r#"<math display="inline"><mspace width="1em onload=1" /></math>"#,
        ),
        (
            "a negative height of a row",
            r#"<math display="inline"><mtable><mtr style="height: -2ex"><mtd><mi>x</mi></mtd></mtr></mtable></math>"#,
        ),
        (
            "a dimension with no number",
            r#"<math display="inline"><mspace width="em" /></math>"#,
        ),
        (
            "a dimension with no whole part",
            r#"<math display="inline"><mspace width=".5em" /></math>"#,
        ),
        (
            "a dimension with a whole part that is not digits",
            r#"<math display="inline"><mspace width="1x2em" /></math>"#,
        ),
        (
            "a dimension with a whole part of thirteen digits",
            r#"<math display="inline"><mspace width="1234567890123em" /></math>"#,
        ),
        (
            "a dimension with a fraction that is not digits",
            r#"<math display="inline"><mspace width="1.x5em" /></math>"#,
        ),
        (
            "a dimension with an empty fraction",
            r#"<math display="inline"><mspace width="1.em" /></math>"#,
        ),
        (
            "a dimension with a fraction of thirteen digits",
            r#"<math display="inline"><mspace width="1.1234567890123em" /></math>"#,
        ),
        (
            "a dimension with no unit",
            r#"<math display="inline"><mspace width="12" /></math>"#,
        ),
        (
            "a class that closes its quote",
            r#"<math display="inline"><mrow class="x&quot; onclick=&quot;1">x</mrow></math>"#,
        ),
        (
            "an xmlns of another namespace",
            r#"<math display="inline" xmlns="http://www.w3.org/1999/xhtml"><mi>x</mi></math>"#,
        ),
        (
            "an xmlns on an element that is not the root",
            r#"<math display="inline"><mi xmlns="http://www.w3.org/1998/Math/MathML">x</mi></math>"#,
        ),
        (
            "a boolean that is neither",
            r#"<math display="inline"><mo stretchy="maybe">(</mo></math>"#,
        ),
        (
            "a scriptlevel out of range",
            r#"<math display="inline"><mrow scriptlevel="3"><mi>x</mi></mrow></math>"#,
        ),
        (
            "a mathvariant that is not normal",
            r#"<math display="inline"><mi mathvariant="bold">x</mi></math>"#,
        ),
        (
            "a style with a colour with four components",
            r#"<math display="inline"><mi style="color: rgb(1 2 3 4)">x</mi></math>"#,
        ),
        (
            "a style with a colour component of four digits",
            r#"<math display="inline"><mi style="color: rgb(1 2 0003)">x</mi></math>"#,
        ),
        (
            "a style with a colour component with a sign",
            r#"<math display="inline"><mi style="color: rgb(1 2 +3)">x</mi></math>"#,
        ),
        (
            "a style with a colour component that is empty",
            r#"<math display="inline"><mi style="color: rgb(1  3)">x</mi></math>"#,
        ),
        (
            "a style with a colour component that is not a number",
            r#"<math display="inline"><mi style="color: rgb(1 2 x)">x</mi></math>"#,
        ),
        (
            "a space before the root",
            r#" <math display="inline"><mi>x</mi></math>"#,
        ),
        (
            "a class of the page",
            r#"<math display="inline"><mi class="toolbar close">x</mi></math>"#,
        ),
        (
            "a class of the crate and one of the page",
            r#"<math display="inline"><mi class="menv-hline toolbar">x</mi></math>"#,
        ),
        (
            "a display that is neither",
            r#"<math display="x"><mi>x</mi></math>"#,
        ),
        (
            "an attribute with no quote",
            r#"<math display="inline"><mi class=a>x</mi></math>"#,
        ),
        (
            "an attribute with no space after an unquoted one",
            r#"<math display="inline"><mi class=a class="b">x</mi></math>"#,
        ),
        (
            "a missing space that is not after a quote",
            r#"<math display="inline"><mi/class="a">x</mi></math>"#,
        ),
        (
            "an element that closes itself and may not",
            r#"<math display="inline"><mi /></math>"#,
        ),
        (
            "a closing tag that does not match",
            r#"<math display="inline"><mi>x</mrow></math>"#,
        ),
        (
            "an element left open",
            r#"<math display="inline"><mrow><mi>x</mi></math>"#,
        ),
        (
            "content after the root",
            r#"<math display="inline"><mi>x</mi></math><img src=x>"#,
        ),
        (
            "a second root",
            r#"<math display="inline"><math display="inline"><mi>x</mi></math></math>"#,
        ),
        (
            "text where there is none",
            r#"<math display="inline"><mrow>x</mrow></math>"#,
        ),
        (
            "a raw < that starts a tag",
            r#"<math display="inline"><mi>a<b</mi></math>"#,
        ),
        ("a raw <b>", r#"<math display="inline"><mi><b></mi></math>"#),
        (
            "a numeric reference",
            r#"<math display="inline"><mi>&#60;img&#62;</mi></math>"#,
        ),
        (
            "a named reference off the list",
            r#"<math display="inline"><mi>&copy;</mi></math>"#,
        ),
        (
            "a control character",
            "<math display=\"inline\"><mi>a\u{1}b</mi></math>",
        ),
        (
            "a comment",
            r#"<math display="inline"><!-- x --><mi>x</mi></math>"#,
        ),
        (
            "a CDATA section",
            r#"<math display="inline"><![CDATA[x]]><mi>x</mi></math>"#,
        ),
        ("a start that is not <math", r"<mi>x</mi>"),
        ("a tag that never ends", r#"<math display="inline"><mi"#),
        (
            "an element inside mi",
            r#"<math display="inline"><mi><mi>x</mi></mi></math>"#,
        ),
        (
            "an element inside mn",
            r#"<math display="inline"><mn><mrow></mrow></mn></math>"#,
        ),
        (
            "an element inside mo",
            r#"<math display="inline"><mo><mspace width="1em" /></mo></math>"#,
        ),
        (
            "an element inside mtext",
            r#"<math display="inline"><mtext><mi>x</mi></mtext></math>"#,
        ),
        (
            "an element inside ms",
            r#"<math display="inline"><ms><mi>x</mi></ms></math>"#,
        ),
        (
            "an merror",
            r#"<math display="inline"><merror><mtext>parsing error</mtext></merror></math>"#,
        ),
    ];

    #[test]
    fn the_list_refuses_each_rule() {
        for (rule, raw) in REFUSED {
            assert!(sanitize(raw).is_err(), "{rule}");
        }
    }

    /// What the crate writes and the HTML parser reads as plain text, and the
    /// text that the list writes for it.
    const ALLOWED: &[(&str, &str, &str)] = &[
        (
            "a raw > in text",
            r#"<math display="inline"><mo>></mo></math>"#,
            r#"<math display="inline"><mo>&gt;</mo></math>"#,
        ),
        (
            "a raw < before a closing tag",
            r#"<math display="inline"><mo><</mo></math>"#,
            r#"<math display="inline"><mo>&lt;</mo></math>"#,
        ),
        (
            "a raw < before a space",
            r#"<math display="inline"><mi>a< b</mi></math>"#,
            r#"<math display="inline"><mi>a&lt; b</mi></math>"#,
        ),
        (
            "a raw & that cannot start a reference",
            r#"<math display="inline"><mi>&</mi></math>"#,
            r#"<math display="inline"><mi>&amp;</mi></math>"#,
        ),
        (
            "the four references of the list",
            r#"<math display="inline"><mtext>&amp;&lt;&gt;&nbsp;</mtext></math>"#,
            "<math display=\"inline\"><mtext>&amp;&lt;&gt;\u{a0}</mtext></math>",
        ),
        (
            "two attributes with no space between them",
            r#"<math display="inline"><mo stretchy="true"minsize="1.2em" maxsize="1.2em">(</mo></math>"#,
            r#"<math display="inline"><mo stretchy="true" minsize="1.2em" maxsize="1.2em">(</mo></math>"#,
        ),
        (
            "a self-closing space",
            r#"<math display="inline"><mspace width="1em" /></math>"#,
            r#"<math display="inline"><mspace width="1em" /></math>"#,
        ),
        (
            "the namespace of MathML",
            r#"<math display="block" xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math>"#,
            r#"<math display="block" xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math>"#,
        ),
        (
            "every colour of the crate in its order, dropped",
            r#"<math display="inline"><mi style="color: rgb(255 0 7); border: 0.06em solid rgb(1 2 3); background-color: rgb(0 0 0)" class="menv-hline">x</mi></math>"#,
            r#"<math display="inline"><mi class="menv-hline">x</mi></math>"#,
        ),
        (
            "a negative space, dropped",
            r#"<math display="inline"><mspace width="-1.5em" style="margin-left: -1.5em" /></math>"#,
            r#"<math display="inline"><mspace width="-1.5em" /></math>"#,
        ),
        (
            "a gap between rows, dropped",
            r#"<math display="inline"><mtable><mtr style="height: 2ex"><mtd><mi>x</mi></mtd></mtr></mtable></math>"#,
            r#"<math display="inline"><mtable><mtr><mtd><mi>x</mi></mtd></mtr></mtable></math>"#,
        ),
    ];

    #[test]
    fn the_list_lets_through_what_the_crate_writes_and_writes_it_again() {
        for (what, raw, written) in ALLOWED {
            assert_eq!(sanitize(raw).as_deref(), Ok(*written), "{what}");
        }
    }

    #[test]
    fn what_the_list_writes_is_what_the_list_reads_again() {
        for tex in good_review().into_iter().chain(good_own()) {
            if let Ok(math) = inline(&tex) {
                assert_eq!(sanitize(&math).as_deref(), Ok(math.as_str()), "{tex}");
            }
        }
    }

    #[test]
    fn an_output_over_a_mebibyte_or_too_deep_is_refused() {
        let long = format!(
            r#"<math display="inline"><mtext>{}</mtext></math>"#,
            "a".repeat(MAX_OUTPUT_BYTES)
        );
        assert!(sanitize(&long).is_err());
        let nest = |depth: usize| {
            format!(
                r#"<math display="inline">{}<mi>x</mi>{}</math>"#,
                "<mrow>".repeat(depth),
                "</mrow>".repeat(depth)
            )
        };
        assert!(sanitize(&nest(MAX_OUTPUT_DEPTH - 2)).is_ok());
        assert!(sanitize(&nest(MAX_OUTPUT_DEPTH - 1)).is_err());
    }

    // --- The panic and the log -------------------------------------------------

    const SECRET: &str = "SECRET-ARTICLE-TEXT-7731";

    /// The child of the test of the hook: it runs only when the parent says so,
    /// with what to panic about, and the parent reads its stderr.
    #[test]
    fn the_child_of_the_hook_test() {
        let Ok(mode) = std::env::var("LECTERN_MATH_HOOK_CHILD") else {
            return;
        };
        match mode.as_str() {
            "inside" => {
                // A panic whose message holds the text, inside a conversion.
                assert!(guarded(|| panic!("{SECRET}")).is_none());
            }
            "crate" => {
                // The panic of the crate, with the text after the space.
                assert!(inline(&format!("\\hspace{{1em\u{a0}{SECRET}}}")).is_err());
            }
            _ => {
                // The control: the same panic outside a conversion goes
                // through the hook that was there before.
                assert!(guarded(|| ()).is_some());
                assert!(panic::catch_unwind(|| panic!("{SECRET}")).is_err());
            }
        }
    }

    /// The bombs of the review of TAR-092, which killed the process while the
    /// macros were let through: they run in a child that is given little
    /// memory, so that a regression fails a test and does not take the runner
    /// with it.
    const STACK_BOMB: &str = include_str!("fixtures/math/bombs/stackbomb.tex");
    const MEMORY_BOMB: &str = include_str!("fixtures/math/bombs/membomb.tex");

    #[test]
    fn the_child_of_the_bomb_test() {
        let Ok(mode) = std::env::var("LECTERN_MATH_BOMB_CHILD") else {
            return;
        };
        if mode == "macros" {
            for bomb in [STACK_BOMB, MEMORY_BOMB] {
                assert_eq!(inline(bomb), Err(ReaderError::Formula));
            }
        } else {
            // No group opens, so only the crate's own recursion is at
            // work: a thousand `\sqrt` in a row overflowed the 2 MiB
            // stack of a test thread. It must answer, with a formula or
            // with an error, in the memory it is given.
            for command in [
                r"\sqrt",
                r"\frac",
                r"\mathbf",
                r"\overline",
                r"\hat",
                r"\not",
                r"\binom",
                r"\substack",
                r"\sideset",
                r"\genfrac",
                r"x^",
                r"\left(",
                r"\sqrt[",
                r"&",
                r"\\",
                r"{c}",
            ] {
                let tex = command.repeat(10_000 / command.len());
                if let Ok(math) = inline(&tex) {
                    assert_the_list(&math);
                }
            }
            let columns = format!("\\begin{{array}}{{{}}} a \\end{{array}}", "c".repeat(9_900));
            if let Ok(math) = inline(&columns) {
                assert_the_list(&math);
            }
        }
    }

    /// Runs the child with a limit of memory (800 MB of address space, which
    /// the test binary and its thread of 64 MiB need a third of), and says
    /// what happened to it.
    fn run_in_a_small_memory(test: &str, variable: &str, mode: &str) -> (bool, String) {
        let output = Command::new("sh")
            .arg("-c")
            .arg("ulimit -v 800000 && exec \"$0\" \"$@\"")
            .arg(std::env::current_exe().expect("the test binary"))
            .args([test, "--exact", "--nocapture", "--test-threads=1"])
            .env(variable, mode)
            .output()
            .expect("a child that starts");
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    #[test]
    fn the_macros_are_refused_before_the_crate_sees_them() {
        for bomb in [STACK_BOMB, MEMORY_BOMB] {
            assert!(too_big(bomb));
        }
        // The six names, written here and not read from the list that is tested.
        for name in [
            "\\def",
            "\\let",
            "\\futurelet",
            "\\newcommand",
            "\\renewcommand",
            "\\providecommand",
        ] {
            assert!(too_big(name), "{name}");
            assert!(too_big(&format!("x {name}\\a{{x}}")), "{name}");
            // A comment or a group hides nothing: the search is on the text.
            assert!(too_big(&format!("%\n{name}")), "{name}");
            assert!(too_big(&format!("{{{{{name}}}}}")), "{name}");
        }
        assert_eq!(MACROS.len(), 6);
        assert_eq!(inline(r"\def\a{x}\a"), Err(ReaderError::Formula));
        assert_eq!(inline(r"\newcommand{\a}{x}\a"), Err(ReaderError::Formula));
        assert_eq!(inline(r"\let\a=x"), Err(ReaderError::Formula));
    }

    #[test]
    fn the_bombs_of_the_review_do_not_bring_the_process_down() {
        for (mode, what) in [
            ("macros", "the macro bombs"),
            ("piles", "the piles of commands"),
        ] {
            let (ok, stderr) = run_in_a_small_memory(
                "reader::math::tests::the_child_of_the_bomb_test",
                "LECTERN_MATH_BOMB_CHILD",
                mode,
            );
            assert!(ok, "{what} killed the child: {stderr}");
        }
    }

    #[test]
    fn the_space_of_a_formula_is_cut_at_about_a_hundred_em() -> TestResult {
        assert!(inline(r"\hspace{100em} x")?.contains("<mspace"));
        assert_eq!(inline(r"\hspace{101em} x"), Err(ReaderError::Formula));
        assert!(inline(r"\hspace{1000pt} x").is_ok());
        assert_eq!(inline(r"\hspace{1010pt} x"), Err(ReaderError::Formula));
        assert_eq!(inline(r"\hspace{15in} x"), Err(ReaderError::Formula));
        assert_eq!(inline(r"\hspace{36cm} x"), Err(ReaderError::Formula));
        assert_eq!(inline(r"\kern 99999em x"), Err(ReaderError::Formula));
        Ok(())
    }

    fn stderr_of_the_child(mode: &str) -> Result<String, Box<dyn std::error::Error>> {
        let output = Command::new(std::env::current_exe()?)
            .args([
                "reader::math::tests::the_child_of_the_hook_test",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("LECTERN_MATH_HOOK_CHILD", mode)
            .output()?;
        assert!(output.status.success(), "the child failed ({mode})");
        Ok(String::from_utf8_lossy(&output.stderr).into_owned())
    }

    #[test]
    fn a_panic_inside_a_conversion_never_prints_its_message() -> TestResult {
        // The control first: outside a conversion the message is printed, so
        // that the others show a hook and not a child that prints nothing.
        assert!(stderr_of_the_child("outside")?.contains(SECRET));
        assert!(!stderr_of_the_child("inside")?.contains(SECRET));
        assert!(!stderr_of_the_child("crate")?.contains(SECRET));
        Ok(())
    }
}
