// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn all(source: &str) -> Vec<Token<'_>> {
    tokens(source).collect()
}

fn open(token: &Token<'_>) -> Open<'static> {
    let Token::Open(tag) = token else {
        panic!("not an opening tag: {token:?}");
    };
    Open {
        name: tag.name.clone(),
        attributes: tag
            .attributes
            .iter()
            .map(|(name, value)| (name.clone(), Cow::Owned(value.to_string())))
            .collect(),
        self_closing: tag.self_closing,
        source: "",
    }
}

fn pairs(tag: &Open<'_>) -> Vec<(String, String)> {
    tag.attributes
        .iter()
        .map(|(name, value)| (name.clone(), value.to_string()))
        .collect()
}

fn text(chunks: &[Token<'_>]) -> String {
    chunks
        .iter()
        .map(|token| match token {
            Token::Text(text) => (*text).to_owned(),
            other => format!("[{other:?}]"),
        })
        .collect()
}

// --- The reader ---------------------------------------------------------------

#[test]
fn text_and_a_tag_are_apart() {
    let found = all("a <b>c</b> d");
    assert_eq!(found.len(), 5);
    assert_eq!(found[0], Token::Text("a "));
    assert_eq!(open(&found[1]).name, "b");
    assert_eq!(found[2], Token::Text("c"));
    assert_eq!(
        found[3],
        Token::Close {
            name: "b".into(),
            source: "</b>"
        }
    );
    assert_eq!(found[4], Token::Text(" d"));
}

#[test]
fn the_names_are_in_lower_case() {
    let found = all("<A HREF=\"x\"></A>");
    let tag = open(&found[0]);
    assert_eq!(tag.name, "a");
    assert_eq!(pairs(&tag), [("href".to_owned(), "x".to_owned())]);
    assert_eq!(
        found[1],
        Token::Close {
            name: "a".into(),
            source: "</A>"
        }
    );
}

#[test]
fn the_attributes_come_as_the_parser_reads_them() {
    let found = all("<img src=\"a b\" alt='x' width=10 hidden data-x = \"y\" >");
    let tag = open(&found[0]);
    assert_eq!(
        pairs(&tag),
        [
            ("src", "a b"),
            ("alt", "x"),
            ("width", "10"),
            ("hidden", ""),
            ("data-x", "y"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
    );
    assert!(!tag.self_closing);
    assert_eq!(found.len(), 1);
}

#[test]
fn the_references_of_a_value_are_read() {
    let found = all("<a title=\"a &amp; b &lt;c&gt; &#34;d&#x22; &copy;\">");
    assert_eq!(
        open(&found[0]).attribute("title"),
        Some("a & b <c> \"d\" &copy;")
    );
}

#[test]
fn the_first_of_two_attributes_with_one_name_answers() {
    let found = all("<a href=\"1\" href=\"2\">");
    let tag = open(&found[0]);
    assert_eq!(tag.attribute("href"), Some("1"));
    assert_eq!(tag.attributes.len(), 2);
}

#[test]
fn a_tag_that_closes_itself_says_so() {
    let found = all("<br/><br /><hr class=\"a\"/>");
    assert_eq!(found.len(), 3);
    assert!(found.iter().all(|token| open(token).self_closing));
}

#[test]
fn a_closing_tag_may_have_space_before_its_end() {
    assert_eq!(
        all("</p >"),
        [Token::Close {
            name: "p".into(),
            source: "</p >"
        }]
    );
}

#[test]
fn what_is_not_clearly_a_tag_is_text() {
    for source in [
        "a < b",
        "a <3 b",
        "<",
        "< b>",
        "<b",
        "<b attr=\"x>",
        "<b attr=x\"y>",
        // An unquoted value with a backtick: old parsers took it as a quote.
        "<b attr=x`y>",
        "<b attr=`x`>",
        // The name of the tag goes on up to a space, so these are not `b`.
        "<b@x>",
        "<img:src=x>",
        "<b;onclick=x>",
        "<b/ >",
        "</>",
        "</ b>",
        "</b c>",
        "<!DOCTYPE html>",
        "<![CDATA[x]]>",
        "<?php x ?>",
        "<b a='x",
        "<b a=",
        "<b a",
    ] {
        let found = all(source);
        assert!(
            found.iter().all(|token| matches!(token, Token::Text(_))),
            "{source:?} became {found:?}"
        );
        // Every byte is somewhere: nothing is lost.
        assert_eq!(text(&found), source, "{source:?}");
    }
}

#[test]
fn a_stray_opening_is_text_and_the_tag_after_it_is_a_tag() {
    for source in ["<<b>", "<b <c>", "<b a=<c>>"] {
        let found = all(source);
        // The `<` that starts nothing is text, and so is what follows it up to
        // the next `<`, which does start a tag.
        assert_eq!(found[0], Token::Text("<"), "{source}");
        let tags: Vec<_> = found
            .iter()
            .filter(|token| matches!(token, Token::Open(_)))
            .collect();
        assert_eq!(tags.len(), 1, "{source}");
    }
}

#[test]
fn a_space_may_be_missing_after_a_quote_and_nowhere_else() {
    let found = all("<mo stretchy=\"true\"minsize=\"1em\">");
    assert_eq!(open(&found[0]).attributes.len(), 2);
    assert!(matches!(all("<b a=x b=y>")[0], Token::Open(_)));
    assert!(matches!(all("<b a=x\"b\">")[0], Token::Text(_)));
}

#[test]
fn a_comment_is_a_token_that_shows_nothing() {
    let found = all("a<!-- <script> -->b");
    assert_eq!(found, [Token::Text("a"), Token::Comment, Token::Text("b")]);
    assert_eq!(all("<!---->"), [Token::Comment]);
    assert_eq!(all("<!-- --><!-- -->"), [Token::Comment, Token::Comment]);
}

#[test]
fn a_comment_that_never_ends_is_text() {
    let found = all("<!-- never closed <img src=x>");
    assert_eq!(text(&found[..1]), "<");
    assert!(matches!(found[1], Token::Text("!-- never closed ")));
    assert_eq!(open(&found[2]).name, "img");
}

#[test]
fn a_tag_longer_than_the_limit_is_text() {
    // The numbers are written out: a limit that moves must move the test too.
    let long = format!("<a title=\"{}\">", "x".repeat(2048));
    assert!(all(&long)
        .iter()
        .all(|token| matches!(token, Token::Text(_))));
    let short = format!("<a title=\"{}\">", "x".repeat(2048 - 20));
    assert!(matches!(all(&short)[0], Token::Open(_)));
}

/// `count` attributes with a name of their own, as the text of a tag.
fn many_attributes(count: usize) -> String {
    let mut out = String::new();
    for n in 0..count {
        out.push_str(" a");
        out.push_str(&n.to_string());
        out.push_str("=1");
    }
    out
}

#[test]
fn a_tag_with_too_many_attributes_is_text() {
    let attributes = many_attributes(MAX_ATTRIBUTES + 1);
    assert!(matches!(
        all(&format!("<b{attributes}>"))[0],
        Token::Text("<")
    ));
    let attributes = many_attributes(MAX_ATTRIBUTES);
    assert!(matches!(
        all(&format!("<b{attributes}>"))[0],
        Token::Open(_)
    ));
}

#[test]
fn a_source_made_of_openings_is_read_in_time() {
    // Each of these is a tag that never ends, and none may make the reader
    // read the rest of the source again.
    for piece in ["<a ", "<!--", "<a b=\"", "<a b='", "<a b=", "</a", "<a b"] {
        let source = piece.repeat(200_000);
        let started = std::time::Instant::now();
        let found = all(&source);
        // A reader that looks for the end again at each opening takes minutes
        // here; this one takes a few milliseconds, so the bound is not close.
        let took = started.elapsed();
        assert!(took.as_secs() < 5, "{piece:?} took {took:?}");
        assert!(!found.is_empty());
        assert_eq!(text(&found), source);
    }
}

#[test]
fn multibyte_text_is_cut_only_between_characters() {
    let found = all("ação <b>ح</b> é<i x=\"ç\">");
    assert_eq!(found[0], Token::Text("ação "));
    assert_eq!(found[2], Token::Text("ح"));
    assert_eq!(open(&found[5]).attribute("x"), Some("ç"));
}

// --- The text -----------------------------------------------------------------

fn escaped(text: &str) -> String {
    let mut out = String::new();
    escape_text(&mut out, text);
    out
}

fn escaped_attribute(value: &str) -> String {
    let mut out = String::new();
    escape_attribute(&mut out, value);
    out
}

#[test]
fn the_text_is_escaped() {
    assert_eq!(escaped("a < b && c > d"), "a &lt; b &amp;&amp; c &gt; d");
    assert_eq!(escaped("\"'"), "\"'");
    assert_eq!(escaped("ação\tx\ny"), "ação\tx\ny");
}

#[test]
fn a_value_is_escaped_with_its_quotes() {
    assert_eq!(escaped_attribute("a\"b<c>&'"), "a&quot;b&lt;c&gt;&amp;'");
}

#[test]
fn the_controls_are_taken_out() {
    assert_eq!(
        escaped("a\0b\u{1b}c\u{7f}d\u{85}e"),
        "a\u{fffd}b\u{fffd}c\u{fffd}d\u{fffd}e"
    );
    assert_eq!(escaped("a\r\nb\rc"), "a\nbc");
}

#[test]
fn the_references_are_read() {
    assert_eq!(
        decode("a &amp; b &lt; &gt; &quot; &apos; &nbsp;|"),
        "a & b < > \" ' \u{a0}|"
    );
    assert_eq!(decode("&#10;&#x41;&#X42;&#9;"), "\nAB\t");
    assert_eq!(decode("&amp;amp;"), "&amp;");
    assert_eq!(decode("no references"), "no references");
    // The `;` may come as far as the twelfth byte.
    assert_eq!(decode("&#000000065;"), "A");
}

#[test]
fn what_is_not_a_reference_stays_as_it_is() {
    for source in [
        "&",
        "&;",
        "&x",
        "&amp",
        "&copy;",
        "&#;",
        "&#x;",
        "&#0;",
        "&#27;",
        "&#x7f;",
        "&#x110000;",
        "&#xd800;",
        "&#99999999999;",
        "& amp;",
        // The `;` is past the twelfth byte: it is not looked for.
        "&#00000000065;",
        "&#x0000000041;",
    ] {
        assert_eq!(decode(source), source, "{source:?}");
    }
}

// --- The formula --------------------------------------------------------------

const MATH: &str = "xmlns=\"http://www.w3.org/1998/Math/MathML\"";

fn math(inner: &str) -> String {
    format!("<math {MATH} display=\"inline\">{inner}</math>")
}

#[test]
fn a_formula_of_the_list_is_rebuilt() {
    for inner in [
        "<mi>x</mi>",
        "<msup><mi>x</mi><mn>2</mn></msup>",
        "<mfrac><mrow><mi>a</mi><mo>+</mo><mn>1</mn></mrow><msqrt><mi>b</mi></msqrt></mfrac>",
        "<mtable><mtr><mtd><mi>a</mi></mtd><mtd><mi>b</mi></mtd></mtr></mtable>",
        "<mo stretchy=\"true\"minsize=\"1.2em\">(</mo>",
        "<mspace width=\"1em\" />",
        "<mspace width=\"-0.5em\"/>",
        "<mtext>a b</mtext>",
        "<mo>&lt;</mo><mo><</mo><mo>></mo><mo>&amp;</mo><mi>&</mi>",
        "<mi mathvariant=\"normal\">d</mi><mo largeop=\"true\" movablelimits=\"false\">&#x222b;</mo>",
        "<munderover><mo>∑</mo><mn>0</mn><mi>n</mi></munderover>",
        "<mi class=\"hl-a b-c\">x</mi>",
    ] {
        let source = math(inner);
        let rebuilt = clean_math(&source).unwrap_or_else(|| panic!("refused {source}"));
        // Written again, what it says is the same and nothing more.
        assert!(rebuilt.starts_with("<math "), "{rebuilt}");
        assert!(rebuilt.ends_with("</math>"), "{rebuilt}");
        assert_eq!(clean_math(&rebuilt).as_deref(), Some(&*rebuilt), "{inner}");
    }
}

#[test]
fn the_names_of_a_formula_are_written_in_lower_case() {
    let rebuilt = clean_math("<MATH><Mi>x</MI></math>").unwrap();
    assert_eq!(rebuilt, "<math><mi>x</mi></math>");
}

#[test]
fn a_formula_is_rebuilt_without_the_marks_of_the_source() {
    let rebuilt = clean_math(&math(
        "<mo>&lt;</mo><mo><</mo><mspace width=\"1em\" /><mi>&nbsp;</mi>",
    ))
    .unwrap();
    assert_eq!(
        rebuilt,
        format!(
            "<math {MATH} display=\"inline\"><mo>&lt;</mo><mo>&lt;</mo><mspace width=\"1em\"></mspace><mi>\u{a0}</mi></math>"
        )
    );
}

#[test]
fn a_formula_that_leaves_the_list_is_refused() {
    for source in [
        // an element that is not of the list
        "<math><script>x</script></math>",
        "<math><merror><mtext>x</mtext></merror></math>",
        "<math><mstyle><mi>x</mi></mstyle></math>",
        "<math><semantics><mi>x</mi></semantics></math>",
        "<math><ms>x</ms></math>",
        "<math><mi>x</mi><img src=x></math>",
        "<math><a href=\"https://example.org\"><mi>x</mi></a></math>",
        // markup where only text goes
        "<math><mi><img src=x onerror=alert(1)></mi></math>",
        "<math><mo><mi>x</mi></mo></math>",
        "<math><mtext><b>x</b></mtext></math>",
        "<math><mn><mn>1</mn></mn></math>",
        "<math><mi><!-- x --></mi></math>",
        // text where none goes
        "<math>x</math>",
        "<math><mrow>x</mrow></math>",
        "<math><mfrac> <mi>a</mi><mi>b</mi></mfrac></math>",
        // an attribute that is not of the list, or a value that is not
        "<math><mi style=\"color:red\">x</mi></math>",
        "<math><mi onclick=\"x()\">x</mi></math>",
        "<math><mi href=\"https://example.org\">x</mi></math>",
        "<math><mi xlink:href=\"x\">x</mi></math>",
        "<math><mi id=\"x\">x</mi></math>",
        "<math><mi mathvariant=\"x\" mathvariant=\"y\">x</mi></math>",
        "<math><mspace width=\"1em\" height=\"url(x)\" /></math>",
        "<math><mspace width=\"1em&quot; onload=&quot;x\" /></math>",
        "<math xmlns=\"http://evil.example/\"><mi>x</mi></math>",
        "<math><mi class=\"a&quot; onclick=&quot;b\">x</mi></math>",
        // a self-closing element that holds something, and one that is not closed
        "<math><mi /></math>",
        "<math><mrow /></math>",
        "<math><mrow><mi>x</mi></math>",
        "<math><mi>x</mi>",
        "<math><mi>x</mi></mrow></math>",
        // two roots, a root that is not math, content after it, none
        "<math><mi>x</mi></math><math><mi>y</mi></math>",
        "<math><mi>x</mi></math>x",
        "<math><mi>x</mi></math> ",
        "x<math><mi>x</mi></math>",
        "<mi>x</mi>",
        "<math><math><mi>x</mi></math></math>",
        "",
        "x",
        // comments and what is not a tag
        "<math><!-- x --><mi>x</mi></math>",
        "<math><mi>x</mi></math><!-- x -->",
        "<!DOCTYPE html><math><mi>x</mi></math>",
        "<math><mi>x</mi></mat",
        "<math><mi>x</mi></math",
    ] {
        assert_eq!(clean_math(source), None, "{source}");
    }
}

#[test]
fn the_value_of_an_attribute_is_made_of_words_and_numbers_and_is_short() {
    let with = |value: &str| clean_math(&math(&format!("<mi class=\"{value}\">x</mi>")));
    for value in ["normal", "1.5em", "-3 %", "A1 b2"] {
        assert!(with(value).is_some(), "{value}");
    }
    for value in [
        "",
        "a&lt;b",
        "a&gt;b",
        "a&amp;b",
        "a;b",
        "a(b)",
        "a:b",
        "a/b",
        "a_b",
        "a=b",
        "a,b",
        "a#b",
        "a\\b",
        "a`b",
        "a{b",
        "a+b",
        "a!b",
        "a\nb\u{0}",
    ] {
        assert_eq!(with(value), None, "{value:?}");
    }
    // The length is a limit of bytes, written out.
    assert!(with(&"a".repeat(120)).is_some());
    assert_eq!(with(&"a".repeat(121)), None);
}

#[test]
fn a_formula_too_long_is_refused() {
    let inner = "<mi>x</mi>".repeat(MAX_MATH / 10 + 1);
    assert_eq!(clean_math(&math(&inner)), None);
}

#[test]
fn an_attribute_is_checked_where_it_is() {
    // `xmlns` is for `math` alone.
    assert_eq!(clean_math(&format!("<math><mi {MATH}>x</mi></math>")), None);
    assert!(clean_math(&format!("<math {MATH}><mi>x</mi></math>")).is_some());
}

// --- The code -----------------------------------------------------------------

#[test]
fn spans_of_the_list_are_rebuilt() {
    let code = "fn main() { a < b && \"c\" }\n";
    let source = "<span class=\"hl-storage hl-type\">fn</span> <span class=\"hl-entity\">main</span>() { a &lt; b &amp;&amp; <span class=\"hl-string\">\"c\"</span> }\n";
    assert_eq!(clean_spans(source, code).as_deref(), Some(source));
}

#[test]
fn what_the_spans_say_is_written_in_its_own_references() {
    let rebuilt = clean_spans("a&#39;b&#x3c;<span class=\"hl-a\">&gt;</span>", "a'b<>").unwrap();
    assert_eq!(rebuilt, "a'b&lt;<span class=\"hl-a\">&gt;</span>");
}

#[test]
fn nested_spans_are_closed_in_order() {
    let source = "<span class=\"hl-a\">x<span class=\"hl-b\">y</span>z</span>";
    assert_eq!(clean_spans(source, "xyz").as_deref(), Some(source));
    assert!(clean_spans("<span class=\"hl-a\">x</span>", "x").is_some());
}

#[test]
fn plain_code_with_no_span_passes() {
    assert_eq!(
        clean_spans("a &lt; b", "a < b").as_deref(),
        Some("a &lt; b")
    );
    assert_eq!(clean_spans("", "").as_deref(), Some(""));
}

#[test]
fn spans_that_leave_the_list_are_refused() {
    for (source, code) in [
        ("<script>x</script>", "x"),
        ("<span class=\"hl-a\"><script>x</script></span>", "x"),
        ("<b>x</b>", "x"),
        ("<span>x</span>", "x"),
        ("<span class=\"a\">x</span>", "x"),
        ("<span class=\"hl-\">x</span>", "x"),
        ("<span class=\"hl-a hl-\">x</span>", "x"),
        ("<span class=\"hl-A\">x</span>", "x"),
        ("<span class=\"hl-a  hl-b\">x</span>", "x"),
        ("<span class=\"hl-a&quot; onclick=&quot;x\">x</span>", "x"),
        ("<span class=\"hl-a\" style=\"x\">x</span>", "x"),
        ("<span class=\"hl-a\" onclick=\"x()\">x</span>", "x"),
        ("<span class=\"hl-a\" class=\"hl-b\">x</span>", "x"),
        ("<span class=\"hl-a\"/>x", "x"),
        ("<span class=\"hl-a\">x", "x"),
        ("x</span>", "x"),
        ("<span class=\"hl-a\">x</span></span>", "x"),
        ("<span class=\"hl-a\">x</span", "x"),
        ("<!-- x -->x", "x"),
        ("<span class=\"hl-a\"><!-- x -->x</span>", "x"),
        ("<img src=x>", ""),
        ("<a href=\"https://example.org\">x</a>", "x"),
    ] {
        assert_eq!(clean_spans(source, code), None, "{source}");
    }
}

#[test]
fn spans_that_change_the_text_are_refused() {
    // Longer, shorter, other, reordered.
    assert_eq!(clean_spans("<span class=\"hl-a\">xy</span>", "x"), None);
    assert_eq!(clean_spans("<span class=\"hl-a\">x</span>", "xy"), None);
    assert_eq!(clean_spans("<span class=\"hl-a\">y</span>", "x"), None);
    assert_eq!(clean_spans("yx", "xy"), None);
    assert_eq!(clean_spans("x", ""), None);
    assert_eq!(clean_spans("", "x"), None);
    // A reference to a character is the character, and a text that only looks
    // like markup is that text.
    assert_eq!(
        clean_spans("&lt;b&gt;", "<b>").as_deref(),
        Some("&lt;b&gt;")
    );
    assert_eq!(clean_spans("&lt;b&gt;", "&lt;b&gt;"), None);
}

#[test]
fn spans_too_deep_are_refused() {
    let nested = |depth: usize| {
        let open = "<span class=\"hl-a\">".repeat(depth);
        let close = "</span>".repeat(depth);
        format!("{open}x{close}")
    };
    assert!(clean_spans(&nested(MAX_SPANS), "x").is_some());
    assert_eq!(clean_spans(&nested(MAX_SPANS + 1), "x"), None);
}
