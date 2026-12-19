// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! HTML to Markdown, the canonical format of every text (DEC-021).
//!
//! [`from_html`] takes the HTML of an article, hostile until proven
//! otherwise, through five steps: `balance` bounds what a parser can do with
//! it, `clean` (ammonia) leaves only what an article is made of, `tree`
//! reads it into a flat list, `arrange` applies the rules of the reader
//! (figures, video, tables, footnotes, images) and `write` (htmd) puts the
//! result in Markdown. Nothing here needs the network or the disk.
//!
//! The Markdown is `CommonMark` with GFM's tables, strikethrough and
//! footnotes (`[^1]`, with the notes at the end), and with formulas in TeX
//! between dollar signs, `$x$`, or `$$x$$` for one that is a block (DEC-057);
//! [`options`] says the same to a parser. A formula whose TeX is not known, or
//! cannot be read back from where it is, is plain text. Text that looks like
//! Markdown is escaped with backslashes. Some HTML stays in it, always
//! written here and never copied from the page:
//!
//! - inline, `<sub>` and `<sup>`, which Markdown does not have; `<strong>`,
//!   `<em>` and `<del>` where Markdown would not read its own delimiters
//!   (`**Nota:**texto` is not bold), and `<code>` in the one place where it
//!   would end the paragraph; `<br>` in the cells of a table; and `<!-- -->`
//!   between two formulas that touch;
//! - as blocks, a table that GFM cannot hold, from `<table>` to `</table>`,
//!   with no blank line inside; and `<!-- -->` between two lists that
//!   Markdown would otherwise read as one.

mod arrange;
pub(in crate::content) mod balance;
mod buttons;
mod clean;
mod embeds;
mod footnotes;
mod foreign;
pub(in crate::content) mod formulas;
mod leaf;
mod links;
mod mathml;
pub(in crate::content) mod media;
#[cfg(test)]
mod round_trip;
mod tables;
mod tree;
mod write;

use url::Url;

use super::ContentError;
use links::Links;
use tree::Tree;

/// An article in Markdown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Markdown {
    /// The Markdown, without the title of the article unless the HTML has
    /// it, and without a line ending at the end.
    pub text: String,
    /// The addresses of the images the Markdown cites, in order, each once:
    /// those in its `![](…)` and in the `<img>` of its HTML tables, and the
    /// posters of its videos. Always `http` or `https`, and the same string
    /// that a Markdown parser reads.
    pub images: Vec<String>,
}

/// The longest HTML that [`from_html`] converts, in bytes, measured on what
/// `balance` writes: the page without its scripts, styles, drawings and
/// comments, and with the attributes of a tag that has many cut. An article
/// has some hundreds of thousands at most, and a whole novel between one and
/// four millions. Page weight that is not the article's (images embedded in
/// the page, as `data:` addresses of less than 16 KiB, are still counted;
/// TAR-041 says whether `balance` may drop them) does not count against it,
/// up to [`MAX_PAGE`].
pub const MAX_HTML: usize = 4 * 1024 * 1024;

/// The longest page that [`from_html`] reads, in bytes, as it came. `balance`
/// reads it once, in time linear to its length, and keeps at most
/// [`MAX_HTML`] of it, so this bounds only the time and the page the caller
/// holds. A short article with 6 MB of embedded images, styles or scripts
/// around it is ordinary, and pages of 20 MB exist.
///
/// 32 MiB is eight times [`MAX_HTML`]. Measured in a release build, the
/// slowest pages of 31.9 MiB that `balance` can be given are those that keep
/// 256 elements open and then repeat a tag that looks for its sibling or its
/// end among them without finding it (`<h7>` 256 times, then `<h1>`; `<i>`
/// 255 times, then `</b>`): 2.6 to 3.5 s of processor and 66 MB, the size of the
/// page and no more. Before each element carried its class the same pages took
/// 40 and 15 s. A page of `<div>` past the depth takes 1.8 s, a 31 MiB drawing
/// 0.2 s, and scripts, styles and comments less than 0.5 s. That is the time a
/// page of [`MAX_HTML`] takes in the steps after `balance`, and each doubling
/// would double it.
pub const MAX_PAGE: usize = 32 * 1024 * 1024;

/// What to turn on in pulldown-cmark to read this Markdown: GFM's tables,
/// strikethrough and footnotes, and the formulas between dollar signs. Every
/// reader of it uses these.
#[must_use]
pub fn options() -> pulldown_cmark::Options {
    use pulldown_cmark::Options;
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
}

