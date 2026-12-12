// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A `<math>` of the page, read before any HTML parser sees it: as the TeX
//! it was made from, when it says, and as one line of plain text that keeps
//! its meaning: `(a)/(b)`, `x_i^2`, `√(x)`.
//!
//! The tags are read in one pass and the text is written as they come, so
//! that a formula takes the time of its length. Both texts are as escaped as
//! the page wrote them.

use std::borrow::Cow;

use super::balance::{
    attribute, closes_paragraph, ends_foreign, is_special, Token, Tokens, RAW_TEXT, VOID,
};

/// How deep the elements of a formula nest. The text of those beyond stays.
const MAX_DEPTH: usize = 256;

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Math {
    pub(super) tex: String,
    pub(super) plain: String,
    /// Is not as a formula should be: it has text between its elements, or
    /// elements in its TeX, or no end. Only the plain text has all of it.
    pub(super) is_broken: bool,
}

/// The operators that are not seen: a function applied to what follows, and
/// a product, a list or a sum between its neighbours.
const APPLY: &[&str] = &["\u{2061}", "&#x2061;", "&#8289;", "&af;", "&applyfunction;"];
const UNSEEN: &[&str] = &[
    "\u{2062}",
    "&#x2062;",
    "&#8290;",
    "&it;",
    "&invisibletimes;",
    "\u{2063}",
    "&#x2063;",
    "&#8291;",
    "&ic;",
    "&invisiblecomma;",
    "\u{2064}",
    "&#x2064;",
    "&#8292;",
];

/// What an element of a formula is for its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Holds text: a variable, a number, an operator, words.
    Token,
    /// Holds elements, of which each has its place.
    Frame,
    /// Holds the TeX.
    Tex,
    /// Is not shown.
    Silent,
}

struct Part<'a> {
    name: Cow<'a, str>,
    role: Role,
    /// Whether HTML goes inside, as the standard says.
    holds_html: bool,
    /// How many elements started in it, and how many of them are scripts.
    children: usize,
    scripts: usize,
    /// Where it starts, with what its place asked for before it, and where
    /// the parenthesis is that it may not need.
    start: usize,
    parenthesis: Option<usize>,
    /// What comes after it.
    close: String,
    /// How much was written before it.
    written: usize,
    /// Where the scripts that go before the base start.
    prescripts: Option<usize>,
}

/// What the text ends with, to tell two words from one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Last {
    Other,
    Letter,
    Number,
    /// A function, or a script: the letter that comes next is not part of it.
    Word,
    /// Words of a sentence.
    Text,
}

struct Reader<'a> {
    math: Math,
    open: Vec<Part<'a>>,
    /// The start tags beyond [`MAX_DEPTH`] whose end tags are still to come.
    beyond: usize,
    token: String,
    /// How many tokens, signs and frames were written.
    written: usize,
    last: Last,
}

/// Reads the formula whose start tag was just read, up to its end tag or to
/// the first one that has no place in it. `last_svg_end` is where the last
/// `</svg>` of the page starts.
pub(super) fn read(tokens: &mut Tokens<'_>, last_svg_end: usize) -> Math {
    let mut reader = Reader {
        math: Math::default(),
        open: Vec::new(),
        beyond: 0,
        token: String::new(),
        written: 0,
        last: Last::Other,
    };
    loop {
        let start = tokens.at;
        match tokens.next_token() {
            Some(Token::Text(text)) => reader.text(text),
            Some(Token::Start { name, attributes }) => {
                let holds_html = reader.open.last().is_some_and(|part| part.holds_html);
                // Not even inside its words does a formula have blocks.
                if closes_paragraph(&name) || (!holds_html && ends_foreign(&name, attributes)) {
                    tokens.at = start;
                    break;
                }
                if name == "svg" && !attributes.ends_with('/') {
                    tokens.skip_svg(last_svg_end);
                } else if holds_html && RAW_TEXT.contains(&&*name) {
                    tokens.skip_raw_text(&name);
                } else if holds_html && VOID.contains(&&*name) {
                    reader.token.push(' ');
                } else {
                    reader.start(name, attributes);
                }
            }
            Some(Token::End(name)) => {
                if reader.beyond > 0 {
                    reader.beyond -= 1;
                } else if let Some(at) = reader.open.iter().rposition(|part| part.name == name) {
                    reader.close_to(at);
                } else if name == "math" {
                    reader.close_to(0);
                    return reader.math;
                } else if name == "br" || is_special(&name) {
                    tokens.at = start;
                    break;
                }
            }
            Some(Token::Comment) => {}
            None => break,
        }
    }
    reader.math.is_broken = true;
    reader.close_to(0);
    reader.math
}