/// Cleans the HTML of an article and turns it into Markdown.
///
/// `base` is the address the HTML came from, after redirects; relative links
/// and images resolve against it, and without it they are lost (the text of
/// the links stays).
///
/// It only computes, so it runs off the async threads (in Tokio,
/// `spawn_blocking`). The time and the memory grow with the size of the HTML:
/// an ordinary article takes milliseconds, and the worst pages known, at
/// [`MAX_HTML`], some two seconds and one gigabyte on a desktop computer of
/// 2026.
///
/// # Errors
///
/// [`ContentError::TooLarge`] when `html` is longer than [`MAX_PAGE`], or what
/// is left of it after `balance` is longer than [`MAX_HTML`],
/// [`ContentError::Empty`] when nothing to read or to see is left, and
/// [`ContentError::Conversion`] when the last step fails, which no HTML is
/// known to cause.
pub fn from_html(html: &str, base: Option<&Url>) -> Result<Markdown, ContentError> {
    let too_large = |limit| ContentError::TooLarge {
        limit,
        announced: None,
    };
    if html.len() > MAX_PAGE {
        return Err(too_large(MAX_PAGE));
    }
    let balanced = balance::balance_within(html, MAX_HTML, balance::MAX_DEPTH)
        .ok_or_else(|| too_large(MAX_HTML))?;
    let clean = clean::clean(&balanced);
    drop(balanced);
    let tree = Tree::parse(&clean);
    drop(clean);
    let arranged = arrange::arrange(&tree, &Links { base });
    // The largest pages take most of the memory here and in the next step.
    drop(tree);
    if !arranged.has_content {
        return Err(ContentError::Empty);
    }
    Ok(Markdown {
        text: write::write(arranged.html)?,
        images: arranged.images,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(html: &str) -> Result<Markdown, ContentError> {
        let base = Url::parse("https://example.com/blog/post").unwrap();
        from_html(html, Some(&base))
    }

    #[track_caller]
    fn check(html: &str, expected: &str) {
        assert_eq!(convert(html).unwrap().text, expected, "{html}");
    }

    // --- Text ----------------------------------------------------------------

    #[test]
    fn text_is_marked() {
        check(
            "<p>a <b>b</b> <i>c</i> <s>d</s> <code>e</code> <q>f</q> x<sub>1</sub><sup>2</sup></p>",
            "a **b** *c* ~~d~~ `e` “f” x<sub>1</sub><sup>2</sup>",
        );
        check("<p><b>a <i>b</i></b></p>", "**a *b***");
        check("<p><b>a <strong>b</strong></b> <i></i>c</p>", "**a b** c");
    }

    /// The extraction cuts at a hundred levels, for the time of its library. A
    /// text from Instapaper does not go through it, and keeps its paragraphs.
    #[test]
    fn a_text_inside_many_elements_keeps_its_paragraphs() {
        let around = |inside: &str| {
            let (starts, ends) = ("<div>".repeat(200), "</div>".repeat(200));
            format!("{starts}{inside}{ends}")
        };

        check(
            &around("<h2>The river</h2><p>One.</p><p>Two.</p><ul><li>a</li></ul>"),
            "## The river\n\nOne.\n\nTwo.\n\n- a",
        );
    }

    #[test]
    fn spaces_stay_outside_the_marks() {
        check("<p>a<b> b </b>c <i> d</i></p>", "a **b** c *d*");
        check("<p>  a\n\t b&nbsp;c  </p>", "a b\u{a0}c");
    }

    #[test]
    fn a_mark_the_page_ends_late_does_not_go_on() {
        check("<b><p>a</b></p><p>b</p><p>c</p>", "**a**\n\nb\n\nc");
        check(
            "<i><div><b><p>a</i> b</p></b></div><p>c</p></i>",
            "***a*** **b**\n\nc",
        );
        // The footnote interrupts the mark, and ends it.
        check(
            "<p>a<sup><a href=\"#n\">1</a></sup></p><b><p id=\"n\">b</b></p><p>c</p>",
            "a[^1]\n\nc\n\n[^1]: b",
        );
        check(
            "<a href=\"/a\"><p>a</a></p><p>b</p>",
            "[a](https://example.com/a)\n\nb",
        );
        check("<b>a</b></br>b", "**a**\\\nb");
    }

    #[test]
    fn every_name_of_a_mark_is_read() {
        check(
            "<p><dfn>a</dfn>, <var>b</var>, <strike>c</strike>, <samp>d</samp></p>",
            "*a*, *b*, ~~c~~, `d`",
        );
    }

    #[test]
    fn each_space_is_one() {
        check("<p><code>a  b</code></p>", "`a b`");
        check("<p><code>a <span> b</span></code></p>", "`a b`");
        check("<p>a <br> b</p>", "a\\\nb");
    }

    #[test]
    fn a_mark_inside_the_same_mark_ends_alone() {
        check("<b><div><b><p>a</b>b</p></div>c</b>d", "**ab**\n\n**c**d");
        // The innermost is in the cell, and the note is in neither.
        check("<p>x<sup><a href=\"#n\">1</a></sup></p><b>a<table><tr><th colspan=\"2\">b</th></tr><tr><td><b><p id=\"n\">c</b></p>d</td><td>e</td></tr></table>f</b>", "x[^1]\n\n**a**\n\n<table><tbody>\n<tr><th colspan=\"2\">b</th></tr>\n<tr><td>d</td><td>e</td></tr></tbody></table>\n\n**f**\n\n[^1]: c");
    }

    #[test]
    fn marks_markdown_would_not_read_are_html() {
        check("<p><b>Nota:</b>texto</p>", "<strong>Nota:</strong>texto");
        check("<p>a<i>(b)</i>c</p>", "a<em>(b)</em>c");
        check("<p>~<s>a</s></p>", "\\~<del>a</del>");
        check("<p><b>Nota:</b> texto</p>", "**Nota:** texto");
        // Asterisks that touch, of two marks or of one inside another.
        check("<p><b>a</b><i>b</i></p>", "**a**<em>b</em>");
        check(
            "<p><i>a <b>b</b></i><b>c</b></p>",
            "*a **b***<strong>c</strong>",
        );
        check(
            "<p><b><a href=\"/b\">a</a></b>c</p>",
            "<strong>[a](https://example.com/b)</strong>c",
        );
        check("<p><s>~a</s></p>", "<del>\\~a</del>");
        check("<p><i>a<s>b</s></i></p>", "*a<del>b</del>*");
        check("<p>a<b><i>*</i></b></p>", "a<strong><em>\\*</em></strong>");
        // Some parsers take a symbol for punctuation, and others do not.
        check("<p>€<b>(a)</b></p>", "€<strong>(a)</strong>");
    }

    /// Bold in HTML changes what the asterisks around it touch.
    #[test]
    fn a_mark_in_html_may_take_its_neighbours_with_it() {
        check(
            "<p>a<i><b>a+</b></i><i>a</i></p>",
            "a<em><strong>a+</strong>a</em>",
        );
    }

    #[test]
    fn text_that_takes_no_place_is_none() {
        check(
            "<p>a</p><p>\u{200b}\u{feff}</p><h2>\u{2060}</h2><p>b</p>",
            "a\n\nb",
        );
        assert_eq!(convert("<p>&#8203; &zwj;</p>"), Err(ContentError::Empty));
        check("<p>a\u{200b}b</p>", "a\u{200b}b");
    }

    #[test]
    fn code_in_a_link_does_not_define_an_address() {
        check(
            "<p><a href=\"/b\"><code>a]:*c*</code></a></p>",
            "[<code>a\\]:\\*c\\*</code>](https://example.com/b)",
        );
        check(
            "<p>x <a href=\"/b\"><code>a]:c</code></a></p>",
            "x [`a]:c`](https://example.com/b)",
        );
        // Nor does one in a heading, which is no paragraph.
        check(
            "<h3><a href=\"/b\"><code>a]:c</code></a></h3>",
            "### [`a]:c`](https://example.com/b)",
        );
        check(
            "<p><a href=\"/b\"><code>c</code></a></p>",
            "[`c`](https://example.com/b)",
        );
    }

    #[test]
    fn text_that_looks_like_markdown_is_escaped() {
        for (text, expected) in [
            ("# a", "\\# a"),
            ("- a", "\\- a"),
            ("+ a", "\\+ a"),
            ("1. a", "1\\. a"),
            ("12) a", "12\\) a"),
            ("&gt; a", "\\> a"),
            ("---", "\\-\\--"),
            ("a *b* _c_ `d`", "a \\*b\\* \\_c\\_ \\`d\\`"),
            ("[a](b) ![c](d)", "\\[a\\](b) !\\[c\\](d)"),
            ("&lt;b&gt; &amp;lt;", "\\<b> \\&lt;"),
            ("#a -a 1.5", "#a -a 1.5"),
            ("3)a", "3)a"),
            (":--", "\\:\\--"),
            ("|--", "\\|\\--"),
            ("=", "\\="),
        ] {
            check(&format!("<p>{text}</p>"), expected);
        }
        check("\n:", "\\:");
        // A line after a break starts over.
        check("<p>a<br>- b<br># c</p>", "a\\\n\\- b\\\n\\# c");
        // Anywhere else it means nothing.
        check(
            "<p><b># a</b>, <b>&gt; a</b>, <b>- a</b>, <b>+ a</b>, <b>1. a</b>, <b>2) a</b></p>",
            "**# a**, **> a**, **- a**, **+ a**, **1. a**, **2) a**",
        );
    }

    #[test]
    fn breaks_split_lines_and_paragraphs() {
        check("<p>a<br>b</p>", "a\\\nb");
        check("<p><br>a<br></p>", "a");
        check("a<br><br>b<br> <br><br>c", "a\n\nb\n\nc");
    }

    #[test]
    fn blocks_are_paragraphs_whatever_they_are_called() {
        check(
            "a<div>b<div>c</div>d</div><section><p>e</p></section>",
            "a\n\nb\n\nc\n\nd\n\ne",
        );
        check("<p>a</p><hr><p>b</p>", "a\n\n* * *\n\nb");
        check(
            "<dl><dt>a</dt><dd>b</dd></dl><details><summary>c</summary>d</details>",
            "**a**\n\nb\n\n**c**\n\nd",
        );
    }

    #[test]
    fn hidden_text_stays_hidden() {
        check(
            "<p>a<span hidden>b</span><span style=\"display: none\">c</span>\
             <span style=\"color: red; VISIBILITY : hidden !important\">d</span></p>",
            "a",
        );
        // What only looks like it, or is undone.
        for style in [
            "backface-visibility: hidden",
            "-webkit-backface-visibility:hidden;perspective:1px",
            "overflow: hidden",
            "--display: none",
            "display: none; display: block",
            "background: url(a?display:none)",
        ] {
            check(&format!("<p>a<span style=\"{style}\">b</span></p>"), "ab");
        }
        // A browser finds this one, and opens it.
        check("<p>a</p><p hidden=\"until-found\">b</p>", "a\n\nb");
        // A hidden element that a block keeps from ending goes on past it: what
        // is after the end tag is not hidden by it, and shows with the rest.
        check(
            "<a hidden>menu<div>x</a>article</div><p>after</p>",
            "menu\n\nxarticle\n\nafter",
        );
        check("<span hidden>a<div>b</span>c</div>d", "a\n\nbc\n\nd");
        // A hidden element that ends where it says is hidden whole, with any
        // other that a block keeps from ending inside it.
        check(
            "<p>a</p><div hidden><b>m<p>x</b>y</p></div><p>b</p>",
            "a\n\nb",
        );
    }

    #[test]
    fn the_text_of_a_button_stays_where_it_is_read() {
        // Bootstrap's accordion.
        check(
            "<div><h2><button type=\"button\">First part</button></h2>\
             <div><p>a</p></div></div>",
            "## First part\n\na",
        );
        check(
            "<p>Press <button>Save</button> to go on.</p>",
            "Press Save to go on.",
        );
        check(
            "<a href=\"/b\"><button>Read on</button></a>",
            "[Read on](https://example.com/b)",
        );
        check(
            "<details><summary><button>More</button></summary><p>a</p></details>",
            "**More**\n\na",
        );
        check(
            "<p>a</p><div><button>Share</button><button>Print</button></div><p>b</p>",
            "a\n\nb",
        );
        check(
            "<pre><button>Copy</button><code>a</code></pre>",
            "```\na\n```",
        );
    }

    /// A browser shows the text of `<mi>` and `<text>` where there is no
    /// `<math>` or `<svg>` around, as ammonia would not.
    #[test]
    fn text_in_the_tags_of_a_drawing_or_a_formula_stays_where_there_is_none() {
        let some = ["g", "mi", "mn", "mo", "mrow", "msup", "path", "set", "text"];
        for name in foreign::NAMES.iter().chain(&some) {
            check(&format!("<p>a<{name}>b</{name}>c</p>"), "abc");
        }
        // A comment that the parser ends at the first `>` takes the `<math>`.
        check("<p>a <b<math><mtext>b</mtext></math>c</p>", "a bc");
        check("<p>a<!b<math><mi>b</mi></math>c</p>", "abc");
        // An element that is not either.
        check("<p>a<x-math2>b</x-math2>c</p>", "abc");
        // The annotation of a formula, which no one reads, is not text.
        check("<p>a<annotation>b</annotation>c</p>", "ac");
    }

    #[test]
    fn the_label_of_a_button_is_apart_from_the_words_beside_it() {
        check(
            "<p>a</p><div><span>12 comments</span><button>Comment</button></div>",
            "a\n\n12 comments Comment",
        );
        check(
            "<p>12 comments<button>Comment</button>x</p>",
            "12 comments Comment x",
        );
        check(
            "<p>a</p><div><button>Comment</button><a href=\"/b\">More</a></div>",
            "a\n\nComment [More](https://example.com/b)",
        );
        // Where punctuation or a space is, nothing is added.
        check("<p>Press <button>Save</button>.</p>", "Press Save.");
        check("<p>a <button>b</button> c</p>", "a b c");
        // Only a word that touches it.
        check("<p>a.<button>Save</button></p>", "a.Save");
        // The word is looked for in the next few nodes, and not past them.
        check(
            "<p><button>Save</button><span><span><span>word</span></span></span></p>",
            "Save word",
        );
        check(
            "<p><button>Save</button><span><span><span><span>word</span></span></span></span></p>",
            "Saveword",
        );
    }

    #[test]
    fn an_image_in_a_button_in_a_figure_stays() {
        let markdown = convert(
            "<figure><button type=\"button\"><img src=\"/a.png\" alt=\"A\"></button>\
             <figcaption>Cap</figcaption></figure>",
        )
        .unwrap();
        assert_eq!(markdown.text, "![A](https://example.com/a.png)\\\n*Cap*");
        assert_eq!(markdown.images, ["https://example.com/a.png"]);
        // Anywhere else it is an icon.
        check(
            "<p>a</p><div><button><img src=\"/a.png\" alt=\"A\"></button></div>",
            "a",
        );
    }

    #[test]
    fn a_block_with_nothing_to_show_still_parts_the_text() {
        for block in [
            "<p></p>",
            "<pre> </pre>",
            "<form><input></form>",
            "<table></table>",
            "<ul><li></li></ul>",
            "<h2></h2>",
            "<section><button>x</button></section>",
        ] {
            check(&format!("a{block}b"), "a\n\nb");
        }
        // Not one the page hides.
        check("a<p hidden>x</p>b", "ab");
    }

    #[test]
    fn the_reading_of_a_character_goes_in_parentheses() {
        check(
            "<p><ruby>漢<rt>かん</rt>字<rt>じ</rt></ruby></p>",
            "漢(かん)字(じ)",
        );
        check(
            "<p><ruby><b>漢</b><rp>(</rp><rt><i>かん</i><rp>)</rp></ruby>a</p>",
            "**漢**(*かん*)a",
        );
        check("<p><ruby>漢<rt></rt></ruby>a</p>", "漢a");
    }

    #[test]
    fn a_form_is_left_out_unless_it_holds_the_page() {
        let form = "<form>Your address <input></form>";
        check(
            &format!("<p>Some text to read.</p>{form}"),
            "Some text to read.",
        );
        // Half of the text is not the page yet.
        check("<p>abcd</p><form>efgh</form>", "abcd");
        check("<p>abcd</p><form>efghi</form>", "abcd\n\nefghi");
        check(
            &format!("<form><h1>a</h1><p>Some text to read.</p>{form}</form>"),
            "# a\n\nSome text to read.\n\nYour address",
        );
    }

    // --- Formulas ------------------------------------------------------------

    /// What the page puts in the place of `x²`: one copy with the TeX
    /// `x^{2}`, if it has any, and others.
    const MATHML: &str = "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><semantics>\
        <msup><mi>x</mi><mn>2</mn></msup>\
        <annotation encoding=\"application/x-tex\">x^{2}</annotation></semantics></math>";

    #[test]
    fn a_formula_is_the_tex_it_was_made_from() {
        for (generator, html) in [
            ("Pandoc", MATHML.to_owned()),
            (
                "LaTeXML",
                "<math alttext=\"x^{2}\" class=\"ltx_Math\" display=\"inline\"><semantics>\
                 <msup><mi>x</mi><mn>2</mn></msup><annotation-xml encoding=\"MathML-Content\">\
                 <apply><ci>x</ci><cn>2</cn></apply></annotation-xml></semantics></math>"
                    .to_owned(),
            ),
            (
                "KaTeX",
                format!(
                    "<span class=\"katex\"><span class=\"katex-mathml\">{MATHML}</span>\
                     <span class=\"katex-html\" aria-hidden=\"true\"><span>x</span>\
                     <span style=\"top:-3em\">2</span></span></span>"
                ),
            ),
            (
                "MediaWiki",
                format!(
                    "<span class=\"mwe-math-element\"><span class=\"mwe-math-mathml-inline \
                     mwe-math-mathml-a11y\" style=\"display: none;\">{MATHML}</span>\
                     <img src=\"https://example.org/svg/1\" class=\"mwe-math-fallback-image-inline\" \
                     aria-hidden=\"true\" style=\"width:2.3ex; height:2.6ex;\" alt=\"x^{{2}}\"></span>"
                ),
            ),
            (
                "MathJax 3",
                format!(
                    "<mjx-container class=\"MathJax\" jax=\"CHTML\"><mjx-math aria-hidden=\"true\">\
                     <mjx-utext>x2</mjx-utext></mjx-math><mjx-assistive-mml>{MATHML}\
                     </mjx-assistive-mml></mjx-container>"
                ),
            ),
            (
                "MathJax 2",
                "<span class=\"MathJax_Preview\">x2</span><span class=\"MathJax\"><nobr>x2</nobr>\
                 <span class=\"MJX_Assistive_MathML\"><math><msup><mi>x</mi><mn>2</mn></msup>\
                 </math></span></span><script type=\"math/tex\">x^{2}</script>"
                    .to_owned(),
            ),
        ] {
            let markdown = convert(&format!("<p>a {html} b</p>")).unwrap();
            assert_eq!(markdown.text, "a $x^{2}$ b", "{generator}");
            assert!(markdown.images.is_empty(), "{generator}");
        }
    }

    #[test]
    fn a_formula_without_tex_is_plain_text() {
        check(
            "<p>Seja <math><mi>x</mi></math> o valor</p>",
            "Seja x o valor",
        );
        check(
            "<p>a <math><mfrac><mrow><mi>δ</mi><mi>Q</mi></mrow><mi>T</mi></mfrac></math>.</p>",
            "a (δQ)/(T).",
        );
        // The drawn copies go also without TeX.
        check(
            "<p><mjx-container class=\"MathJax\"><mjx-math>x2</mjx-math><mjx-assistive-mml>\
             <math><msup><mi>x</mi><mn>2</mn></msup></math></mjx-assistive-mml></mjx-container></p>",
            "x^2",
        );
        // Alone, the drawn copy is the formula, and so is the image.
        check(
            "<p><span class=\"katex\"><span class=\"katex-html\">x2</span></span></p>",
            "x2",
        );
        check(
            "<p><img class=\"mwe-math-fallback-image-inline\" src=\"/1\" alt=\"x\"></p>",
            "![x](https://example.com/1)",
        );
    }

    #[test]
    fn a_drawn_formula_the_page_shows_is_the_formula() {
        let math = "<math><mi>x</mi></math>";
        for (html, expected) in [
            // Read by those who cannot see, and drawn for the others.
            ("<mjx-container><mjx-math>y</mjx-math><mjx-assistive-mml>MATH</mjx-assistive-mml></mjx-container>", "x"),
            ("<span class=\"MathJax\"><i>y</i><span class=\"MJX_Assistive_MathML\">MATH</span></span>", "x"),
            // Hidden, it is not there to be read.
            ("<span class=\"MathJax\"><i>y</i><span hidden class=\"MJX_Assistive_MathML\">MATH</span></span>", "*y*"),
            ("<span hidden class=\"katex-mathml\">MATH</span><span class=\"katex-html\">y</span>", "y"),
            // Only looks like a frame, or like the image.
            ("<span><i>y</i><span class=\"MJX_Assistive_MathML\">MATH</span></span>", "*y*x"),
            ("<span hidden class=\"mwe-math-mathml-a11y\">MATH</span><img src=\"/a.png\">", "x![](https://example.com/a.png)"),
            // The script has no TeX that can travel, and the drawn copy does.
            ("<span class=\"MathJax\">y</span><script type=\"math/tex\">x}</script>", "y"),
            ("<script type=\"math/tex\">x}</script>", "x}"),
            ("a<noscript>MATH</noscript>b", "ab"),
        ] {
            check(&format!("<p>{}</p>", html.replace("MATH", math)), expected);
        }
    }

    #[test]
    fn a_formula_of_its_own_is_a_block() {
        let display = MATHML.replace("<math ", "<math display=\"block\" ");
        check(&format!("<p>a {display} b</p>"), "a\n\n$$x^{2}$$\n\nb");
        check(
            &format!("<p>a</p><div class=\"katex-display\"><span>{MATHML}</span></div>"),
            "a\n\n$$x^{2}$$",
        );
        check(
            "<p>a</p><script type=\"math/tex; mode=display\">% <![CDATA[\nx < 1 %]]></script>",
            "a\n\n$$x < 1$$",
        );
        check(
            &format!("<h2>a {display} b</h2><ul><li>c {display}</li></ul>"),
            "## a $$x^{2}$$ b\n\n- c\n\n  $$x^{2}$$",
        );
    }

    #[test]
    fn tex_that_cannot_travel_gives_its_place_to_plain_text() {
        let math = |tex: &str| {
            format!(
                "<math><mi>x</mi><annotation encoding=\"application/x-tex\">{tex}</annotation></math>"
            )
        };
        for tex in ["x$y", "x\n\ny", "{x", &"x".repeat(100_000)] {
            check(&format!("<p>a {}</p>", math(tex)), "a x");
        }
        // Nothing but the TeX: it is the text.
        check("<p>a <math alttext=\"{x\"></math></p>", "a {x");
        check("<p>a <math alttext=\"x}\"></math></p>", "a x}");
        let norm = math("|x|");
        check(&format!("<p>{norm}</p>"), "$|x|$");
        check(
            &format!(
                "<table><tr><th>{norm}</th><th>{}</th></tr><tr><td>1</td><td>2</td></tr></table>",
                math("x")
            ),
            "| x | $x$ |\n| - | - |\n| 1 | 2 |",
        );
        check(
            &format!(
                "<table><tr><th colspan=\"2\">{}</th></tr><tr><td>1</td><td>2</td></tr></table>",
                math("y")
            ),
            "<table><tbody>\n<tr><th colspan=\"2\">x</th></tr>\n<tr><td>1</td><td>2</td></tr></tbody></table>",
        );
        check(&format!("<pre>{}</pre>", math("y")), "```\nx\n```");
        check(&format!("<p><code>a{}</code></p>", math("y")), "`ax`");
        check(
            &format!("<p><a href=\"/b\">{}</a></p>", math("[x]:y")),
            "[x](https://example.com/b)",
        );
    }

    #[test]
    fn formulas_stand_beside_text_and_each_other() {
        let x = "<math alttext=\"x\"></math>";
        check(
            &format!("<p>a{x}b, <b>{x}</b>, a<i>{x}</i>b</p>"),
            "a$x$b, **$x$**, a<em>$x$</em>b",
        );
        check(&format!("<p>{x}{x}$</p>"), "$x$<!-- -->$x$\\$");
        check(
            &format!("<p><a href=\"/b\">{x}</a></p>"),
            "[$x$](https://example.com/b)",
        );
    }

    #[test]
    fn dollar_signs_of_the_text_make_no_formula() {
        for text in [
            "from $5 to $10",
            "$x$ and $$y$$",
            "\\(x\\) and \\[y\\]",
            "$a_b$ and $c_d$",
        ] {
            let markdown = convert(&format!("<p>{text}</p>")).unwrap().text;
            let events = pulldown_cmark::Parser::new_ext(&markdown, options());
            let read: String = events
                .map(|event| match event {
                    pulldown_cmark::Event::Text(text) => text.into_string(),
                    pulldown_cmark::Event::Start(_) | pulldown_cmark::Event::End(_) => {
                        String::new()
                    }
                    other => format!("{other:?}"),
                })
                .collect();
            assert_eq!(read, text, "{markdown}");
        }
    }

    // --- Headings ------------------------------------------------------------

    #[test]
    fn headings_are_one_plain_line() {
        check("<h2><b>a</b><br><i>b</i></h2>", "## a *b*");
        check("<h3><div>a</div><div>b</div></h3>", "### a b");
        check("<h2>1. a</h2>", "## 1. a");
        check("<h2>a</h2><p>b</p><h6>c</h6>", "## a\n\nb\n\n###### c");
        check(
            "<h2>a<audio src=\"/b.mp3\"></audio>c</h2>",
            "## a [b.mp3](https://example.com/b.mp3) c",
        );
        check("<h2><math alttext=\"x\"></math></h2>", "## $x$");
        // What cannot be in one ends it.
        check("<h2>a<p>b</p>c</h2>", "## a\n\nb\n\nc");
        check("<h2>a<hr></h2>", "## a\n\n* * *");
    }

    #[test]
    fn the_sign_that_links_to_a_heading_goes() {
        check("<h2 id=\"a\">a <a href=\"#a\">¶</a></h2>", "## a");
        check(
            "<h2><a href=\"#a\">a</a></h2>",
            "## [a](https://example.com/blog/post#a)",
        );
    }

    #[test]
    fn the_link_to_edit_a_section_goes() {
        check(
            "<h2>a</h2><span class=\"mw-editsection\">[<a href=\"/b\">edit</a>]</span><p>c</p>",
            "## a\n\nc",
        );
    }

    #[test]
    fn a_heading_that_is_an_image_is_an_image() {
        check(
            "<h2><img src=\"/a.png\" alt=\"a\"></h2><h3> </h3><p>b</p>",
            "![a](https://example.com/a.png)\n\nb",
        );
        check(
            "<h2><img src=\"/a.png\">\u{200b}</h2>",
            "![](https://example.com/a.png)\u{200b}",
        );
        check(
            "<h2><sup><a href=\"#n\">1</a></sup></h2><p>a</p><p id=\"n\">b</p>",
            "## [^1]\n\na\n\n[^1]: b",
        );
    }

    // --- Links ---------------------------------------------------------------

    #[test]
    fn links_resolve_against_the_page() {
        check(
            "<p><a href=\"../b?c=1&amp;d=2\">a</a> <a href=\"//cdn.example.com/b\">c</a></p>",
            "[a](https://example.com/b?c=1\\&d=2) [c](https://cdn.example.com/b)",
        );
        check("<p><a name=\"b\">a</a> <a href=\"\">b</a></p>", "a b");
    }

    #[test]
    fn a_link_around_blocks_is_a_link_in_each() {
        check(
            "<a href=\"/a\"><h3>b</h3><p>c<br>d</p></a>",
            "### [b](https://example.com/a)\n\n\
             [c](https://example.com/a)\\\n[d](https://example.com/a)",
        );
    }

    #[test]
    fn a_link_inside_a_link_is_the_one_that_counts() {
        check(
            "<a href=\"/a\">b<audio src=\"/c.mp3\"></audio></a>",
            "[b](https://example.com/a)\n\n[c.mp3](https://example.com/c.mp3)",
        );
    }

    #[test]
    fn without_a_base_only_whole_addresses_are_kept() {
        let html = "<p><a href=\"/a\">a</a> <a href=\"http://example.com/b\">b</a>\
                    <img src=\"c.png\"><img src=\"http://example.com/d.png\"></p>";
        assert_eq!(
            from_html(html, None),
            Ok(Markdown {
                text: "a [b](http://example.com/b)![](http://example.com/d.png)".to_owned(),
                images: vec!["http://example.com/d.png".to_owned()],
            })
        );
    }

    // --- Lists and quotes ----------------------------------------------------

    #[test]
    fn lists_nest() {
        check(
            "<ul><li>a<ul><li>b</li></ul></li><li>c</li></ul>",
            "- a\n  - b\n- c",
        );
        check(
            "<ol start=\"9\"><li>a</li><li>b<p>c</p></li></ol>",
            "9.  a\n10. b\n\n    c",
        );
    }

    #[test]
    fn a_list_may_start_at_zero() {
        check(
            "<p>x</p><ol start=\"0\"><li>a<ul><li>b</li></ul></li><li><p>c</p><p>d</p></li>\
             <li><pre>e\n\nf</pre></li></ol>",
            "x\n\n0. a\n   - b\n1. c\n\n   d\n\n2. ```\n   e\n\n   f\n   ```",
        );
        check(
            "<ol><li>a<ol start=\"0\"><li>b</li><li>c</li></ol></li><li>d</li></ol>",
            "1. a\n\n   0. b\n   1. c\n2. d",
        );
        // Markdown has no other numbers.
        check("<ol start=\"-1\"><li>a</li></ol>", "1. a");
    }

    #[test]
    fn the_number_of_the_first_item_is_its_own() {
        check("<ol><li value=\"5\">a</li><li>b</li></ol>", "5. a\n6. b");
        check(
            "<ol start=\"3\"><li value=\"7\">a</li><li>b</li></ol>",
            "7. a\n8. b",
        );
        check("<ol start=\"3\"><li value=\"1\">a</li></ol>", "1. a");
        check("<ol start=\"3\"><li value=\"x\">a</li></ol>", "3. a");
        check("<ol><li value=\" 5 \">a</li></ol>", "5. a");
        // Blank text between the tags, as a page written over lines has, is not
        // an item.
        check(
            "<ol>\n<li value=\"5\">a</li>\n<li>b</li></ol>",
            "5. a\n6. b",
        );
        check("<ol start=\"3\">\n <li value=\"1\">a</li>\n</ol>", "1. a");
        // Text before the first item is the first.
        check("<ol>x<li value=\"5\">a</li></ol>", "1. x\n2. a");
        // Markdown numbers the others from it.
        check("<ol><li>a</li><li value=\"5\">b</li></ol>", "1. a\n2. b");
        check("<ol start=\"1000000000\"><li>a</li></ol>", "1. a");
    }

    #[test]
    fn a_list_right_inside_a_list_belongs_to_the_item_before() {
        check("<ul><li>a</li><ul><li>b</li></ul></ul>", "- a\n  - b");
        check("<ul><p>a</p><li>b</li></ul><li>c</li>", "- a\n- b\n\nc");
        check("<ul>a<li>b</li>c<li>d</li></ul>", "- a\n- b\n\n  c\n\n- d");
        check("<ul>a<ol start=\"3\"><li>b</li></ol></ul>", "- a\n\n  3. b");
    }

    #[test]
    fn nesting_past_the_limit_joins_the_last_level() {
        let nest = |open: &str, levels: usize| {
            let mut html = String::new();
            for level in 1..=levels {
                html.extend([open, &level.to_string()]);
            }
            convert(&html).unwrap().text
        };
        // Each list is two levels, with its item.
        let lists = nest("<ul><li>", 8);
        assert!(
            lists.ends_with("\n          - 6\n\n            7\n\n            8"),
            "{lists}"
        );
        let quotes = nest("<blockquote>", 14);
        let deepest = "> ".repeat(12);
        assert!(
            quotes.ends_with(&format!("\n{deepest}13\n{deepest}\n{deepest}14")),
            "{quotes}"
        );
        let table = "<table><tr><th>a</th></tr><tr><td>b</td></tr><tr><td>c</td></tr></table>";
        let in_quotes = |levels: usize| {
            let markdown = convert(&format!("{}{table}", "<blockquote>".repeat(levels)));
            markdown.unwrap().text.replace("> ", "")
        };
        assert_eq!(in_quotes(11), "| a |\n| - |\n| b |\n| c |");
        assert_eq!(in_quotes(12), "a\n\nb\n\nc");
    }

    #[test]
    fn lists_that_would_run_together_do_not() {
        check(
            "<ol><li>a</li></ol><ol><li>b</li></ol>",
            "1. a\n\n<!-- -->\n\n1. b",
        );
        // A number other than 1 does not interrupt a paragraph.
        check(
            "<ul><li>a<ol start=\"3\"><li>b</li></ol></li></ul>",
            "- a\n\n  3. b",
        );
        // One from 1 does, and so does one with nothing before it.
        check(
            "<ul><li>a<ol start=\"1\"><li>b</li></ol></li></ul>",
            "- a\n  1. b",
        );
        check(
            "a<ol><li><ol start=\"3\"><li>b</li></ol></li></ol>",
            "a\n\n1. 3. b",
        );
        check("a<ol><li><ol start=\"3\"></ol></li></ol>", "a");
    }

    /// What keeps them apart is for Markdown only: in HTML, and in one line of
    /// text, it would be read.
    #[test]
    fn lists_in_a_table_or_in_a_caption_need_nothing_between_them() {
        let table = |cell: &str| {
            let markdown = convert(&format!(
                "<table><tr><th colspan=\"2\">a</th></tr><tr><td>{cell}</td><td>b</td></tr></table>"
            ));
            let text = markdown.unwrap().text;
            let cell = text.split_once("<tr><td>").unwrap().1;
            cell.split_once("</td>").unwrap().0.to_owned()
        };
        assert_eq!(
            table("<ol><li>c</li></ol><ol><li>d</li></ol>"),
            "<ol><li>c</li></ol><ol><li>d</li></ol>"
        );
        assert_eq!(
            table("<ul><li>c<ol start=\"3\"><li>d</li></ol></li></ul>"),
            "<ul><li>c<ol start=\"3\"><li>d</li></ol></li></ul>"
        );
        check(
            "<ol><li>a</li></ol><figcaption>b<ol><li>c</li></ol></figcaption>",
            "1. a\n\n*b*\\\n*c*",
        );
        check(
            "<ul><li>a<figcaption>b<ol start=\"3\"><li>c</li></ol></figcaption></li></ul>",
            "- a\n\n  *b*\\\n  *c*",
        );
    }

    #[test]
    fn empty_lists_and_quotes_leave_nothing() {
        check(
            "<ul><li> </li><li><p></p></li></ul><blockquote></blockquote>a",
            "a",
        );
    }

    #[test]
    fn quotes_keep_their_blocks() {
        check(
            "<blockquote><p>a</p><ul><li>b</li></ul></blockquote>",
            "> a\n> \n> - b",
        );
    }

    // --- Code ----------------------------------------------------------------

    #[test]
    fn code_keeps_its_lines_and_names_its_language() {
        check(
            "<pre><code class=\"language-Rust\">fn a() {\n\n    b();\n}\n</code></pre>",
            "```rust\nfn a() {\n\n    b();\n}\n```",
        );
        check(
            "<div class=\"highlight-source-shell\"><pre><span>a</span><br>b</pre></div>",
            "```shell\na\nb\n```",
        );
        check("<pre data-lang=\"a b\">```</pre>", "````\n```\n````");
        check(
            "<pre><div class=\"line\">a</div><div class=\"line\">  b</div></pre>",
            "```\na\n  b\n```",
        );
        check("<pre>\n \n</pre>a", "a");
        check(
            "<pre>a<p>b</p>c<div>d\n</div>e</pre>",
            "```\na\nb\nc\nd\ne\n```",
        );
        check("<pre>a&#13;&#10;b&#13;c</pre>", "```\na\nb\nc\n```");
        // A blank line would end the HTML of the table.
        check("<table><tr><th colspan=\"2\"><pre>a&#13;&#13;b</pre></th></tr></table>", "<table><tbody>\n<tr><th colspan=\"2\"><pre><code>a&#10;&#10;b</code></pre></th></tr></tbody></table>");
        check("<pre>a<span hidden>b</span>c</pre>", "```\nac\n```");
    }

    #[test]
    fn the_language_of_code_is_near_it() {
        check("<div data-lang=\"b\"><pre>a</pre></div>", "```b\na\n```");
        // The language of the page.
        check("<div class=\"lang-en\"><pre>a</pre></div>", "```\na\n```");
        check(
            "<section data-lang=\"en\"><div><div><div><pre>a</pre></div></div></div></section>",
            "```\na\n```",
        );
        let long = "x".repeat(33);
        check(
            &format!("<pre class=\"language-{long}\">a</pre>"),
            "```\na\n```",
        );
    }

    #[test]
    fn the_line_numbers_beside_a_listing_go() {
        check(
            "<table><tr><td><pre>1\n2</pre></td><td><pre>a\nb</pre></td></tr></table>",
            "```\na\nb\n```",
        );
        check(
            "<table><tr><td>4294967295 0</td><td><pre>a</pre></td></tr></table>",
            "4294967295 0\n\n```\na\n```",
        );
    }

    #[test]
    fn a_number_beside_code_is_a_line_number_only_where_it_counts_the_lines() {
        let row = |number: &str, code: &str| {
            format!("<tr><td>{number}</td><td><pre>{code}</pre></td></tr>")
        };
        let rows = |rows: &[(&str, &str)]| {
            let rows: Vec<String> = rows
                .iter()
                .map(|(number, code)| row(number, code))
                .collect();
            convert(&format!("<table>{}</table>", rows.join("")))
                .unwrap()
                .text
        };
        // The status and the answer, not the line and the code.
        assert_eq!(
            rows(&[("404", "Not Found"), ("500", "Server Error")]),
            "404\n\n```\nNot Found\n```\n\n500\n\n```\nServer Error\n```"
        );
        assert_eq!(rows(&[("7", "a")]), "7\n\n```\na\n```");
        // One number for each line of the code, wherever it starts.
        assert_eq!(rows(&[("9 10 11", "a\n\nb\n")]), "```\na\n\nb\n```");
        assert_eq!(rows(&[("1 2", "a\nb\nc")]), "1 2\n\n```\na\nb\nc\n```");
        assert_eq!(rows(&[("1 3", "a\nb")]), "1 3\n\n```\na\nb\n```");
        // Counting the blank ones at the end, or not.
        assert_eq!(rows(&[("1 2", "a\nb\n\n")]), "```\na\nb\n```");
        assert_eq!(rows(&[("1 2 3", "a\nb\n\n")]), "```\na\nb\n```");
        assert_eq!(
            rows(&[("1 2", "<div>a</div><div>b</div>")]),
            "```\na\nb\n```"
        );
        // One the page says is, though it is the only one.
        let number = "<span class=\"lineno\">1</span>";
        assert_eq!(rows(&[(number, "a")]), "```\na\n```");
        // Not beside the code, but in the row before.
        check(
            "<table><tr><td>1 2</td></tr><tr><td><pre>a\nb</pre></td></tr></table>",
            "1 2\n\n```\na\nb\n```",
        );
        // One row for each line: each number goes on from its neighbour.
        assert_eq!(
            rows(&[("1", "a"), ("2", "b"), ("3", "c")]),
            "```\na\n```\n\n```\nb\n```\n\n```\nc\n```"
        );
    }

    #[test]
    fn the_line_numbers_inside_code_go() {
        for number in [
            "<span class=\"linenos\">1</span>",
            "<span class=\"lineno\">1 </span>",
            "<span class=\"x ln\">1</span>",
            "<span class=\"linenumber react-syntax-highlighter-line-number\">1</span>",
            "<a class=\"line-number\" href=\"#l1\">1</a>",
            "<span class=\"line-numbers\">1</span>",
        ] {
            check(
                &format!("<pre><code>{number}let a = 1;\n</code></pre>"),
                "```\nlet a = 1;\n```",
            );
        }
        // Only numbers, and only where the page says so.
        check(
            "<pre><span class=\"ln\">ln</span> <span class=\"mi\">1</span></pre>",
            "```\nln 1\n```",
        );
        // Rouge's table, inside the code block it numbers.
        check(
            "<pre><code><table><tr><td class=\"gl\"><pre class=\"lineno\">1\n2\n</pre></td>\
             <td><pre>a\nb\n</pre></td></tr></table></code></pre>",
            "```\na\nb\n```",
        );
    }

    /// Prism puts `line-numbers` on the whole `<pre>`, and some pages put a
    /// class like it on the `<code>`; neither is the number of a line.
    #[test]
    fn a_code_block_that_holds_only_numbers_stays() {
        check(
            "<p>Saída:</p><pre class=\"line-numbers language-bash\"><code>42</code></pre>",
            "Saída:\n\n```bash\n42\n```",
        );
        for html in [
            "<p>Saída:</p><pre class=\"line-numbers\">42</pre>",
            "<p>Saída:</p><pre><code class=\"line-numbers\">42</code></pre>",
            "<p>Saída:</p><pre class=\"lineno\">42</pre>",
            "<p>Saída:</p><pre><code class=\"ln\">42</code></pre>",
            "<p>Saída:</p><pre class=\"linenumber\"><code class=\"lnt\">42</code></pre>",
        ] {
            check(html, "Saída:\n\n```\n42\n```");
        }
        check(
            "<pre class=\"line-numbers language-bash\"><code>1\n1\n2\n3\n5</code></pre>",
            "```bash\n1\n1\n2\n3\n5\n```",
        );
        // A `<pre>` inside the block is a number only in a cell of a table that is
        // in it, and a table around the block does not make it one.
        check(
            "<table><tr><td><pre><pre class=\"lineno\">1</pre>a</pre></td></tr></table>",
            "```\n1a\n```",
        );
        check("<pre><pre class=\"lineno\">1</pre>a</pre>", "```\n1a\n```");
        // Rouge's table, beside a listing of one line, which has one number.
        check(
            "<table><tr><td class=\"gl\"><pre class=\"lineno\">1</pre></td>\
             <td class=\"code\"><pre>a</pre></td></tr></table>",
            "```\na\n```",
        );
        // The column is a cell's, a data one, of a table in the block.
        for (cell, expected) in [("td", "```\na\n```"), ("th", "```\n1a\n```")] {
            check(
                &format!(
                    "<pre><table><tr><{cell}><pre class=\"lineno\">1</pre></{cell}>\
                     <td>a</td></tr></table></pre>"
                ),
                expected,
            );
        }
        // Beside code in a table, the block that is a listing in its own right.
        check(
            "<table><tr><td><pre class=\"line-numbers\">42</pre></td>\
             <td><pre>a\nb</pre></td></tr></table>",
            "```\n42\n```\n\n```\na\nb\n```",
        );
    }

    #[test]
    fn code_starts_at_its_first_line() {
        check("<pre>\n\n  \n  a\n\n b\n\n</pre>", "```\n  a\n\n b\n```");
        check("<pre> \n </pre><p>a</p>", "a");
    }

    #[test]
    fn marks_inside_inline_code_go_around_it() {
        check(
            "<p><code>a <b>b</b> * `</code></p>",
            "`a` **`b`** `` * ` ``",
        );
    }

    #[test]
    fn an_old_listing_is_code() {
        check(
            "<p>a</p><xmp>if a < b:\n  <p>&amp;</xmp>b",
            "a\n\n```\nif a < b:\n  <p>&amp;\n```\n\nb",
        );
    }

    // --- Images, video and audio ---------------------------------------------

    #[test]
    fn an_image_without_an_address_leaves_its_description() {
        check(
            "<p>a <img src=\"data:image/png;base64,AA\" alt=\" The\n*lake* \"> b</p>",
            "a The \\*lake\\* b",
        );
        check(
            "<p><a href=\"/a\"><img src=\"about:blank\" alt=\"b\"></a></p>",
            "[b](https://example.com/a)",
        );
        check("<p>a<img src=\"data:image/png;base64,AA\">b</p>", "ab");
        check("<p>a<img width=\"1\" src=\"data:,\" alt=\"b\"></p>", "a");
        // The copy for browsers without scripts has the address.
        check(
            "<p><img src=\"data:,\" alt=\"a\"><noscript><img src=\"/a.png\" alt=\"a\"></noscript></p>",
            "![a](https://example.com/a.png)",
        );
        check(
            "<p><noscript><img src=\"data:,\" alt=\"a\"></noscript><img src=\"/a.png\" alt=\"a\"></p>",
            "![a](https://example.com/a.png)",
        );
    }

    #[test]
    fn images_are_listed_in_order_each_once() {
        let markdown = convert(
            "<img src=\"b.png\"><p>x <img src=\"a.png\" alt=\"[a]\"> <img src=\"b.png\"></p>\
             <table><tr><th colspan=\"2\"><img src=\"c d.png\"></th></tr></table>",
        )
        .unwrap();
        assert_eq!(
            markdown.images,
            [
                "https://example.com/blog/b.png",
                "https://example.com/blog/a.png",
                "https://example.com/blog/c%20d.png",
            ]
        );
        assert!(markdown
            .text
            .contains("x ![\\[a\\]](https://example.com/blog/a.png)"));
    }

    #[test]
    fn lazy_and_responsive_images_are_the_real_ones() {
        check(
            "<p>a<img src=\"data:image/gif;base64,R0lGOD\" data-src=\"/b.jpg\" alt=\"b\">\
             <noscript><img src=\"/b.jpg\" alt=\"b\"></noscript></p>",
            "a![b](https://example.com/b.jpg)",
        );
        check(
            "<img src=\"/a.jpg\" srcset=\"/a-480.jpg 480w, /a-1600.jpg 1600w, /a-800.jpg 800w\">",
            "![](https://example.com/a-1600.jpg)",
        );
    }

    #[test]
    fn the_copy_of_an_image_for_no_scripts_is_not_repeated() {
        let lazy = "<img src=\"/blank.gif\" data-src=\"/a-900.jpg\">";
        let placeholder = "<img src=\"/blank.gif\" data-x=\"/a.jpg\">";
        let fallback = "<noscript>Off. <img src=\"/a.jpg\"></noscript>";
        let large = "![](https://example.com/a-900.jpg)";
        let plain = "![](https://example.com/a.jpg)";
        check(&format!("{lazy}{fallback}"), large);
        check(&format!("<div>{fallback}</div><div>{lazy}</div>"), large);
        check(&format!("{placeholder}{fallback}"), plain);
        check(
            &format!("<p>a</p>{fallback}<p>b</p>"),
            &format!("a\n\n{plain}\n\nb"),
        );
        check(
            &format!("{lazy}<p>a</p>{fallback}"),
            &format!("{large}\n\na\n\n{plain}"),
        );
        // Each copy is of one image.
        check(
            &format!("{lazy}<noscript><img src=\"/a.jpg\"><img src=\"/b.jpg\"></noscript>"),
            &format!("{large}![](https://example.com/b.jpg)"),
        );
        // The sources of the picture say more than the copy.
        check(
            "<picture><source srcset=\"/a-900.jpg 2x\"><img src=\"/a.jpg\"></picture>\
             <noscript><img src=\"/a.jpg\"></noscript>",
            large,
        );
        // What is hidden has no copy.
        check(
            &format!("<img hidden data-src=\"/b.jpg\">{fallback}"),
            plain,
        );
        check(
            &format!("{placeholder}{fallback}<hr>{lazy}{fallback}"),
            &format!("{plain}\n\n* * *\n\n{large}"),
        );
    }

    #[test]
    fn tracking_pixels_go() {
        check(
            "<p>a<img src=\"https://example.net/t.gif\" width=\"1\" height=\"1\"></p>",
            "a",
        );
        for pixel in [
            "<img src=\"/t.gif\" width=\"1\" height=\"1\">",
            "<img src=\"/t.gif\" width=\"2\">",
            "<img src=\"/t.gif\" style=\"width:1px;height:1px\">",
            "<img src=\"/t.gif\" style=\"border: 0; HEIGHT: 0; width: 2px !important\">",
            "<video poster=\"/t.gif\" width=\"1\" height=\"1\"></video>",
            "<video poster=\"/t.gif\" style=\"width:1px;height:1px\"></video>",
        ] {
            assert_eq!(convert(pixel), Err(ContentError::Empty), "{pixel}");
        }
        // The video is still there to watch, without the pixel.
        let video = "<video src=\"/a.mp4\" poster=\"/t.gif\" width=\"1\" height=\"1\"></video>";
        let markdown = convert(video).unwrap();
        assert_eq!(markdown.text, "[a.mp4](https://example.com/a.mp4)");
        assert!(markdown.images.is_empty());
        // A side says little alone, and some pages size an image this way.
        for image in [
            "<img src=\"/a.png\" width=\"3\" height=\"3\">",
            "<img src=\"/a.png\" width=\"-1\">",
            "<img src=\"/a.png\" style=\"height:1px\">",
            "<img src=\"/a.png\" style=\"width:1px\">",
            "<img src=\"/a.png\" style=\"width:1px;height:1px;min-height:9px\">",
            "<img src=\"/a.png\" style=\"width:1%;height:1em\">",
            "<img src=\"/a.png\" style=\"max-width:1px;max-height:1px\">",
            "<img src=\"/a.png\" style=\"width:0;height:0;min-width:100%;min-height:100%\">",
        ] {
            check(image, "![](https://example.com/a.png)");
        }
    }

    #[test]
    fn a_figure_keeps_its_image_and_its_caption_together() {
        let expected = "![a](https://example.com/a.jpg)\\\n*b*";
        check(
            "<figure><img src=\"/a.jpg\" alt=\"a\"><figcaption><p>b</p></figcaption></figure>",
            expected,
        );
        check(
            "<figure><figcaption><i>b</i></figcaption><div><img src=\"/a.jpg\" alt=\"a\"></div>\
             </figure>",
            expected,
        );
    }

    #[test]
    fn a_caption_says_where_its_lines_end() {
        check(
            "<figure><a href=\"/a\"><img src=\"/a.jpg\"></a><figcaption>b.\
             <p>c <a href=\"/d\">d</a></p></figcaption></figure>",
            "[![](https://example.com/a.jpg)](https://example.com/a)\\\n\
             *b.*\\\n*c [d](https://example.com/d)*",
        );
    }

    #[test]
    fn a_gallery_gives_each_caption_to_its_image() {
        check(
            "<figure><figure><img src=\"/a.jpg\"><figcaption>a</figcaption></figure>\
             <figure><img src=\"/b.jpg\"><figcaption>b</figcaption></figure>\
             <figcaption>c</figcaption></figure>",
            "![](https://example.com/a.jpg)\\\n*a*\n\n\
             ![](https://example.com/b.jpg)\\\n*b*\n\n*c*",
        );
    }

    #[test]
    fn whatever_is_in_a_caption_is_a_line_of_it() {
        for (block, line) in [
            ("<hr>", ""),
            ("<h3>b</h3>", "*b*\\\n"),
            ("<pre>b</pre>", "*`b`*\\\n"),
            ("<ul><li>b</li></ul>", "*b*\\\n"),
            ("<blockquote>b</blockquote>", "*b*\\\n"),
            ("<figure>b</figure>", "*b*\\\n"),
            (
                "<table><tr><th>b</th></tr><tr><td>d</td></tr></table>",
                "*b*\\\n*d*\\\n",
            ),
            (
                "<audio src=\"/b\"></audio>",
                "*[b](https://example.com/b)*\\\n",
            ),
        ] {
            check(
                &format!("<figcaption>a{block}c</figcaption>"),
                &format!("*a*\\\n{line}*c*"),
            );
        }
        check(
            "<ul><figcaption>a<li>b</li>c</figcaption></ul>",
            "- *a*\\\n  *b*\\\n  *c*",
        );
        check(
            "<figcaption>a<figcaption>b</figcaption>c</figcaption>",
            "*a*\\\n*b*\\\n*c*",
        );
    }

    #[test]
    fn each_part_of_a_figure_stays() {
        check(
            "<figure><figcaption>a</figcaption><figcaption>b</figcaption></figure>",
            "*a*\n\n*b*",
        );
        check("<figure><img src=\"/a.png\"><audio src=\"/b.mp3\"></audio><figcaption>c</figcaption></figure>", "![](https://example.com/a.png)\\\n[b.mp3](https://example.com/b.mp3)\\\n*c*");
        check(
            "<figure><img src=\"/a.png\"><figure>b</figure></figure>",
            "![](https://example.com/a.png)\n\nb",
        );
        check(
            "<figure><img src=\"/a.png\"><li><img src=\"/b.png\"></li></figure>",
            "![](https://example.com/a.png)\n\n![](https://example.com/b.png)",
        );
    }

    #[test]
    fn a_figure_of_something_else_keeps_its_caption_beside_it() {
        check(
            "<figure><pre>a</pre><figcaption>b</figcaption></figure>",
            "```\na\n```\n\n*b*",
        );
        check(
            "<figure><figcaption>b</figcaption><blockquote>a</blockquote></figure>",
            "*b*\n\n> a",
        );
    }

    #[test]
    fn a_video_is_a_link_on_its_poster() {
        let markdown = convert(
            "<p>a</p><video src=\"/b.mp4\" poster=\"/b.jpg\" controls></video>\
             <audio title=\"c\"><source src=\"/c.mp3\"></audio>",
        )
        .unwrap();
        assert_eq!(
            markdown.text,
            "a\n\n[![b.mp4](https://example.com/b.jpg)](https://example.com/b.mp4)\n\n\
             [c](https://example.com/c.mp3)"
        );
        assert_eq!(markdown.images, ["https://example.com/b.jpg"]);
    }

    #[test]
    fn a_video_without_an_address_gives_what_it_has() {
        check(
            "<video poster=\"/b.jpg\" src=\"blob:https://example.com/1\">Old browser.</video>",
            "![](https://example.com/b.jpg)",
        );
        check(
            "<p>a</p><video><p>Watch it <a href=\"/b\">here</a>.</p></video>",
            "a\n\nWatch it [here](https://example.com/b).",
        );
        check("<p>a</p><video>Old browser.</video>", "a");
        // Without a name either.
        check(
            "<audio src=\"/\"></audio>",
            "[https://example.com/](https://example.com/)",
        );
    }

    #[test]
    fn the_player_of_a_video_site_is_a_link_to_the_video() {
        check(
            "<p>a</p><iframe src=\"//www.youtube.com/embed/aB3_-xYz012?start=95\" title=\" The\n\
             bridge \" allowfullscreen><p>Old browser.</p></iframe><p>b</p>",
            "a\n\n[The bridge](https://www.youtube.com/watch?v=aB3_-xYz012\\&t=95s)\n\nb",
        );
        check(
            "<p>a<iframe src=\"https://player.vimeo.com/video/123?h=0a1b\" aria-label=\"c\">\
             </iframe>b</p>",
            "a\n\n[c](https://vimeo.com/123/0a1b)\n\nb",
        );
        // Loaded late, and without a name of its own.
        check(
            "<iframe src=\"about:blank\" data-src=\"https://www.youtube.com/embed/aB3_-xYz012\">\
             </iframe><iframe data-lazy-src=\"https://player.vimeo.com/video/123\" title=\"\">\
             </iframe>",
            "[YouTube](https://www.youtube.com/watch?v=aB3_-xYz012)\n\n\
             [Vimeo](https://vimeo.com/123)",
        );
    }

    #[test]
    fn every_other_frame_goes() {
        for frame in [
            "<iframe src=\"https://example.com/embed/aB3_-xYz012\" title=\"b\">c</iframe>",
            "<iframe src=\"https://www.youtube.com.example.com/embed/aB3_-xYz012\"></iframe>",
            "<iframe srcdoc=\"<a href='https://www.youtube.com/embed/aB3_-xYz012'>b</a>\"></iframe>",
            "<iframe src=\"javascript:b()//www.youtube.com/embed/aB3_-xYz012\"></iframe>",
            "<iframe hidden src=\"https://www.youtube.com/embed/aB3_-xYz012\"></iframe>",
            "<iframe></iframe>",
        ] {
            check(&format!("<p>a{frame}d</p>"), "ad");
        }
    }

    #[test]
    fn a_video_without_a_poster_keeps_its_caption_too() {
        let caption = "<figcaption>c</figcaption>";
        check(
            &format!(
                "<figure><div><iframe src=\"https://player.vimeo.com/video/123\" title=\"b\">\
                 </iframe></div>{caption}</figure>"
            ),
            "[b](https://vimeo.com/123)\\\n*c*",
        );
        check(
            &format!("<figure>{caption}<audio src=\"/b.mp3\"></audio></figure>"),
            "[b.mp3](https://example.com/b.mp3)\\\n*c*",
        );
    }

    // --- Tables --------------------------------------------------------------

    #[test]
    fn a_simple_table_is_gfm() {
        check(
            "<table><caption>c</caption><thead><tr><th>a</th><th><b>b</b></th></tr></thead>\
             <tbody><tr><td>1|2<p>3</p></td><td><a href=\"/d\">d</a></td></tr>\
             <tr><th>4</th></tr></tbody></table>",
            "*c*\n\n| a | **b** |\n| - | - |\n\
             | 1\\|2<br>3 | [d](https://example.com/d) |\n| **4** |   |",
        );
        // A row without cells is none.
        check("<table><tr></tr><tr><th>a</th><th>b</th></tr><tr></tr><tr><td>1</td><td>2</td></tr></table>", "| a | b |\n| - | - |\n| 1 | 2 |");
        // A header of a row is bold, and the cell after it is not.
        check(
            "<table><tr><th>a</th><th>b</th></tr><tr><th>c</th><td>d</td></tr></table>",
            "| a | b |\n| - | - |\n| **c** | d |",
        );
    }

    #[test]
    fn a_table_gfm_cannot_hold_is_clean_html() {
        check(
            "<p>x</p><table class=\"a\" style=\"width: 9px\"><tr><th colspan=\"2\" onclick=\"a()\">\
             a &lt; b</th></tr><tr><td>**1**<p>2</p></td><td><ul><li><a href=\"/c\">c</a></ul>\
             <pre>d\n\ne</pre></td></tr><tr><td></td><td>~</td></tr></table><p>y</p>",
            "x\n\n<table><tbody>\n\
             <tr><th colspan=\"2\">a &lt; b</th></tr>\n\
             <tr><td>**1**<p>2</p></td><td><ul><li><a href=\"https://example.com/c\">c</a></li></ul>\
             <pre><code>d&#10;&#10;e</code></pre></td></tr>\n\
             <tr><td></td><td>~</td></tr></tbody></table>\n\ny",
        );
    }

    #[test]
    fn a_table_in_html_keeps_its_parts() {
        check("<table><thead><tr><th colspan=\"2\">a</th></tr></thead><tfoot><tr><td>\"b\"</td><td><img src=\"/c.png\" alt='\"c\"'></td></tr></tfoot></table>", "<table><thead>\n<tr><th colspan=\"2\">a</th></tr></thead><tfoot>\n<tr><td>&quot;b&quot;</td><td><img src=\"https://example.com/c.png\" alt=\"&quot;c&quot;\"></td></tr></tfoot></table>");
        // The language of its code would be read by nobody.
        check("<table><tr><th colspan=\"2\">a</th></tr><tr><td><pre class=\"language-c\">b</pre></td><td></td></tr></table>", "<table><tbody>\n<tr><th colspan=\"2\">a</th></tr>\n<tr><td><pre><code>b</code></pre></td><td></td></tr></tbody></table>");
    }

    #[test]
    fn a_table_that_lays_out_the_page_is_its_text() {
        check(
            "<table><tr><td><h2>a</h2><p>b</p></td><td>c</td></tr></table>",
            "## a\n\nb\n\nc",
        );
        check("<p>a</p><table><tr><th></th><th> </th></tr></table>", "a");
        check(
            "<p>a</p><table><tr><th colspan=\"2\"></th></tr></table>",
            "a",
        );
        check(
            "<table><caption>a</caption><tr><th></th></tr><tr><td></td></tr></table>",
            "*a*",
        );
    }

    #[test]
    fn a_table_in_a_list_stays_in_the_item() {
        check(
            "<ul><li>a<table><tr><th>b</th></tr><tr><td>c</td></tr></table></li></ul>",
            "- a\n\n  | b |\n  | - |\n  | c |",
        );
    }

    // --- Footnotes -----------------------------------------------------------

    #[test]
    fn footnotes_are_gfm() {
        check(
            "<p>a<sup id=\"r1\"><a href=\"#n1\">1</a></sup>, b<sup id=\"r2\"><a href=\"#n2\">2</a>\
             </sup>(c)</p><section class=\"footnotes\"><hr><ol>\
             <li id=\"n1\"><p>One.</p><p>More. <a href=\"#r1\">↩</a></p></li>\
             <li id=\"n2\"><i>Two</i>. <a href=\"#r2\">↩</a></li></ol></section><p>d</p>",
            "a[^1], b[^2]\\(c)\n\nd\n\n[^1]: One.\n\n    More.\n\n[^2]: *Two*.",
        );
    }

    #[test]
    fn a_note_may_be_any_block() {
        for tag in ["aside", "dd", "div", "footer", "li", "p", "section"] {
            check(
                &format!("<p>a<a href=\"#n\"><sup>1</sup></a></p><{tag} id=\"n\">b</{tag}>"),
                "a[^1]\n\n[^1]: b",
            );
        }
    }

    #[test]
    fn only_the_first_signs_of_a_note_are_the_way_back() {
        check("<p>a<sup id=\"r\"><a href=\"#n\">1</a></sup></p><ol><li id=\"n\"> <span>^ <a href=\"#r\">a</a></span> b</li></ol>", "a[^1]\n\n[^1]: b");
        check(
            "<p>a<sup><a href=\"#n\">1</a></sup></p><div id=\"n\"><p>b</p><p>^ c</p></div>",
            "a[^1]\n\n[^1]: b\n\n    ^ c",
        );
    }

    #[test]
    fn a_glossary_is_no_list_of_footnotes() {
        check(
            "<p>The <a href=\"#kernel\" id=\"k\">kernel</a> starts.</p>\
             <dl><dt>Terms</dt><dd id=\"kernel\">The core. <a href=\"#k\">Back</a></dd></dl>",
            "The [kernel](https://example.com/blog/post#kernel) starts.\n\n**Terms**\n\n\
             The core. [Back](https://example.com/blog/post#k)",
        );
    }

    #[test]
    fn a_hidden_note_is_still_the_note() {
        let reference = "a<sup id=\"r1\"><a href=\"#n1\">1</a></sup>";
        for note in [
            "<div id=\"n1\" hidden>b</div>",
            "<aside style=\"display:none\"><div id=\"n1\">b</div>c</aside>",
            "<div hidden>c<ol hidden><li id=\"n1\">b <a href=\"#r1\">^</a></li></ol></div>",
        ] {
            check(&format!("<p>{reference}</p>{note}"), "a[^1]\n\n[^1]: b");
        }
        // The text around it goes on.
        check(
            "<div>a<sup><a href=\"#n\">1</a></sup><div hidden><p id=\"n\">b</p></div>c</div>",
            "a[^1]c\n\n[^1]: b",
        );
        // In a form that is left out.
        check("<p>Some text to read.<sup><a href=\"#n\">1</a></sup></p><form><p id=\"n\">b</p></form>", "Some text to read.[^1]\n\n[^1]: b");
    }

    #[test]
    fn a_reference_and_its_note_come_together_or_not_at_all() {
        let note = |number: u8| format!("<p id=\"n{number}\">note {number}</p>");
        let link = |number: u8| format!("<sup><a href=\"#n{number}\">{number}</a></sup>");
        // The note is nowhere: the marker is what it was.
        check(
            &format!("<p>a{}</p>", link(1)),
            "a<sup>[1](https://example.com/blog/post#n1)</sup>",
        );
        // The note says nothing.
        check(
            "<p>a<sup id=\"r1\"><a href=\"#n1\">1</a></sup></p>\
             <p id=\"n1\"><a href=\"#r1\">^</a></p><p>b</p>",
            "a<sup>[1](https://example.com/blog/post#n1)</sup>\n\n\
             [^](https://example.com/blog/post#r1)\n\nb",
        );
        // The reference is where none is written: the note is text.
        for lost in [
            format!("<p>a</p><pre>b{}</pre>", link(1)),
            format!("<p>a</p><p hidden>b{}</p>", link(1)),
        ] {
            let markdown = convert(&format!("{lost}<p>c{}</p>{}{}", link(2), note(1), note(2)));
            let text = markdown.unwrap().text;
            assert!(
                text.ends_with("c[^1]\n\nnote 1\n\n[^1]: note 2"),
                "{lost}: {text}"
            );
        }
        // One lost reference does not take the note from another.
        check(
            &format!("<p hidden>b{}</p><p>c{}</p>{}", link(1), link(1), note(1)),
            "c[^1]\n\n[^1]: note 1",
        );
        check("<p hidden>a<a id=\"r\" href=\"#n\">1</a></p><p>b</p><p id=\"n\"><a href=\"#r\">^</a></p>", "b\n\n[^](https://example.com/blog/post#r)");
        // The first place with a name is the one a link leads to.
        check(
            "<p id=\"n\">a<a href=\"#n\"><sup>1</sup></a></p><p id=\"n\">b</p>",
            "a[<sup>1</sup>](https://example.com/blog/post#n)\n\nb",
        );
        // A hidden note nobody refers to takes with it the references to others.
        // After some of them, no note is one.
        let hidden = |count: u8| -> String {
            let one = |at: u8| format!("<p hidden id=\"n{at}\">a{}</p>", link(at + 1));
            (3..3 + count).map(one).collect()
        };
        let page = |count: u8| {
            format!(
                "<p hidden>{}</p>{}<p>c{}</p>{}",
                link(3),
                hidden(count),
                link(1),
                note(1)
            )
        };
        check(&page(2), "c[^1]\n\n[^1]: note 1");
        check(
            &page(9),
            "c<sup>[1](https://example.com/blog/post#n1)</sup>\n\nnote 1",
        );
    }

    #[test]
    fn notes_refer_to_notes() {
        check(
            "<p>a<sup><a href=\"#n1\">1</a></sup></p>\
             <p id=\"n1\">b<sup><a href=\"#n2\">2</a></sup></p><p id=\"n2\">c</p>",
            "a[^1]\n\n[^1]: b[^2]\n\n[^2]: c",
        );
        // A note with others inside, or with a heading, is a part of the page.
        check(
            "<p>a<sup><a href=\"#n1\">1</a></sup></p>\
             <div id=\"n1\">b<sup><a href=\"#n2\">2</a></sup><p id=\"n2\">c</p></div>",
            "a<sup>[1](https://example.com/blog/post#n1)</sup>\n\nb[^1]\n\n[^1]: c",
        );
        check(
            "<p>a<sup><a href=\"#n1\">1</a></sup></p><div id=\"n1\"><h2>b</h2><p>c</p></div>",
            "a<sup>[1](https://example.com/blog/post#n1)</sup>\n\n## b\n\nc",
        );
    }

    #[test]
    fn the_title_of_the_footnotes_goes_with_them() {
        let start = "<p>a<sup><a href=\"#n\">1</a></sup></p><div><h2>Notes</h2></div>\
                     <div><ol><li id=\"n\">b</li></ol></div>";
        check(start, "a[^1]\n\n[^1]: b");
        check(
            &format!("{start}<h2>c</h2><p>d</p>"),
            "a[^1]\n\n## c\n\nd\n\n[^1]: b",
        );
        check(
            &format!("{start}<p>c</p>"),
            "a[^1]\n\n## Notes\n\nc\n\n[^1]: b",
        );
        check("<p>a<sup><a href=\"#n\">1</a></sup></p><h2>Notes</h2><ol><li id=\"n\">b</li><li><h3>c</h3></li></ol>", "a[^1]\n\n## Notes\n\n1. ### c\n\n[^1]: b");
        check("<p>a<sup><a href=\"#n\">1</a></sup></p><h2>Notes <img src=\"/b.png\"></h2><p id=\"n\">c</p>", "a[^1]\n\n## Notes ![](https://example.com/b.png)\n\n[^1]: c");
        check("<p>a<sup><a href=\"#n\">1</a></sup></p><section><h2>Notes</h2><p id=\"n\">b</p></section><p>c</p>", "a[^1]\n\nc\n\n[^1]: b");
        // With more than notes in the section, it may be the title of that.
        check("<p>a<sup><a href=\"#n\">1</a></sup></p><section>b<h2>c</h2><p id=\"n\">d</p></section><p>e</p>", "a[^1]\n\nb\n\n## c\n\ne\n\n[^1]: d");
        // One after them is of what comes next.
        check("<p>a<sup><a href=\"#n\">1</a></sup></p><section><p id=\"n\">b</p><h2>c</h2></section><p>d</p>", "a[^1]\n\n## c\n\nd\n\n[^1]: b");
        check(
            "<h1>a<sup><a href=\"#n\">1</a></sup></h1><h2>Notes</h2><p id=\"n\">b</p>",
            "# a[^1]\n\n[^1]: b",
        );
        // Not one that says something else.
        check(
            "<h2>a<sup><a href=\"#n\">1</a></sup></h2><p id=\"n\">b</p>",
            "## a<sup>[1](https://example.com/blog/post#n)</sup>\n\nb",
        );
    }

    #[test]
    fn a_footnote_holds_blocks() {
        check(
            "<p>a<a id=\"r\" href=\"#n\">[1]</a></p><div id=\"n\"><a href=\"#r\">^</a> b\
             <pre>c\n\nd</pre></div>",
            "a[^1]\n\n[^1]: b\n\n    ```\n    c\n\n    d\n    ```",
        );
    }

    // --- Hostile input -------------------------------------------------------

    #[test]
    fn nothing_that_runs_is_left() {
        for html in [
            "<script>alert(1)</script>",
            "<img src=x onerror=alert(1)>",
            "<a href=\"javascript:alert(1)\" onclick=\"alert(1)\">a</a>",
            "<a href=\" java\tscript:alert(1)\">a</a>",
            "<a href=\"&#106;avascript&colon;alert(1)\">a</a>",
            "<a href=\"data:text/html,<script>alert(1)</script>\">a</a>",
            "<a href=\"vbscript:alert(1)\">a</a>",
            "<img src=\"javascript:alert(1)\" alt=\"a\">",
            "<img srcset=\"javascript:alert(1) 9x\" data-src=\"data:image/svg+xml,alert(1)\">",
            "<video src=\"javascript:alert(1)\" poster=\"javascript:alert(1)\"></video>",
            "<iframe src=\"https://example.com\" srcdoc=\"<script>alert(1)</script>\"></iframe>",
            "<svg><script>alert(1)</script><a xlink:href=\"javascript:alert(1)\">a</a></svg>",
            "<svg><style><img src=x onerror=alert(1)></style></svg>",
            "<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>",
            "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\">",
            "<style>@import 'javascript:alert(1)'</style>",
            "<form action=\"javascript:alert(1)\"><button formaction=\"javascript:alert(1)\">a</button></form>",
            "<object data=\"javascript:alert(1)\"></object><embed src=\"javascript:alert(1)\">",
            "<scr<script>ipt>alert(1)</scr</script>ipt>",
            "<base href=\"javascript:alert(1)//\"><a href=\"b\">a</a>",
            "<meta http-equiv=\"refresh\" content=\"0;url=javascript:alert(1)\">",
        ] {
            // As text, as the cell of an HTML table and as a GFM one.
            for page in [
                format!("<p>Text.</p>{html}<p>Text.</p>"),
                format!("<table><tr><th colspan=\"2\">a</th></tr><tr><td>{html}</td></tr></table>"),
                format!("<table><tr><th>a</th></tr><tr><td>{html}</td></tr></table>"),
            ] {
                let markdown = convert(&page).unwrap();
                for address in &markdown.images {
                    assert!(address.starts_with("https://example.com/"), "{page}");
                }
                let text = markdown.text.to_lowercase();
                for harm in ["](javascript", "\"javascript", "](data:", "\"data:", "](vbscript"] {
                    assert!(!text.contains(harm), "{page}\n{text}");
                }
                for harm in ["<script", "<img src=x", "<iframe", "<svg", "<style", "srcdoc"] {
                    assert!(!text.contains(harm), "{page}\n{text}");
                }
                assert!(!text.contains(" on"), "{page}\n{text}");
            }
        }
    }

    #[test]
    fn html_written_as_text_stays_text() {
        check(
            "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>",
            "\\<script>alert(1)\\</script>",
        );
        check(
            "<table><tr><th colspan=\"2\">&lt;script&gt;</th></tr></table>",
            "<table><tbody>\n<tr><th colspan=\"2\">&lt;script&gt;</th></tr></tbody></table>",
        );
        check(
            "<p><img src=\"/a.png\" alt=\"](javascript:a) &lt;script&gt;\"></p>",
            "![\\](javascript:a) \\<script>](https://example.com/a.png)",
        );
    }

    /// Each page overflows the stack or grows out of proportion, in the
    /// parser or in htmd, when nothing limits it.
    #[test]
    fn hostile_sizes_do_not_blow_up() {
        let sources = format!("<source srcset='{}'>", "a.png 1w, ".repeat(1600)).repeat(64);
        // Two megabytes in one tag, which html5ever takes longer than 12 s to
        // read.
        let attributes: Vec<String> = (0..200_000).map(|name| format!("a{name}=1")).collect();
        for html in [
            "<div>".repeat(5000),
            "<blockquote>a".repeat(5000),
            "<ul><li>a".repeat(5000),
            "<table><tr><th colspan=\"2\">a</th></tr><tr><td>".repeat(5000),
            "<p><b><i>a".repeat(5000),
            "<b>(</b><i>a</i>".repeat(5000),
            "<form>a</form>".repeat(5000),
            format!("<p {}>a</p>", attributes.join(" ")),
            format!("<p>a{}</p>", "&".repeat(50_000)),
            format!("<img src=\"a\" alt=\"{}\">b", "&".repeat(50_000)),
            format!("<picture>{sources}{}</picture>", "<img src=a>".repeat(5000)),
            format!(
                "<table><tr>{}</tr>{}</table>",
                "<th>a</th>".repeat(2000),
                "<tr><td>a</td></tr>".repeat(2000)
            ),
        ] {
            let start: String = html.chars().take(60).collect();
            let length = convert(&html).map_or(0, |markdown| markdown.text.len());
            assert!(length < 4 * 1024 * 1024, "{length} bytes for {start}");
        }
    }

    #[test]
    fn html_past_the_limit_is_refused() {
        let html = format!("a{}", " ".repeat(MAX_HTML - 1));
        assert_eq!(convert(&html).unwrap().text, "a");
        assert_eq!(
            convert(&format!("{html} ")),
            Err(ContentError::TooLarge {
                limit: MAX_HTML,
                announced: None,
            })
        );
    }

    #[test]
    fn the_limit_is_on_what_is_left_of_the_page() {
        let six_mb = "x".repeat(6 * 1024 * 1024);
        for weight in [
            format!("<img src=\"data:image/png;base64,{six_mb}\">"),
            format!("<style>{six_mb}</style>"),
            format!("<script>var a = \"{six_mb}\";</script>"),
            format!("<svg><path d=\"{six_mb}\"></path></svg>"),
            format!("<!-- {six_mb} -->"),
        ] {
            let html = format!("<p>Short.</p>{weight}<p>Article.</p>");
            assert!(html.len() > MAX_HTML);
            assert_eq!(convert(&html).unwrap().text, "Short.\n\nArticle.");
        }
    }

    #[test]
    fn the_page_as_it_came_has_a_larger_limit() {
        let page = |length: usize| {
            let start = "<p>a</p><!--";
            format!("{start}{}-->", " ".repeat(length - start.len() - 3))
        };
        assert_eq!(convert(&page(MAX_PAGE)).unwrap().text, "a");
        let html = page(MAX_PAGE + 1);
        assert_eq!(
            convert(&html),
            Err(ContentError::TooLarge {
                limit: MAX_PAGE,
                announced: None,
            })
        );
    }

    #[test]
    fn what_is_left_of_a_large_page_is_still_limited() {
        let text = "<p>a</p>".repeat(MAX_HTML / 8 + 1);
        let html = format!("<style>{}</style>{text}", "x".repeat(MAX_HTML));
        assert_eq!(
            convert(&html),
            Err(ContentError::TooLarge {
                limit: MAX_HTML,
                announced: None,
            })
        );
    }

    #[test]
    fn past_the_limit_of_addresses_links_are_text() {
        let html = format!(
            "<a href=\"/{}\">{}</a><p><a href=\"/b\">b</a> <img src=\"/c.png\" alt=\"d\"></p>",
            "x".repeat(16_000),
            "<p>a</p>".repeat(600)
        );
        let markdown = convert(&html).unwrap();
        assert!(markdown.text.starts_with("[a](https://example.com/xxx"));
        assert!(markdown.text.ends_with("\n\na\n\na\n\nb d"));
        assert!(markdown.images.is_empty());
    }

    #[test]
    fn past_the_limit_of_marks_text_goes_without() {
        let html = format!("<b><i>{}</i></b><p><b>b</b></p>", "<p>a</p>".repeat(6000));
        let markdown = convert(&html).unwrap();
        assert!(markdown.text.starts_with("***a***\n\n***a***"));
        assert!(markdown.text.ends_with("\n\na\n\na\n\n**b**"));
        // Each element has a right to its own.
        let markdown = convert(&"<p><b>a</b></p>".repeat(12_000)).unwrap();
        assert!(markdown.text.ends_with("**a**"));
    }

    // --- Whole pages ---------------------------------------------------------

    /// The Markdown and the images of a fixture, as one text.
    fn page(html: &str) -> String {
        let markdown = convert(html).unwrap();
        format!(
            "{}\n\n=== images ===\n{}",
            markdown.text,
            markdown.images.join("\n")
        )
    }

    #[test]
    fn news() {
        insta::assert_snapshot!(page(include_str!("fixtures/news.html")));
    }

    #[test]
    fn tech_blog() {
        insta::assert_snapshot!(page(include_str!("fixtures/tech-blog.html")));
    }

    #[test]
    fn encyclopedia() {
        insta::assert_snapshot!(page(include_str!("fixtures/encyclopedia.html")));
    }

    #[test]
    fn figure_video() {
        insta::assert_snapshot!(page(include_str!("fixtures/figure-video.html")));
    }

    #[test]
    fn instapaper_parse() {
        insta::assert_snapshot!(page(include_str!("fixtures/instapaper-parse.html")));
    }
}