impl<'a> Reader<'a> {
    fn text(&mut self, text: &str) {
        let text = if text == "<" { "&lt;" } else { text };
        match self.open.last().map_or(Role::Frame, |part| part.role) {
            Role::Token => self.token.push_str(text),
            Role::Tex => self.math.tex.push_str(text),
            Role::Silent => {}
            Role::Frame => {
                if !text.trim().is_empty() {
                    self.math.is_broken = true;
                    self.math.plain.push_str(text);
                    self.written += 1;
                    self.last = if text.ends_with(char::is_whitespace) {
                        Last::Other
                    } else {
                        Last::Word
                    };
                }
            }
        }
    }

    fn start(&mut self, name: Cow<'a, str>, attributes: &str) {
        if self.open.len() >= MAX_DEPTH {
            self.beyond += usize::from(!attributes.ends_with('/'));
            return;
        }
        let around = self.open.last().map_or(Role::Frame, |part| part.role);
        let encoding = || {
            attribute(attributes, "encoding")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
        };
        self.math.is_broken |= around == Role::Tex;
        let role = match (&*name, around) {
            (_, Role::Silent | Role::Tex) => Role::Silent,
            (_, Role::Token)
            | ("ci" | "cn" | "csymbol" | "mi" | "mn" | "mo" | "ms" | "mtext", _) => Role::Token,
            ("annotation", _) => {
                let is_tex = matches!(
                    &*encoding(),
                    "application/x-tex" | "application/x-latex" | "latex" | "tex"
                );
                // One is enough.
                if is_tex && self.math.tex.trim().is_empty() {
                    Role::Tex
                } else {
                    Role::Silent
                }
            }
            ("annotation-xml" | "mphantom" | "script" | "style", _) => Role::Silent,
            _ => Role::Frame,
        };
        let start = self.math.plain.len();
        let mut part = Part {
            holds_html: role == Role::Token
                || (name == "annotation-xml"
                    && matches!(&*encoding(), "text/html" | "application/xhtml+xml")),
            name,
            role,
            children: 0,
            scripts: 0,
            start,
            parenthesis: None,
            close: String::new(),
            written: self.written,
            prescripts: None,
        };
        // What is not seen still has its place: the script after it is the
        // second one, not the first.
        if around == Role::Frame
            && (matches!(role, Role::Frame | Role::Token) || part.name == "mphantom")
        {
            self.place(&mut part);
            match &*part.name {
                "msqrt" => {
                    self.write_sign("√(");
                    part.close.insert(0, ')');
                }
                "mfenced" => {
                    let fence = |name, default: &'static str| {
                        let fence = attribute(attributes, name).unwrap_or(default);
                        fence.replace('<', "&lt;")
                    };
                    self.write_sign(&fence("open", "("));
                    part.close.insert_str(0, &fence("close", ")"));
                }
                "mspace" => self.write_sign(" "),
                _ => {}
            }
        }
        let is_empty = attributes.ends_with('/');
        self.open.push(part);
        if is_empty {
            self.close_to(self.open.len() - 1);
        }
    }

    /// Writes what `part` needs before it, by its place in the element
    /// around.
    fn place(&mut self, part: &mut Part<'a>) {
        let Some(around) = self.open.last_mut() else {
            return;
        };
        around.children += 1;
        let script = match (&*around.name, around.children) {
            ("msub" | "msubsup" | "munder" | "munderover", 2) => "_",
            ("msup" | "mover", 2) | ("msubsup" | "munderover", 3) => "^",
            ("mmultiscripts", 2..) => {
                if part.name == "mprescripts" {
                    around.prescripts = Some(self.math.plain.len());
                    around.scripts = 0;
                    return;
                }
                around.scripts += 1;
                if around.scripts % 2 == 1 {
                    "_"
                } else {
                    "^"
                }
            }
            _ => "",
        };
        if !script.is_empty() {
            self.write_sign(script);
            if part.role != Role::Token {
                part.parenthesis = Some(self.math.plain.len());
                self.write_sign("(");
                part.close.push(')');
            }
            // Neither counts for what is inside.
            part.written = self.written;
            return;
        }
        let (before, after) = match (&*around.name, around.children) {
            ("mfrac" | "mroot", 1) => ("(", ")"),
            ("mfrac", 2) => ("/(", ")"),
            ("mroot", 2) => ("^(1/", ")"),
            ("mtable", 2..) => ("; ", ""),
            ("mfenced" | "mlabeledtr" | "mtr", 2..) => (", ", ""),
            _ => return,
        };
        self.write_sign(before);
        part.close.push_str(after);
    }

    fn close_to(&mut self, depth: usize) {
        while self.open.len() > depth {
            let Some(part) = self.open.pop() else {
                return;
            };
            let is_outermost = self.open.last().is_none_or(|part| part.role == Role::Frame);
            if part.role == Role::Token && is_outermost {
                let token = std::mem::take(&mut self.token);
                self.write_token(&token, &part.name);
            }
            // Or the base, which only a broken formula leaves without scripts.
            let is_script = self.open.last().is_some_and(|around| {
                matches!(
                    &*around.name,
                    "mmultiscripts"
                        | "mover"
                        | "msub"
                        | "msubsup"
                        | "msup"
                        | "munder"
                        | "munderover"
                )
            });
            let written = self.written - part.written;
            if is_script && written == 0 {
                self.math.plain.truncate(part.start);
                continue;
            }
            match part.parenthesis {
                Some(at) if written == 1 => {
                    self.math.plain.remove(at);
                }
                _ if part.close.is_empty() => {}
                _ => self.write_sign(&part.close),
            }
            if let Some(at) = part.prescripts {
                let before = self.math.plain.split_off(at);
                self.math.plain.insert_str(part.start, &before);
            }
            if is_script && (part.close.is_empty() || written == 1) {
                self.last = Last::Word;
            }
        }
    }

    fn write_sign(&mut self, sign: &str) {
        self.math.plain.push_str(sign);
        self.written += 1;
        self.last = Last::Other;
    }

    /// Writes the text of a token, apart from the one before when together
    /// they would be read as another: `sin x`, not `sinx`.
    fn write_token(&mut self, token: &str, element: &str) {
        let token = token.replace("&nbsp;", " ");
        let token = token.trim();
        let Some(first) = token.chars().next() else {
            return;
        };
        if element == "mo" {
            let name = token.to_ascii_lowercase();
            if APPLY.contains(&&*name) {
                self.last = Last::Word;
                return;
            }
            if UNSEEN.contains(&&*name) {
                return;
            }
        }
        let kind = if element == "mtext" {
            Last::Text
        } else if first.is_alphabetic() && token.chars().nth(1).is_some() {
            Last::Word
        } else if token.ends_with(char::is_numeric) {
            Last::Number
        } else if first.is_alphabetic() || (first == '&' && element != "mo") {
            Last::Letter
        } else {
            Last::Other
        };
        let is_apart = match (self.last, kind) {
            (Last::Other, Last::Text) => self.math.plain.ends_with(|char| !"([ ".contains(char)),
            (Last::Text, Last::Other) => !token.starts_with([')', ']', ',', '.', ';', ':']),
            (Last::Other, _)
            | (_, Last::Other)
            | (Last::Letter, Last::Letter | Last::Number)
            | (Last::Number, Last::Letter) => false,
            _ => true,
        };
        if is_apart {
            self.math.plain.push(' ');
        }
        self.math.plain.push_str(token);
        self.written += 1;
        self.last = kind;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn math(html: &str) -> (Math, &str) {
        let html = html.strip_prefix("<math>").unwrap();
        let mut tokens = Tokens::new(html);
        let math = read(&mut tokens, html.rfind("</svg").unwrap_or(0));
        (math, &html[tokens.at..])
    }

    #[track_caller]
    fn check(inside: &str, plain: &str) {
        let html = format!("<math>{inside}</math>a");
        let (math, rest) = math(&html);
        assert_eq!(math.plain, plain, "{inside}");
        assert_eq!(rest, "a", "{inside}");
    }

    #[test]
    fn plain_text_keeps_the_meaning() {
        let x = "<mi>x</mi>";
        let sum = "<mrow><mi>n</mi><mo>+</mo><mn>1</mn></mrow>";
        for (inside, plain) in [
            (x.to_owned(), "x"),
            (
                "<mfrac><mrow><mi>δ</mi><mi>Q</mi></mrow><mi>T</mi></mfrac>".to_owned(),
                "(δQ)/(T)",
            ),
            (format!("<msup>{x}<mn>2</mn></msup>{x}"), "x^2 x"),
            (format!("<msup>{x}{sum}</msup>{x}"), "x^(n+1)x"),
            (format!("<msup>{x}<mrow><mn>2</mn></mrow></msup>"), "x^2"),
            (format!("<msub>{x}<mi>max</mi></msub>"), "x_max"),
            (
                format!("<msubsup>{x}<mi>i</mi><mn>2</mn></msubsup>"),
                "x_i^2",
            ),
            (
                format!("<munderover><mo>∑</mo>{sum}<mi>N</mi></munderover>{x}"),
                "∑_(n+1)^N x",
            ),
            (format!("<mover>{x}<mo>→</mo></mover>"), "x^→"),
            (format!("<msup>{x}<mrow></mrow></msup>"), "x"),
            (format!("<msqrt>{x}<mo>+</mo><mn>1</mn></msqrt>"), "√(x+1)"),
            (format!("<mroot>{x}<mn>3</mn></mroot>"), "(x)^(1/3)"),
            (
                "<mmultiscripts><mi>C</mi><mprescripts/><none/><mn>14</mn></mmultiscripts>"
                    .to_owned(),
                "^14C",
            ),
            (
                "<mmultiscripts><mi>F</mi><mn>1</mn><none/><mprescripts/><mn>2</mn><none/>\
                 </mmultiscripts>"
                    .to_owned(),
                "_2F_1",
            ),
            (
                "<mrow><mo>(</mo><mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>2</mn></mtd></mtr>\
                 <mtr><mtd><mn>3</mn></mtd><mtd><mn>4</mn></mtd></mtr></mtable><mo>)</mo></mrow>"
                    .to_owned(),
                "(1, 2; 3, 4)",
            ),
            (format!("<mfenced>{x}<mi>y</mi></mfenced>"), "(x, y)"),
            (
                format!("<mfenced open=\"[\" close='<'>{x}</mfenced>"),
                "[x&lt;",
            ),
            (format!("<mn>2</mn><mi>sin</mi>{x}<mi>y</mi>"), "2 sin xy"),
            (
                format!("{x}<mtext> if </mtext><mi>y</mi><mo>&gt;</mo><mn>0</mn>"),
                "x if y&gt;0",
            ),
            (
                format!("{x}<mtext>&nbsp;if&nbsp;</mtext><mo>−</mo><mi>y</mi><mtext>a</mtext>"),
                "x if −y a",
            ),
            (
                "<mo>(</mo><mtext>a</mtext><mo>)</mo><mo>=</mo><mtext>b</mtext>".to_owned(),
                "(a)= b",
            ),
            (
                format!("{x}<mo> &lt; </mo><mn>1</mn><mn>2</mn>"),
                "x&lt;1 2",
            ),
            (format!("<mphantom>{x}</mphantom><mi>y</mi>"), "y"),
            (format!("<mtext>a <b>b</b><br>c</mtext>{x}"), "a b c x"),
            (
                "<mi>a</mi> <mo>&InvisibleTimes;</mo>\n <mi>b</mi>".to_owned(),
                "ab",
            ),
            (format!("<mi>f</mi><mo>&#x2061;</mo>{x}"), "f x"),
            (
                format!("<mi>f</mi><mo>\u{2061}</mo><mo>(</mo>{x}<mo>)</mo>"),
                "f(x)",
            ),
            (
                format!("<msup>{x}<mn>2</mn></msup><mo>\u{2062}</mo><mi>&alpha;</mi>"),
                "x^2 &alpha;",
            ),
            (
                format!("<msup>{x}<mo>′</mo></msup><mo>&lt;</mo>{x}"),
                "x^′&lt;x",
            ),
            ("a <mi>b</mi> c".to_owned(), "a b c"),
        ] {
            check(&inside, plain);
        }
    }

    #[test]
    fn each_element_is_what_it_shows() {
        let x = "<mi>x</mi>";
        for (inside, plain) in [
            (format!("{x}<mspace/><mi>y</mi>"), "x y"),
            ("<mo><</mo>".to_owned(), "&lt;"),
            (format!("<style>a</style><script>b</script>{x}"), "x"),
            (
                format!("{x}<annotation-xml encoding=\"text/html\"><b>y</b></annotation-xml>"),
                "x",
            ),
            // Elements inside a token are its text.
            ("<mtext>a<mi>b</mi>c</mtext>".to_owned(), "abc"),
            ("<mi>a<msqrt>b</msqrt></mi>".to_owned(), "ab"),
            ("<mi>a<style>b</style>c</mi>".to_owned(), "ac"),
            // What is not seen keeps its place.
            (
                format!("<msubsup>{x}<mphantom><mn>0</mn></mphantom><mn>2</mn></msubsup>"),
                "x^2",
            ),
            (
                format!("<mmultiscripts>{x}<mi>a</mi><mprescripts/><mi>b</mi></mmultiscripts>"),
                "_bx_a",
            ),
            (
                format!("<mfrac><mfenced open='[' close=']'>{x}</mfenced><mi>y</mi></mfrac>"),
                "([x])/(y)",
            ),
        ] {
            check(&inside, plain);
        }
    }

    #[test]
    fn the_tex_is_read_once() {
        let tex = |encoding: &str, tex: &str| {
            format!("<annotation encoding=\"{encoding}\">{tex}</annotation>")
        };
        let read = |inside: String| {
            let html = format!("<math>{inside}</math>");
            let (math, _) = math(&html);
            (math.tex, math.plain, math.is_broken)
        };
        let both = |tex: &str, plain: &str, broken| (tex.to_owned(), plain.to_owned(), broken);
        assert_eq!(
            read(format!(
                "<semantics><mi>x</mi>{}{}{}<annotation-xml encoding=\"MathML-Content\">\
                 <ci>y</ci></annotation-xml></semantics>",
                tex("text/plain", "ex"),
                tex("application/x-tex", "x &lt; 1"),
                tex("TeX", "z")
            )),
            both("x &lt; 1", "x", false)
        );
        // Words of the page taken for a part of the formula.
        assert_eq!(
            read(format!("<mi>x</mi>{} and so on", tex("TeX", "x"))),
            both("x", "x and so on", true)
        );
        assert!(read(tex("TeX", "x<script>y</script>")).2);
        assert!(math("<math><mi>x</mi>").0.is_broken);
    }

    #[test]
    fn an_unclosed_formula_ends_before_the_page_goes_on() {
        for (html, plain, rest) in [
            ("<math><mi>x</mi><p>a</p>", "x", "<p>a</p>"),
            ("<math><mi>x<p>a</p>", "x", "<p>a</p>"),
            ("<math><mi>x</mi></p>a", "x", "</p>a"),
            ("<math><mi>x</mi><b>a</b>", "x", "<b>a</b>"),
            ("<math><mi>x</mi></i></mrow>", "x", ""),
            ("<math><mrow><mi>x", "x", ""),
            (
                "<math><mi>x</mi><svg><text>a</text></svg></math>b",
                "x",
                "b",
            ),
        ] {
            let (math, left) = math(html);
            assert_eq!((math.plain.as_str(), left), (plain, rest), "{html}");
        }
    }

    #[test]
    fn a_deep_formula_keeps_its_text() {
        let deep = 5000;
        let html = format!(
            "<math>{}<mi>x</mi>{}<mi>y</mi></math>",
            "<mrow>".repeat(deep),
            "</mrow>".repeat(deep)
        );
        assert_eq!(math(&html).0.plain, "x y");
        // The end tags of what is too deep close nothing else.
        let html = format!(
            "<math>{}<mfrac><mrow><mrow><mspace/><mi>a</mi></mrow></mrow><mi>b</mi></mfrac></math>",
            "<mrow>".repeat(MAX_DEPTH - 2)
        );
        assert_eq!(math(&html).0.plain, "(a)/(b)");
    }
}
