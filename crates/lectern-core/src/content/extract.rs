// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Lectern's own extraction of an article, when Instapaper does not parse it
//! (DEC-020): the article's HTML, and what the page says of itself. Written
//! by TAR-041.
//!
//! [`extract`] reads the [`Page`] that `fetch.rs` downloaded, with
//! `dom_smoothie`, which is Mozilla's Readability (Firefox's reader view) in
//! Rust. It has no HTTP client, so nothing else is ever asked for: not the
//! next page of the article, not a frame, not an image.
//!
//! **Almost everything passes for an article.** Readability looks for the part
//! of the page with the most text. When none stands out it takes the whole
//! page, and it does not judge what it took. These come out as articles, with
//! the few words they have: a page that asks for a login, or to verify that
//! one is human; an error page that comes with a 200; "please enable
//! JavaScript", when the text says it; a front page, with its headlines; a
//! page that is only a menu, or only an image.
//!
//! [`ContentError::NoArticle`] is for the page with nothing to see: one that
//! only a script fills, whose warning, if any, is in a `<noscript>`. Nothing
//! here guesses better; what its caller has to tell them apart is the number
//! of words.
//!
//! A page that a script fills and that has an image in its `<noscript>`, as a
//! logo or a tracking pixel, is not that page: the image is kept, since the
//! images of a `<noscript>` are those of lazy pages, and the page comes out as
//! an article with no words.
//!
//! # Hostile pages
//!
//! A page is whatever a server sends, and html5ever follows the HTML standard,
//! which sets no limits: tens of thousands of nested `<span>` overflow the
//! stack, some thousands of nested `<div>` take minutes, and one tag with
//! megabytes of attributes takes longer still. So `dom_smoothie` never reads
//! the page itself. It reads what `balance` (TAR-040) leaves of it, which has
//! no element more than 100 deep, every element closed, and the attributes of
//! a tag that has many cut; and of that, only the attributes that something
//! reads. The page is refused, for good, when:
//!
//! - it is longer than [`MAX_PAGE`] (32 MiB), as it came and decoded: `balance`
//!   reads it once, in the time of its length;
//! - what `balance` leaves is longer than [`MAX_HTML`] (4 MiB), or has more
//!   than 100,000 elements. The scripts, the styles, the drawings, and the
//!   images that a page writes into its addresses (those of 16 KiB or more, on
//!   a tag with many attributes) do not count, so a short article among 6 MB
//!   of them is read. Many images of less, as 600 of 9 KB, still do count, and
//!   say nothing to a reader: Markdown has no `data:` addresses.
//!
//! A page deeper than [`MAX_DEPTH`] is read, with the words of what is too deep
//! in the element around it. Most of what `dom_smoothie` does for an element looks at
//! the elements inside it, and some of that again at those in each of them, so
//! the time grows with the elements and with the square of the depth: `<div>`
//! around `<ol>` around empty elements, 250 levels deep, took 17 s. html5ever
//! adds elements that the page left out (`<tbody>`, `<tr>`): in 24,000 pages of
//! random tags the tree was deeper than `balance` leaves it by four levels at
//! most, and 49 nested `<table><td>`, which make 196 levels, take 0.4 s.
//!
//! The attributes are filtered because `dom_smoothie` joins those of a `<div>`
//! or a `<section>` that it unwraps into the element inside, again for each
//! level, and 250 nested `<div>` of 810 different attributes each took 282 s.
//! What stays is what it reads and what the conversion to Markdown reads
//! (`attributes.rs`), which does not grow with the page: 99 nested `<div>` of
//! 500 attributes each take 0.1 s. Of those of a `<figure>` that may be the
//! address of its image, only the first stays, for `dom_smoothie` looks through
//! the whole figure for each one: 97 nested `<figure>` of 505 took 48 s, and
//! take 0.5 s. An `<object>` is taken out, with what it
//! holds left in its place, for the library writes it out as HTML once for
//! each `<object>` around it: 126 of them took 246 s.
//!
//! The title and the JSON-LD are read from the page itself, up to 256 KB each,
//! since `balance` leaves them out. The JSON-LD is read by `dom_smoothie` only
//! if `serde_json` reads it as JSON, which also refuses what nests more than
//! 128 levels: its other reader, `gjson`, does not check what it is given, and
//! a `\u` followed by a letter with an accent makes it write a string that is
//! not UTF-8, which aborts the app. At most 16 scripts are read, since each
//! one is compared with the title and the headings, and what is read is put
//! after the page, with `<` written in another way, or a `<!--<script>` in a
//! string would hide the page. The other things said by the page are cut: the
//! address of a link or of a cover at 8 KiB, the title at 10,000 characters,
//! the description at 20,000, the author and the name of the site at 1,000. A
//! `<meta>` attribute of 16 KiB or more does not reach the reader at all, as
//! `balance` takes it with the images. Of the title, which is compared with
//! every heading of the page, only the first 1,000 characters are.
//!
//! The worst cases measured, in a release build on a desktop computer of 2026
//! with the machine busy (the load was 13 to 24 on 24 cores), as time of
//! processor and not of clock, on more than 360 shapes of hostile page of 4
//! MiB, and of 33.5 MB, just under the 32 MiB, read on a thread of 2 MiB of
//! stack, which none of them overflows:
//!
//! - 4.0 s of processor and 69 MB, for 4 MiB of `<p>` that have 450 attributes
//!   each, no two the same, and 3.2 s for the same in `<div>`. It is believed
//!   to be the table of names of html5ever; nobody profiled it. The others of
//!   4 MiB take less than 1.5 s;
//! - 4.9 s and 38 MB for 97 `<ul>` nested around 93,000 empty `<i></i>`, which
//!   is the worst of the pairs of elements that were tried (nested, with
//!   hundreds of leaves) at the depth that is let through. Six of them at once
//!   take 10 s each: the same page costs twice the processor when the machine
//!   is busy. It is the most that a page within the limits takes;
//! - 2.1 s and 68 MB for a page of 32 MiB that keeps a hundred elements open
//!   (`<h7>` a hundred times and then `<h1>` again and again), almost all of it
//!   in `balance`. The others of 32 MiB take less than 2 s, and the most memory
//!   of all is 100 MB;
//! - the real pages, 156 of them (158 files), take 0.4 s in all, 35 ms the
//!   slowest, and the largest, 1.9 MB, is 0.9 MB for `dom_smoothie`.
//!
//! That is why [`extract`] runs on one of tokio's blocking threads and not on
//! an async one, where five seconds, or ten, would stop everything else.

use std::fmt;

use dom_smoothie::{Config, Readability};
use jiff::civil::{DateTime, Time};
use jiff::tz::Offset;
use jiff::Timestamp;
use url::Url;

use super::fetch::{without_secrets, Page};
use super::markdown::balance::balance_within;
use super::markdown::{MAX_HTML, MAX_PAGE};
use super::ContentError;
use head::Head;
use shape::elements;

mod attributes;
mod head;
mod shape;

/// The most elements of a page that is read, as in `article_scraper`. Of 156
/// real pages the largest had 15,201.
const MAX_ELEMENTS: usize = 100_000;

/// How deep the elements of a page nest when `dom_smoothie` reads it, which
/// takes the square of it: at 250 levels 17 s for 650 KB. What is deeper stays,
/// without its paragraphs. Of 156 real pages the deepest had 36.
const MAX_DEPTH: usize = 100;

/// The longest title kept, in characters. It is the longest of all that a page
/// says of itself that is read as a line: of 156 real pages, the longest had
/// 144.
const MAX_TITLE: usize = 10_000;

/// How much of the title is compared with the headings of the page, in
/// characters. Readability compares the two to leave out of the article the
/// heading that repeats the title, and the time of each comparison grows with
/// the length of both, so a title of megabytes and thousands of headings took
/// minutes. A title that is longer is compared by its first characters, which
/// is as good as it gets: the one that is given back is whole.
const MAX_COMPARED: usize = 1_000;

/// The longest description kept, in characters. Of 156 real pages the longest
/// had 11,444, and some sites put the whole article there.
const MAX_DESCRIPTION: usize = 20_000;

/// The longest author, and the longest name of a site, in characters. Several
/// authors come in one, separated by commas.
const MAX_SAID: usize = 1_000;

/// The longest address taken from a page, in bytes: a base is written again
/// in each link of the article.
const MAX_ADDRESS: usize = 8 * 1024;

/// An article, as the page has it.
#[derive(Clone)]
pub struct Article {
    /// The article's HTML, still the page's: hostile, and with its links as
    /// they were written. `from_html` (TAR-040) cleans it.
    ///
    /// It can be longer than the page, whose size `fetch.rs` limits: a letter
    /// takes more bytes than in an old charset, and a lone `&` is `&amp;`.
    /// So `from_html` may still answer [`ContentError::TooLarge`], for good.
    pub html: String,
    /// What the relative links of `html` are relative to: `<base href>`, or
    /// the address of the page. Always `http` or `https`, with no user and no
    /// password.
    pub base: Url,
    /// The title the page gives itself. The article's HTML does not repeat
    /// it, as a rule.
    pub title: Option<String>,
    /// The author, or several separated by commas. Some pages have it only as
    /// a line of the text ("By Ana Souza"), which comes as it is.
    pub author: Option<String>,
    /// When it was published. A date alone is at noon in UTC, which is the
    /// same day in almost every time zone.
    pub published_at: Option<Timestamp>,
    /// What the page says it is about, never a piece of its text.
    pub description: Option<String>,
    /// The cover, always `http` or `https`.
    pub image_url: Option<Url>,
    /// The name of the site.
    pub site_name: Option<String>,
}

// What the user reads, and where.
impl fmt::Debug for Article {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Article")
            .field("bytes", &self.html.len())
            .finish_non_exhaustive()
    }
}

/// Finds the article in `page`.
///
/// The work is done in one of tokio's blocking threads, which has a stack of
/// 2 MiB, and goes on to its end even if the future is dropped. In the worst
/// case it takes five seconds of processor, and ten when the machine is busy.
///
/// # When to try again
///
/// The page is the same until it is downloaded again.
///
/// **Never**, after an error that is for good:
///
/// - [`ContentError::TooManyElements`]: over 100,000;
/// - [`ContentError::TooLarge`]: over 32 MiB, or over 4 MiB without its
///   scripts, its styles and the images written into it.
///
/// **A few times, on different days**, and then never, as it is most often
/// for good, but may be of the moment, as the login page of a hotel's Wi-Fi:
///
/// - [`ContentError::Empty`]: the page has nothing in it;
/// - [`ContentError::NoArticle`].
pub async fn extract(page: Page) -> Result<Article, ContentError> {
    on_a_thread(move || read(&page.html(), page.address())).await
}

/// Runs `work` on one of tokio's blocking threads. If the library panics, it
/// has no article to give either.
async fn on_a_thread(
    work: impl FnOnce() -> Result<Article, ContentError> + Send + 'static,
) -> Result<Article, ContentError> {
    let work = tokio::task::spawn_blocking(work);
    work.await.unwrap_or(Err(ContentError::NoArticle))
}

/// Finds the article in the HTML of the page at `address`.
fn read(html: &str, address: &Url) -> Result<Article, ContentError> {
    if html.trim().is_empty() {
        return Err(ContentError::Empty);
    }
    let config = Config {
        // Read below.
        disable_json_ld: true,
        // The conversion finds the language of the code and the formulas by
        // them.
        keep_classes: true,
        ..Config::default()
    };
    let mut readability = Readability::new(bounded(html)?, None, Some(config))
        .map_err(|_| ContentError::NoArticle)?;

    let bases = readability.doc.select("base[href]");
    let written = bases.iter().next().and_then(|base| base.attr("href"));
    let base = written
        .and_then(|href| web_address(address, &href))
        .unwrap_or_else(|| address.clone());
    // Or every link would come out with it.
    bases.remove();

    let said = readability.get_article_metadata(readability.parse_json_ld());
    let title = text(&said.title, MAX_TITLE);
    // `parse` reads the tags again. It leaves the title out of the article,
    // for which it compares it with each heading: one of megabytes, the page's
    // or an `<h1>` that it takes for one, would be minutes. And it looks for
    // the author in the text when there is none.
    if let Some(body) = readability.doc.body() {
        for (name, said) in [
            ("dc:title", Some(compared(title.as_deref()))),
            ("dc:creator", said.byline.as_deref()),
        ] {
            let meta = readability.doc.tree.new_element("meta");
            meta.set_attr("property", name);
            meta.set_attr("content", said.unwrap_or_default());
            body.append_child(&meta);
        }
    }
    // `dom_smoothie` removes an `<object>` with what it has inside, but for
    // one that holds a video, which it looks for in the object written out as
    // HTML: one that holds another, and so on, is written out once for each
    // one around it, 246 s for 126 of them. The conversion drops the tag too.
    for object in readability.doc.select("object").nodes() {
        // One with nothing in it is left, and `dom_smoothie` drops it.
        if let Some(first) = object.first_child() {
            first.unwrap_node();
        }
    }
    readability
        .doc
        .select(attributes::ELEMENTS)
        .retain_attrs(&attributes::KEPT);
    for figure in readability.doc.select("figure").nodes() {
        let written = figure.attrs();
        figure.retain_attrs(&attributes::of_figure(
            written.iter().map(|one| (&*one.name.local, &*one.value)),
        ));
    }
    let article = readability.parse().map_err(|_| ContentError::NoArticle)?;

    Ok(Article {
        html: article.content.to_string(),
        title,
        author: article
            .byline
            .as_deref()
            .and_then(|author| text(author, MAX_SAID)),
        published_at: said.published_time.as_deref().and_then(instant),
        // `parse` would give the first paragraph if there is none.
        description: said
            .excerpt
            .as_deref()
            .and_then(|said| text(said, MAX_DESCRIPTION)),
        image_url: said.image.and_then(|image| web_address(&base, &image)),
        site_name: said
            .site_name
            .as_deref()
            .and_then(|name| text(name, MAX_SAID)),
        base,
    })
}

/// The page for `dom_smoothie` to read, which would take minutes, or the whole
/// stack, on one that nests without end: what `balance` leaves of it, if that
/// is not too much, after the two things of the head that it does not leave,
/// the `<title>` and the JSON-LD.
///
/// The limits are on what is left: the scripts, the styles and the images
/// inside the addresses of a page may have megabytes around a short article.
fn bounded(html: &str) -> Result<String, ContentError> {
    if html.len() > MAX_PAGE {
        return Err(ContentError::TooLarge {
            limit: MAX_PAGE,
            announced: None,
        });
    }
    let body = balance_within(html, MAX_HTML, MAX_DEPTH).ok_or(ContentError::TooLarge {
        limit: MAX_HTML,
        announced: None,
    })?;
    if elements(&body) > MAX_ELEMENTS {
        return Err(ContentError::TooManyElements {
            limit: MAX_ELEMENTS,
        });
    }

    let head = Head::of(html);
    Ok(["<title>", &head.title, "</title>", &body, &head.json_ld].concat())
}

/// The address `written` in a page, whose links are relative to `base`.
fn web_address(base: &Url, written: &str) -> Option<Url> {
    base.join(written)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .map(without_secrets)
        .filter(|url| url.as_str().len() <= MAX_ADDRESS)
}

/// `written` in one line, up to `limit` characters, if it says anything.
fn text(written: &str, limit: usize) -> Option<String> {
    let mut text = String::new();
    // A NUL in a JSON string is one of the control characters.
    for word in written
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
    {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(word);
    }
    if let Some((end, _)) = text.char_indices().nth(limit) {
        text.truncate(end);
    }
    (!text.is_empty()).then_some(text)
}

/// The title that is compared with the headings: its first [`MAX_COMPARED`]
/// characters, and a dash when the page has none, so that Readability does not
/// look for one among the headings.
fn compared(title: Option<&str>) -> &str {
    let title = title.unwrap_or("-");
    title
        .char_indices()
        .nth(MAX_COMPARED)
        .map_or(title, |(end, _)| &title[..end])
}

/// The instant of a date as pages write it, in ISO 8601. One with no time
/// zone is in UTC, and one with no time is at noon.
fn instant(written: &str) -> Option<Timestamp> {
    let written = written.trim();
    if let Ok(instant) = written.parse() {
        return Some(instant);
    }
    let date: DateTime = written.parse().ok()?;
    let date = if date.time() == Time::midnight() {
        date.date().at(12, 0, 0, 0)
    } else {
        date
    };
    Offset::UTC.to_timestamp(date).ok()
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::process::Command;

    use mockito::{Matcher, Server};

    use super::super::fetch::Fetcher;
    use super::super::markdown::balance::balance;
    use super::super::markdown::from_html;
    use super::head::{Head, MAX_HEAD, MAX_JSON_LD};
    use super::*;

    type TestResult = Result<(), Box<dyn Error>>;

    const ADDRESS: &str = "https://example.org/blog/post.html";

    /// Some paragraphs of an article, long enough to be one.
    fn paragraphs() -> String {
        let paragraphs = (1..=8).map(|number| {
            format!(
                "<p>Paragraph {number} tells, with some commas, how the river rose in the \
                 night, and what the people of the town did about it, until the morning.</p>"
            )
        });
        paragraphs.collect::<Vec<_>>().concat()
    }

    /// The page of an article: `head` in its head, `body` before the text.
    fn page(head: &str, body: &str) -> String {
        format!(
            "<!DOCTYPE html><html><head>{head}</head><body>\
             <nav><a href=\"/\">Home</a> <a href=\"/about\">About</a></nav>\
             <article>{body}{}</article>\
             <footer><a href=\"/terms\">Terms of use</a></footer></body></html>",
            paragraphs()
        )
    }

    fn extracted(html: &str) -> Result<Article, ContentError> {
        read(html, &Url::parse(ADDRESS).unwrap())
    }

    /// The article of a page with `head`.
    fn with_head(head: &str) -> Article {
        extracted(&page(head, "")).unwrap()
    }

    /// The text of an article, with one space between its words.
    fn words_of(article: &Article) -> String {
        let document = Readability::from(article.html.replace('<', " <")).doc;
        let text = document.root().text();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    // --- The article ----------------------------------------------------------

    #[test]
    fn the_article_comes_without_the_rest_of_the_page() {
        let code = "<pre><code class=\"language-rust\">fn main() {}</code></pre>";
        let html = page(
            "",
            &format!("<p>The <a href=\"../a#b\">first</a>.</p>{code}"),
        );

        let article = extracted(&html).unwrap();

        // As the page wrote them: the conversion resolves the links, and
        // reads the language of the code.
        assert!(article.html.contains("<a href=\"../a#b\">first</a>"));
        assert!(article.html.contains(code));
        let words = words_of(&article);
        assert!(words.starts_with("The first "), "{words}");
        assert!(words.ends_with("until the morning."), "{words}");
        assert!(words.contains("Paragraph 1 ") && words.contains("Paragraph 8 "));
        assert!(!words.contains("About") && !words.contains("Terms"));
    }

    #[test]
    fn the_title_is_not_in_the_article() {
        let title = "The night the river rose";
        let html = page(
            &format!("<title>{title}</title>"),
            &format!("<h1>{title}</h1>"),
        );

        let article = extracted(&html).unwrap();

        assert_eq!(article.title.as_deref(), Some(title));
        assert!(!words_of(&article).contains(title));
    }

    #[test]
    fn a_page_with_nothing_in_it_is_empty() {
        for html in ["", " \n\t "] {
            assert_eq!(extracted(html).unwrap_err(), ContentError::Empty);
        }
    }

    #[test]
    fn a_page_with_too_many_elements_is_refused() {
        for (elements, refused) in [(MAX_ELEMENTS, false), (MAX_ELEMENTS + 1, true)] {
            let result = extracted(&"<hr>".repeat(elements));

            let limit = MAX_ELEMENTS;
            let error = result.unwrap_err();
            assert_eq!(error == ContentError::TooManyElements { limit }, refused);
        }
    }

    /// The next page of the article, frames, images and the rest stay where
    /// they are: the only request is the one of `fetch.rs`.
    #[tokio::test]
    async fn the_page_is_the_only_request() -> TestResult {
        let mut server = Server::new_async().await;
        let site = server.url();
        let html = page(
            &format!(
                "<link rel=\"next\" href=\"{site}/other/2\">\
                 <link rel=\"canonical\" href=\"{site}/other/canonical\">\
                 <link rel=\"amphtml\" href=\"{site}/other/amp\">\
                 <link rel=\"icon\" href=\"/other/icon.png\">\
                 <meta http-equiv=\"refresh\" content=\"0; url=/other/moved\">\
                 <meta property=\"og:image\" content=\"/other/cover.png\">"
            ),
            "<a href=\"/other/all\">View as a single page</a>\
             <iframe src=\"/other/frame\"></iframe><img src=\"/other/image.png\">\
             <a class=\"next\" href=\"/other/2\">Next page</a>",
        );
        let first = server
            .mock("GET", "/article")
            .with_header("content-type", "text/html")
            .with_body(html)
            .create_async()
            .await;
        let others = server
            .mock("GET", Matcher::Regex("^/other/".to_owned()))
            .expect(0)
            .create_async()
            .await;

        let page = Fetcher::new()?.fetch(&format!("{site}/article")).await?;
        let article = extract(page).await?;

        first.assert_async().await;
        others.assert_async().await;
        assert_eq!(article.base.as_str(), format!("{site}/article"));
        let cover = article.image_url.ok_or("no cover")?;
        assert_eq!(cover.as_str(), format!("{site}/other/cover.png"));
        assert!(article.html.contains("Paragraph 8"));
        Ok(())
    }

    #[tokio::test]
    async fn a_panic_of_the_library_is_no_article() {
        let result = on_a_thread(|| panic!("the test's")).await;

        assert_eq!(result.unwrap_err(), ContentError::NoArticle);
    }

    #[test]
    fn debug_shows_nothing_of_the_article() {
        let article = with_head("<title>The night the river rose</title>");

        let shown = format!("{article:?}");

        assert_eq!(
            shown,
            format!("Article {{ bytes: {}, .. }}", article.html.len())
        );
    }

    // --- What passes for an article -------------------------------------------

    /// The text that the library takes for an article where there is none, or
    /// `None` for [`ContentError::NoArticle`]. If one of these changes, change
    /// the docs of the module too.
    #[test]
    fn what_passes_for_an_article_is_known() {
        for (html, found) in [
            (
                "<h1>Sign in</h1><form><label>E-mail: <input></label></form>\
                 <p>Sign in to read this article.</p>",
                Some("Sign in E-mail: Sign in to read this article."),
            ),
            (
                "<h1>404</h1><p>The page you are looking for does not exist.</p>",
                Some("404 The page you are looking for does not exist."),
            ),
            (
                "<h1>One more step</h1><p>Verify that you are human to go on.</p>",
                Some("One more step Verify that you are human to go on."),
            ),
            (
                "<div id=\"app\"><p>Please enable JavaScript to use this site.</p></div>",
                Some("Please enable JavaScript to use this site."),
            ),
            (
                "<h2><a href=\"/1\">A headline</a></h2><p>What happened, in a line.</p>\
                 <h2><a href=\"/2\">Another headline</a></h2><p>And this, in another.</p>",
                Some(
                    "A headline What happened, in a line. \
                     Another headline And this, in another.",
                ),
            ),
            (
                "<nav><ul><li><a href=\"/news\">News</a></li><li><a href=\"/sport\">Sport</a>\
                 </li></ul></nav>",
                Some("News Sport"),
            ),
            ("<img src=\"photo.jpg\">", Some("")),
            // The text is written by a script, and the only image the page
            // has of its own is in the `<noscript>`.
            (
                "<div id=\"root\"></div><script>start()</script>\
                 <noscript><img src=\"logo.png\"></noscript>",
                Some(""),
            ),
            (
                "<div id=\"root\"></div><script>start()</script>\
                 <noscript>You need to enable JavaScript to run this app.</noscript>",
                None,
            ),
            ("<div id=\"root\"></div>", None),
        ] {
            let words = match extracted(&format!("<html><body>{html}</body></html>")) {
                Ok(article) => Some(words_of(&article)),
                Err(error) => {
                    assert_eq!(error, ContentError::NoArticle);
                    None
                }
            };
            assert_eq!(words.as_deref(), found, "{html}");
        }
    }

    // --- From the page to the Markdown ----------------------------------------

    /// The Markdown of what `body` adds to the page of an article.
    fn markdown(body: &str) -> String {
        let article = extracted(&page("", body)).unwrap();
        let text = from_html(&article.html, Some(&article.base)).unwrap().text;
        let (added, _) = text.split_once("Paragraph 1 ").unwrap();
        added.trim().to_owned()
    }

    /// `balance` writes a formula and the image of a `<noscript>` in marks of
    /// its own, which Readability must let through.
    #[test]
    fn formulas_and_lazy_images_reach_the_markdown() {
        for (body, expected) in [
            (
                "<p>So <math><semantics><msup><mi>x</mi><mn>2</mn></msup>\
                 <annotation encoding=\"application/x-tex\">x^2</annotation></semantics></math> \
                 grows.</p>",
                "So $x^2$ grows.",
            ),
            (
                "<p>So <script type=\"math/tex\">x^2</script> grows.</p>",
                "So $x^2$ grows.",
            ),
            (
                "<p>Then</p><script type=\"math/tex; mode=display\">x^2 = y</script>",
                "Then\n\n$$x^2 = y$$",
            ),
            (
                "<img class=\"lazy\" src=\"data:image/gif;base64,R0\">\
                 <noscript><img src=\"/river.jpg\" alt=\"The river\"></noscript>",
                "![The river](https://example.org/river.jpg)",
            ),
            (
                "<img data-src=\"/river.jpg\" alt=\"The river\">",
                "![The river](https://example.org/river.jpg)",
            ),
            // A lazy image needs no placeholder in its `src`.
            (
                "<img class=\"lazy\" data-src=\"/river.jpg\" alt=\"The river\">",
                "![The river](https://example.org/river.jpg)",
            ),
        ] {
            assert_eq!(markdown(body), expected, "{body}");
        }
    }

    #[test]
    fn links_code_and_notes_reach_the_markdown() {
        for (body, expected) in [
            (
                "<p>The <a href=\"../a\">first</a>.</p>",
                "The [first](https://example.org/a).",
            ),
            (
                "<pre><code class=\"language-rust\">fn main() {}</code></pre>",
                "```rust\nfn main() {}\n```",
            ),
            (
                "<p>A note<sup><a href=\"#n1\" id=\"r1\">1</a></sup>.</p>\
                 <ol><li id=\"n1\">The note. <a href=\"#r1\">back</a></li></ol>",
                "A note[^1].",
            ),
        ] {
            assert_eq!(markdown(body), expected, "{body}");
        }
    }

    // --- The base -------------------------------------------------------------

    #[test]
    fn the_base_is_the_page_or_what_it_says() {
        let long = format!("/{}/", "a".repeat(MAX_ADDRESS));
        for (head, base) in [
            ("", ADDRESS),
            ("<base target=\"_blank\">", ADDRESS),
            ("<base href=\"/other/\">", "https://example.org/other/"),
            (
                "<base href=\"//cdn.example/a/b\">",
                "https://cdn.example/a/b",
            ),
            // Only the first one counts, as in a browser.
            (
                "<base target=\"_top\"><base href=\"/1/\"><base href=\"/2/\">",
                "https://example.org/1/",
            ),
            (
                "<base href=\"https://user:secret@example.net/a/\">",
                "https://example.net/a/",
            ),
            ("<base href=\"javascript:alert(1)\">", ADDRESS),
            ("<base href=\"file:///home/\">", ADDRESS),
            ("<base href=\"http://[\">", ADDRESS),
            (&format!("<base href=\"{long}\">"), ADDRESS),
        ] {
            let html = page(head, "<p>The <a href=\"b.html\">first</a>.</p>");

            let article = extracted(&html).unwrap();

            assert_eq!(article.base.as_str(), base, "{head}");
            assert!(article.html.contains("<a href=\"b.html\">"), "{head}");
        }
    }

    // --- What the page says of itself -----------------------------------------

    #[test]
    fn a_page_says_what_it_is_in_its_meta_tags() {
        let article = with_head(
            "<title>The river - The Daily</title>\
             <meta property=\"og:title\" content=\"The night the river rose\">\
             <meta property=\"og:description\" content=\"How a town\n  woke up &amp;amp; ran.\">\
             <meta property=\"og:site_name\" content=\"The Daily\">\
             <meta property=\"og:image\" content=\"/images/river.jpg\">\
             <meta property=\"article:published_time\" content=\"2024-05-10T08:30:00-03:00\">\
             <meta name=\"author\" content=\"Ana Souza\">",
        );

        assert_eq!(article.title.as_deref(), Some("The night the river rose"));
        assert_eq!(
            article.description.as_deref(),
            Some("How a town woke up & ran.")
        );
        assert_eq!(article.site_name.as_deref(), Some("The Daily"));
        assert_eq!(
            article.image_url.as_ref().map(Url::as_str),
            Some("https://example.org/images/river.jpg")
        );
        assert_eq!(article.author.as_deref(), Some("Ana Souza"));
        assert_eq!(
            article.published_at,
            Some("2024-05-10T11:30:00Z".parse().unwrap())
        );
    }

    #[test]
    fn a_page_says_what_it_is_in_its_json_ld() {
        let article = with_head(
            "<script type=\"application/ld+json\">{\"@context\": \"https://schema.org\", \
             \"@type\": \"NewsArticle\", \"headline\": \"The night the river rose\", \
             \"author\": [{\"name\": \"Ana Souza\"}, {\"name\": \"Rui Lima\"}], \
             \"publisher\": {\"name\": \"The Daily\"}, \"datePublished\": \"2024-05-10\", \
             \"description\": \"How a\\u0000town woke up.\", \
             \"image\": \"river.jpg\"}</script>",
        );

        assert_eq!(article.title.as_deref(), Some("The night the river rose"));
        assert_eq!(article.author.as_deref(), Some("Ana Souza, Rui Lima"));
        assert_eq!(article.site_name.as_deref(), Some("The Daily"));
        assert_eq!(article.description.as_deref(), Some("How a town woke up."));
        assert_eq!(
            article.published_at,
            Some("2024-05-10T12:00:00Z".parse().unwrap())
        );
        assert_eq!(
            article.image_url.as_ref().map(Url::as_str),
            Some("https://example.org/blog/river.jpg")
        );
    }

    /// Nothing is made up: not the address for a title, nor the first
    /// paragraph for a description.
    #[test]
    fn a_page_that_says_nothing_has_nothing_said() {
        for head in [
            "",
            "<title> </title><meta property=\"og:title\" content=\" \">\
             <meta name=\"description\" content=\"\"><meta name=\"author\" content=\"&nbsp;\">\
             <meta property=\"og:image\" content=\"data:image/png;base64,AA\">\
             <meta property=\"article:published_time\" content=\"[object Object]\">",
        ] {
            let article = with_head(head);

            assert_eq!(article.title, None);
            assert_eq!(article.author, None);
            assert_eq!(article.published_at, None);
            assert_eq!(article.description, None);
            assert_eq!(article.image_url, None);
            assert_eq!(article.site_name, None);
        }
    }

    #[test]
    fn the_title_of_the_window_loses_the_name_of_the_site() {
        let article = with_head("<title>The night the river rose - The Daily</title>");

        assert_eq!(article.title.as_deref(), Some("The night the river rose"));
    }

    #[test]
    fn the_author_may_be_a_line_of_the_text() {
        let html = page("", "<p class=\"byline\">By Ana Souza</p>");

        let article = extracted(&html).unwrap();

        assert_eq!(article.author.as_deref(), Some("By Ana Souza"));
    }

    #[test]
    fn the_author_may_be_marked_with_itemprop() {
        let html = page("", "<span itemprop=\"author\">Ana Souza</span>");

        let article = extracted(&html).unwrap();

        assert_eq!(article.author.as_deref(), Some("Ana Souza"));
        assert!(!words_of(&article).contains("Ana Souza"));
    }

    #[test]
    fn the_cover_is_relative_to_the_base() {
        let cover = |written: &str| {
            let head = format!(
                "<base href=\"https://example.net/a/\">\
                 <meta property=\"og:image\" content=\"{written}\">"
            );
            with_head(&head).image_url.map(String::from)
        };

        assert_eq!(
            cover("b.png").as_deref(),
            Some("https://example.net/a/b.png")
        );
        assert_eq!(
            cover("http://user:secret@example.com/b.png").as_deref(),
            Some("http://example.com/b.png")
        );
        assert_eq!(cover("ftp://example.com/b.png"), None);
        let prefix = "https://example.net/a/".len();
        let exact = "b".repeat(MAX_ADDRESS - prefix);
        assert_eq!(cover(&exact).map(|cover| cover.len()), Some(MAX_ADDRESS));
        assert_eq!(cover(&format!("{exact}b")), None);
    }

    #[test]
    fn a_text_is_one_line_of_as_many_characters_as_its_limit() {
        assert_eq!(
            text(" a\n\t b\u{a0}c\u{0}d ", 10).as_deref(),
            Some("a b c d")
        );
        for nothing in ["", " \n", "\u{0}"] {
            assert_eq!(text(nothing, 10), None);
        }
        let exact = "é".repeat(MAX_SAID);
        assert_eq!(text(&exact, MAX_SAID), Some(exact.clone()));
        assert_eq!(text(&format!("{exact}e"), MAX_SAID), Some(exact));
    }

    #[test]
    fn the_title_that_is_compared_is_the_start_of_the_one_that_is_given() {
        let long = "é".repeat(MAX_COMPARED + 1);
        for (title, expected) in [
            (None, "-".to_owned()),
            (Some("The river"), "The river".to_owned()),
            (Some(&*long), "é".repeat(MAX_COMPARED)),
            (Some(&long[..2 * MAX_COMPARED]), "é".repeat(MAX_COMPARED)),
        ] {
            assert_eq!(compared(title), expected);
        }
    }

    // --- The bounds -----------------------------------------------------------

    /// `words` different words of eight characters.
    fn title_words(words: usize) -> Vec<String> {
        (1..=words)
            .map(|number| format!("word{number:04}"))
            .collect()
    }

    /// The title is given back whole, up to its own limit, but only its start
    /// is compared with the headings: one with the words that come after it
    /// stays in the article. The JSON-LD has its own title, which the library
    /// would compare whole.
    #[test]
    fn the_title_is_cut_only_to_be_compared() {
        let words = title_words(200);
        let title = words.join(" ");
        assert!(title.chars().count() > MAX_COMPARED);
        let json_ld = format!(
            "<script type=\"application/ld+json\">{{\"@context\": \"https://schema.org\", \
             \"@type\": \"Article\", \"headline\": \"{title}\"}}</script>"
        );

        for head in [format!("<title>{title}</title>"), json_ld] {
            // The first heading that repeats the title is left out, once.
            for (heading, left_out) in [
                (words[..10].join(" "), true),
                (words[180..].join(" "), false),
            ] {
                let html = page(&head, &format!("<h2>{heading}</h2>"));

                let article = extracted(&html).unwrap();

                assert_eq!(article.title.as_deref(), Some(&*title));
                assert_eq!(
                    !words_of(&article).contains(&heading),
                    left_out,
                    "{heading}"
                );
            }
        }
    }

    /// The title is the one of the `<title>` tag, and the description the one
    /// of the JSON-LD: `balance` drops a `<meta>` attribute of 16 KiB or more,
    /// as it does the images that a page writes into its addresses.
    #[test]
    fn the_title_and_the_description_have_a_limit_of_their_own() {
        for (limit, said) in [(MAX_TITLE, "title"), (MAX_DESCRIPTION, "description")] {
            let exact = "é".repeat(limit);
            for written in [exact.clone(), format!("{exact}e")] {
                let head = format!(
                    "<title>{}</title><script type=\"application/ld+json\">{{\"@context\": \"https://schema.org\", \"@type\": \
                     \"Article\", \"description\": \"{}\"}}</script>",
                    if said == "title" { &written } else { "" },
                    if said == "title" { "" } else { &written },
                );

                let article = with_head(&head);

                let kept = if said == "title" {
                    article.title
                } else {
                    article.description
                };
                // Not `assert_eq`, which would show the megabytes.
                assert!(kept.as_ref() == Some(&exact), "{said}");
            }
        }
    }

    /// Embedded images and scripts weigh megabytes and say nothing of the
    /// article: the limits are on what is left without them.
    #[test]
    fn a_short_article_among_megabytes_of_images_and_scripts_is_extracted() {
        let image = format!("<img src=\"data:image/png;base64,{}\">", "A".repeat(50_000));
        let script = format!("<script>var data = \"{}\";</script>", "x".repeat(100_000));
        let html = page(
            &script.repeat(15),
            &format!("{}{}", image.repeat(60), script.repeat(15)),
        );
        assert!(html.len() > 6_000_000, "{}", html.len());

        let article = extracted(&html).unwrap();

        assert!(words_of(&article).ends_with("until the morning."));
        assert!(article.html.len() < 100_000, "{}", article.html.len());
    }

    /// What `balance` keeps of an image whose address is shorter than 16 KiB
    /// counts against the limit: 600 images of 9 KB are 5 MB. They say nothing
    /// to a reader, since Markdown has no `data:` address; if `balance` ever
    /// drops them, this test is the one to change.
    #[test]
    fn many_small_images_inside_the_page_are_still_too_large() {
        let image = format!("<img src=\"data:image/png;base64,{}\">", "A".repeat(9_000));

        let error = extracted(&page("", &image.repeat(600))).unwrap_err();

        assert_eq!(
            error,
            ContentError::TooLarge {
                limit: MAX_HTML,
                announced: None
            }
        );
    }

    #[test]
    fn a_page_longer_than_the_most_that_is_read_is_refused() {
        let html = format!("<p>a</p><!--{}-->", " ".repeat(MAX_PAGE));

        let error = extracted(&html).unwrap_err();

        assert_eq!(
            error,
            ContentError::TooLarge {
                limit: MAX_PAGE,
                announced: None
            }
        );
    }

    /// `page` with `comment` as long as it takes for the whole to have `bytes`.
    fn page_of(bytes: usize) -> String {
        let html = page("", "");
        let comment = bytes - html.len() - "<!---->".len();
        format!("{html}<!--{}-->", " ".repeat(comment))
    }

    #[test]
    fn the_longest_page_is_thirty_two_mebibytes() {
        for (bytes, fits) in [(MAX_PAGE, true), (MAX_PAGE + 1, false)] {
            let html = page_of(bytes);
            assert_eq!(html.len(), bytes);

            let result = extracted(&html);

            let refused = ContentError::TooLarge {
                limit: MAX_PAGE,
                announced: None,
            };
            assert_eq!(result.as_ref().err() != Some(&refused), fits, "{bytes}");
        }
    }

    #[test]
    fn what_balance_leaves_is_at_most_four_mebibytes() {
        let filler = |bytes: usize| format!("{}{}", page("", ""), "x".repeat(bytes));
        let left = |html: &str| balance(html).len();
        let exact = MAX_HTML - left(&filler(0));
        assert_eq!(left(&filler(exact)), MAX_HTML);
        assert_eq!(left(&filler(exact + 1)), MAX_HTML + 1);

        let result = extracted(&filler(exact));
        let refused = extracted(&filler(exact + 1));

        assert!(result.is_ok(), "{result:?}");
        assert_eq!(
            refused.unwrap_err(),
            ContentError::TooLarge {
                limit: MAX_HTML,
                announced: None
            }
        );
    }

    /// The drawings, with their thousands of elements, are what `balance`
    /// drops, and with them go the elements that count.
    #[test]
    fn the_elements_that_count_are_those_that_balance_leaves() {
        let drawing = format!("<svg>{}</svg>", "<g></g>".repeat(MAX_ELEMENTS));

        let article = extracted(&page("", &drawing)).unwrap();

        assert!(words_of(&article).ends_with("until the morning."));
    }

    /// The `<title>` and the JSON-LD are read from the page as it came, up to
    /// [`MAX_HEAD`] bytes: the title of the first `<title>` of the page, and
    /// the JSON-LD of the scripts that say so.
    #[test]
    fn the_title_and_the_json_ld_are_read_up_to_a_limit() {
        let padded = |length: usize| {
            let json = "{\"@context\": \"https://schema.org\", \"@type\": \"Article\", \
                        \"headline\": \"The night the river rose\", \"description\": \"\"}";
            let padding = "a".repeat(length - json.len());
            json.replace(
                "\"description\": \"\"",
                &format!("\"description\": \"{padding}\""),
            )
        };
        let ld = |type_: &str, json: &str| format!("<script type=\"{type_}\">{json}</script>");
        let title = |written: &str| with_head(&ld("application/ld+json", written)).title;
        let title_tag = |written: &str| with_head(&format!("<title>{written}</title>")).title;
        let night = Some("The night the river rose".to_owned());

        assert_eq!(title(&padded(MAX_HEAD)), night);
        assert_eq!(title(&padded(MAX_HEAD + 1)), None);
        // What is written in the scripts that were read counts too.
        let small = ld("application/ld+json", "{}");
        let second = ld("application/ld+json", &padded(MAX_HEAD));
        assert_eq!(with_head(&format!("{small}{second}")).title, None);

        let long = "a".repeat(MAX_HEAD);
        assert_eq!(title_tag(&long), Some("a".repeat(MAX_TITLE)));
        assert_eq!(title_tag(&format!("{long}a")), None);
    }

    #[test]
    fn only_the_scripts_that_say_so_are_json_ld() {
        let json = "{\"@context\": \"https://schema.org\", \"@type\": \"Article\", \
                    \"headline\": \"The night the river rose\"}";
        for (type_, read) in [
            ("application/ld+json", true),
            (" Application/LD+JSON\n", true),
            ("application/json", false),
            ("text/javascript", false),
            ("", false),
        ] {
            let head = format!("<script type=\"{type_}\">{json}</script>");

            let article = with_head(&head);

            assert_eq!(article.title.is_some(), read, "{type_:?}");
        }
        let no_type = with_head(&format!("<script>{json}</script>"));
        assert_eq!(no_type.title, None);
    }

    /// A drawing in the page has a `<title>` of its own.
    #[test]
    fn the_first_title_of_the_page_is_the_title() {
        let html = page(
            "<title>The night the river rose</title>",
            "<svg><title>An icon</title><path d=\"M0 0\"/></svg><title>Another</title>",
        );

        let article = extracted(&html).unwrap();

        assert_eq!(article.title.as_deref(), Some("The night the river rose"));
    }

    /// A drawing may have several titles, and the page's comes after them.
    #[test]
    fn a_title_after_a_drawing_is_the_title_of_the_page() {
        let body = "<svg><title>One</title><title>Two</title></svg><title>The page</title>";

        let article = extracted(&page("", body)).unwrap();

        assert_eq!(article.title.as_deref(), Some("The page"));
    }

    /// A page where a tag is left open in each of many places, such as the
    /// comments under an article, nests as deep as it is long. `balance` cuts
    /// the depth, and the page still gives its article.
    #[test]
    fn a_page_that_nests_without_end_keeps_its_words() {
        let comments = "<div class=\"comment\"><p>Nice read, thanks.</p>".repeat(150);
        let page = format!("<article>{0}{0}</article>{comments}", paragraphs());

        let words = words_of(&extracted(&page).unwrap());

        for n in 1..=8 {
            assert!(words.contains(&format!("Paragraph {n} ")), "{n}: {words}");
        }
    }

    /// The number itself: the time of `dom_smoothie` is measured at it.
    #[test]
    fn a_page_is_read_to_a_hundred_levels() {
        let page = format!("{}a{}", "<div>".repeat(101), "</div>".repeat(101));

        assert_eq!(bounded(&page).unwrap().matches("<div>").count(), 100);
    }

    /// An `<object>` goes, and what it holds stays, as the conversion treats
    /// it. `dom_smoothie` would drop what is inside.
    #[test]
    fn an_object_is_taken_out_and_what_it_holds_stays() {
        let body =
            "<object data=\"/a.swf\"><object><p>Held by two objects, in the page.</p></object>\
                    </object><object data=\"/b.swf\"></object>";

        let article = extracted(&page("", body)).unwrap();

        assert!(article.html.contains("Held by two objects, in the page."));
        assert!(!article.html.contains("<object"), "{}", article.html);
    }

    /// With no `<title>`, the one of a drawing is not the page's: Readability
    /// takes the `<h1>` instead.
    #[test]
    fn the_title_of_a_drawing_is_not_the_title_of_the_page() {
        for drawing in [
            "<svg><title>The logo of the Daily Newspaper</title><path d=\"M0 0\"/></svg>",
            "<svg role=\"img\"><g><title>The logo of the Daily Newspaper</title></g></svg>",
        ] {
            let body = format!("{drawing}<h1>The night the river rose</h1>");

            let article = extracted(&page("", &body)).unwrap();

            assert_eq!(article.title.as_deref(), Some("The night the river rose"));
        }
        // A drawing that is closed in its tag does not hide the next title.
        let head = Head::of("<svg/><title>The night</title>");
        assert_eq!(head.title, "The night");
    }

    #[test]
    fn the_author_and_the_site_have_a_limit_of_their_own() {
        let exact = "é".repeat(MAX_SAID);
        for written in [exact.clone(), format!("{exact}e")] {
            let article = with_head(&format!(
                "<meta name=\"author\" content=\"{written}\">\
                 <meta property=\"og:site_name\" content=\"{written}\">"
            ));

            assert_eq!(article.author.as_ref(), Some(&exact));
            assert_eq!(article.site_name.as_ref(), Some(&exact));
        }
    }

    /// Set in the process that [`in_a_child`] starts.
    const CHILD: &str = "LECTERN_TEST_CHILD";

    /// Runs the test that calls it again in a process, which a crash of the
    /// whole app ends and the test sees. Gives `true` in that process, where
    /// the test goes on to do its work, and `false` after the parent has seen
    /// the child pass.
    fn in_a_child() -> Result<bool, Box<dyn Error>> {
        if std::env::var_os(CHILD).is_some() {
            return Ok(true);
        }
        let name = std::thread::current().name().map(str::to_owned);
        let output = Command::new(std::env::current_exe()?)
            .args(["--exact", &name.ok_or("a test with no name")?])
            .env(CHILD, "1")
            .output()?;
        let shown = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{shown} {:?}", output.status);
        assert!(shown.contains("1 passed"), "{shown}");
        Ok(false)
    }

    /// The pages that nest deepest: of each shape, one as deep as `balance`
    /// lets an element be, and, for the first three, one with tens of
    /// thousands of levels, which it cuts. Closed, and never closed.
    fn deepest_pages() -> Vec<String> {
        let article = paragraphs();
        let mut pages = Vec::new();
        // The shapes that overflow the stack in a blink come first, for a
        // page that is not bounded to end the test at once.
        for (shape, (open, close)) in [
            ("<span>", "</span>"),
            ("<div>", "</div>"),
            ("<b>", "</b>"),
            ("<blockquote>", "</blockquote>"),
            ("<ul><li>", "</li></ul>"),
            ("<table><tr><td>", "</td></tr></table>"),
            ("<section><div>", "</div></section>"),
            ("<a href=\"/a\"><i>", "</i></a>"),
            ("<p><div>", "</div></p>"),
        ]
        .into_iter()
        .enumerate()
        {
            let depths: &[usize] = if shape < 3 { &[49_000, 100] } else { &[100] };
            for &depth in depths {
                // Closed, and never closed.
                pages.push(format!(
                    "{}{article}{}",
                    open.repeat(depth),
                    close.repeat(depth)
                ));
                pages.push(format!("{}{article}", open.repeat(depth)));
            }
        }
        pages
    }

    /// A page of nested elements that overflowed the stack of the thread that
    /// reads it, and so aborted the app, when it came to 37,000 `<span>`. The
    /// test runs itself again in a process, which an overflow ends, with the
    /// thread of the size of tokio's blocking ones.
    #[test]
    fn the_deepest_pages_keep_the_stack() -> TestResult {
        if !in_a_child()? {
            return Ok(());
        }
        let thread = std::thread::Builder::new().stack_size(2 << 20).spawn(|| {
            for html in deepest_pages() {
                match extracted(&html) {
                    Ok(_) | Err(ContentError::NoArticle | ContentError::TooManyElements { .. }) => {
                    }
                    Err(error) => panic!("{error}"),
                }
            }
        });
        thread?.join().map_err(|_| "the thread panicked")?;
        Ok(())
    }

    // --- The JSON-LD ----------------------------------------------------------

    /// The JSON-LD of an article, with `fields` after its type.
    fn ld(fields: &str) -> String {
        format!(
            "<script type=\"application/ld+json\">{{\"@context\": \"https://schema.org\", \
             \"@type\": \"Article\", {fields}}}</script>"
        )
    }

    /// `gjson`, which `dom_smoothie` reads it with, skips four bytes after a
    /// `\u` and makes a `String` of what is not UTF-8: the app aborts. Each of
    /// these is refused before it gets there.
    #[test]
    fn a_json_ld_that_is_not_json_is_not_read() {
        for fields in [
            r#""headline": "abc\u123é""#,
            r#""description": "abc\u123é""#,
            r#""description": "\u123😀 and the rest""#,
            r#""headline": "\u12""#,
            r#""headline": "a" "description": "b""#,
            r#""headline": 01"#,
            r#""headline": 'a'"#,
        ] {
            let head = Head::of(&format!("<title>t</title>{}", ld(fields)));

            assert_eq!(head.json_ld, "", "{fields}");
        }
        // Not JSON, as a whole.
        for text in ["", "a", "{\"a\": 1} x", "[1, 2", "{\"a\": \"\u{0}\"}"] {
            let html = format!("<script type=\"application/ld+json\">{text}</script>");
            assert_eq!(Head::of(&html).json_ld, "", "{text:?}");
        }
    }

    #[test]
    fn json_that_is_valid_goes_on_with_no_less_than_it_says() {
        let valid = [
            r#""headline": "caf\u00e9 \ud83d\ude00 \u0000 \\u123 \" \/""#,
            r#""headline": "a", "headline": "b""#,
            r#""headline": "\ud800", "description": "\udc00x \ud800\u0041""#,
            r#""headline": "a", "price": 1e999999999, "n": -0, "big": 123456789012345678901234567890"#,
            r#""headline": "a", "x": {"y": [[[[1]]]]}"#,
        ];
        for fields in valid {
            let head = Head::of(&ld(fields));

            assert!(head.json_ld.contains("\"@type\": \"Article\""), "{fields}");
        }
    }

    /// The JSON-LD that the page writes a `<` in, as of a comment or a script
    /// in a headline, would be read by the HTML parser as a start of the one.
    #[test]
    fn a_less_than_sign_in_a_json_ld_is_written_in_another_way() {
        let head = Head::of(&ld(r#""headline": "a <!--<script> b <\/p> c""#));

        assert_eq!(head.json_ld.matches('<').count(), 2, "{}", head.json_ld);
        assert!(head
            .json_ld
            .contains("a \\u003c!--\\u003cscript> b \\u003c\\/p> c"));
    }

    /// An article has more than one JSON-LD at times (the site's, the page's, the
    /// breadcrumbs), but not thousands.
    #[test]
    fn only_some_scripts_of_json_ld_are_read() {
        let many = ld(r#""headline": "a""#).repeat(2_000);

        let head = Head::of(&many);

        assert_eq!(MAX_JSON_LD, 16);
        assert_eq!(head.json_ld.matches("<script").count(), 16);
    }

    /// What `gjson` is given are only the scripts that `serde_json` has read,
    /// and the whole of the page that it is given goes through them. The
    /// inputs that made it abort, and some valid ones that are as odd, are
    /// read here in a process that an abort ends.
    #[test]
    fn a_hostile_json_ld_does_not_abort_the_app() -> TestResult {
        if !in_a_child()? {
            return Ok(());
        }
        let deep = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
        let pages = [
            ld(r#""headline": "abc\u123é""#),
            ld(r#""description": "abc\u123é""#),
            ld(r#""description": "\u123😀 and the rest""#),
            ld(r#""headline": "\ud800 and \udc00""#),
            ld(r#""headline": "caf\u00e9 \ud83d\ude00 \u0000""#),
            ld(r#""headline": "a", "headline": "b""#),
            ld(r#""headline": "a", "x": 1e999999999, "y": 123456789012345678901234567890"#),
            ld(&format!(r#""headline": "a", "x": {deep}"#)),
            ld(r#""headline": "a", "author": [{"name": "\u12", "x": 1}]"#),
            "<script type=\"application/ld+json\">[{\"@type\": \"Article\", \"headline\": \"\\u123é\"}]</script>".to_owned(),
        ];
        for json_ld in pages {
            let article = extracted(&page(&json_ld, ""))?;

            assert!(words_of(&article).ends_with("until the morning."));
        }
        let article = extracted(&page(&ld(r#""headline": "caf\u00e9 \ud83d\ude00""#), ""))?;
        assert_eq!(article.title.as_deref(), Some("café 😀"));
        Ok(())
    }

    /// A headline with `<!--<script>` in it, and a comment after it: an HTML
    /// parser takes all of it for the script, and the article for its text.
    #[test]
    fn a_json_ld_with_an_html_comment_in_it_leaves_the_article() {
        let head = ld(r#""headline": "Why we wrote <!--<script> in 1996""#);

        let article = extracted(&page(&head, "<!-- / SEO --><p>It was a Tuesday.</p>")).unwrap();

        assert_eq!(
            article.title.as_deref(),
            Some("Why we wrote <!--<script> in 1996")
        );
        assert!(words_of(&article).contains("It was a Tuesday."));
        assert!(words_of(&article).ends_with("until the morning."));
    }

    // --- The attributes -------------------------------------------------------

    #[test]
    fn only_the_attributes_that_are_read_stay() {
        let body = "<p data-secret=\"a\" itemprop=\"b\" onclick=\"c\" class=\"keep\" \
                    id=\"here\" aria-modal=\"false\">The <a href=\"/x\" data-track=\"d\" name=\"n\">link</a>.</p>\
                    <img src=\"/a.png\" alt=\"The river\" data-hi-res=\"/b.png\" \
                    data-other=\"o\">\
                    <table summary=\"s\" data-t=\"1\"><tr><td colspan=\"2\" rowspan=\"2\" data-c=\"1\">\
                    cell, with a, few, commas, in it, and more, and more, and more, and more.\
                    </td></tr></table>";

        let article = extracted(&page("", body)).unwrap();

        assert!(article.html.contains("class=\"keep\""), "{}", article.html);
        assert!(article.html.contains("id=\"here\""));
        assert!(article.html.contains("href=\"/x\""));
        assert!(article.html.contains("name=\"n\""));
        assert!(article.html.contains("colspan=\"2\""));
        assert!(article.html.contains("rowspan=\"2\""));
        // What `dom_smoothie` reads in any element, and the conversion does
        // not.
        for read in ["itemprop=\"b\"", "aria-modal=\"false\""] {
            assert!(article.html.contains(read), "{read}");
        }
        // An image keeps them all: a page may write the address of a lazy one
        // in any.
        assert!(article.html.contains("data-hi-res"));
        for gone in ["data-secret", "onclick", "data-track", "data-c=", "data-t="] {
            assert!(!article.html.contains(gone), "{gone}");
        }
    }

    /// For each attribute of a `<figure>` that may be the address of its image,
    /// `dom_smoothie` looks through all that the figure holds: 97 of them, one
    /// in another, with 505 such attributes each, took 48 s. The first one is
    /// the only one that it uses.
    #[test]
    fn a_figure_keeps_one_attribute_that_may_be_its_image() {
        let others = (0..20).map(|n| format!(" x{n}=\"/{n}.JPG\""));
        let others = others.collect::<Vec<_>>().concat();
        let figure = |marks: &str| {
            let body = format!(
                "<figure{marks} data-secret=\"a\">\
                 <figcaption>The river</figcaption></figure>"
            );
            extracted(&page("", &body)).unwrap().html
        };

        let html = figure(&format!(" alt=\"/no.jpg\"{others} title=\"/t.png\""));
        assert!(html.contains("<img src=\"/0.JPG\""), "{html}");
        assert!(html.contains(" x0="), "{html}");
        for gone in [" x1=", " x19=", "title=", "alt=", "data-secret"] {
            assert!(!html.contains(gone), "{gone}: {html}");
        }
        // What names it and what hides it stay, whatever they say.
        let html = figure(&format!(
            "{others} class=\"a.jpg\" id=\"b.jpg\" title=\"T\""
        ));
        for kept in ["class=\"a.jpg\"", "id=\"b.jpg\"", "title=\"T\""] {
            assert!(html.contains(kept), "{kept}: {html}");
        }
        // `dom_smoothie` does not take the image from these two.
        let html = figure(&format!(
            " class=\"lazy\" src=\"/s.jpg\" srcset=\"/t.jpg 1x\"{others}"
        ));
        assert!(html.contains("<img src=\"/0.JPG\""), "{html}");
        let hidden = figure(&format!(
            "{others} style=\"display:none;background:url(/c.png)\""
        ));
        assert!(!hidden.contains("The river"), "{hidden}");
        let hidden = figure(&format!("{others} hidden=\"no.jpg\""));
        assert!(!hidden.contains("The river"), "{hidden}");
    }

    /// `dom_smoothie` takes a table with a `summary` for one of data, unless
    /// the page marks it with `datatable="0"`, which only it reads.
    #[test]
    fn a_table_that_says_it_is_not_data_is_not_kept_as_one() {
        let table = |marks: &str| {
            let row = "<tr><td><a href=\"/a\">one</a></td><td><a href=\"/b\">two</a></td></tr>";
            let body = format!("<table summary=\"s\"{marks}>{row}{row}</table>");
            extracted(&page("", &body)).unwrap().html
        };

        assert!(table("").contains("<table"));
        assert!(!table(" datatable=\"0\"").contains("<table"));
    }

    #[test]
    fn the_author_may_be_marked_with_rel() {
        let html = page("", "<a rel=\"author\" href=\"/ana\">Ana Souza</a>");

        let article = extracted(&html).unwrap();

        assert_eq!(article.author.as_deref(), Some("Ana Souza"));
    }

    /// `dom_smoothie` looks in a `<figure>` and a `<picture>`, as in an image,
    /// for the address of a lazy one in any attribute.
    #[test]
    fn a_lazy_figure_and_a_lazy_picture_get_their_image() {
        let figure = "<figure data-hi-res=\"/b.jpg\"><figcaption>The river</figcaption></figure>";
        let picture = "<picture data-hi-res=\"/b.jpg\"><source type=\"image/webp\"></picture>";

        let of_figure = extracted(&page("", figure)).unwrap().html;
        let of_picture = extracted(&page("", picture)).unwrap().html;

        assert!(of_figure.contains("<img src=\"/b.jpg\""), "{of_figure}");
        assert!(of_picture.contains(" src=\"/b.jpg\""), "{of_picture}");
    }

    /// What an attribute hides is not in the article: `dom_smoothie` reads it.
    #[test]
    fn what_the_attributes_hide_is_not_in_the_article() {
        let words = "Secret words, with commas, in a line long enough to be an article.";
        let article = |markup: &str| {
            let body = format!("<div{markup}><p>{words}</p></div>");
            words_of(&extracted(&page("", &body)).unwrap())
        };

        assert!(article("").contains("Secret words"));
        for hiding in [
            " hidden",
            " aria-hidden=\"true\"",
            " style=\"display:none\"",
            " role=\"navigation\"",
        ] {
            assert!(!article(hiding).contains("Secret words"), "{hiding}");
        }
    }

    /// The conversion reads these in elements that are not images, which keep
    /// all of theirs.
    #[test]
    fn the_attributes_of_the_media_and_the_lists_stay() {
        let body = "<video src=\"/v.mp4\" poster=\"/p.png\" width=\"640\" height=\"360\" \
                    title=\"T\" aria-label=\"L\"></video>\
                    <iframe src=\"https://www.youtube.com/embed/abc\" title=\"F\" \
                    aria-label=\"G\"></iframe>\
                    <iframe data-src=\"https://www.youtube.com/embed/def\"></iframe>\
                    <picture><source srcset=\"/a.webp 1x\" data-noscript=\"\" \
                    data-srcset=\"/a.webp 1x\"><img src=\"/a.png\"></picture>\
                    <ol start=\"3\"><li value=\"7\">One, two.</li></ol>\
                    <pre data-lang=\"rust\" data-language=\"rust\"><code>fn main() {}</code></pre>\
                    <p>So <script type=\"math/tex\">x^2</script> grows.</p>\
                    <p>a<wbr data-ends=\"b\">b</p>";

        let article = extracted(&page("", body)).unwrap();

        for read in [
            "src=\"/v.mp4\"",
            "poster=",
            "width=\"640\"",
            "height=\"360\"",
            "title=\"T\"",
            "aria-label=\"L\"",
            "<iframe src=",
            "title=\"F\"",
            "aria-label=\"G\"",
            " srcset=",
            "data-srcset=",
            "data-src=",
            "data-noscript",
            "start=\"3\"",
            "value=\"7\"",
            "data-lang=",
            "data-language=",
            "data-script=",
            "data-ends=",
        ] {
            assert!(article.html.contains(read), "{read}: {}", article.html);
        }
    }

    #[test]
    fn the_elements_of_a_page_are_its_start_tags() {
        assert_eq!(elements("<div><p>a</p><br><img></div>"), 4);
        // Raw text holds no element.
        assert_eq!(elements("<xmp><i><i></xmp><b></b>"), 2);
    }

    // --- The thread -----------------------------------------------------------

    /// If the work ran on the runtime's own thread, a page that takes seconds
    /// would stop every other task of it.
    #[tokio::test]
    async fn the_work_does_not_run_on_the_thread_of_the_runtime() {
        let (sender, receiver) = std::sync::mpsc::channel();

        let _ = on_a_thread(move || {
            let _ = sender.send(std::thread::current().id());
            Err(ContentError::NoArticle)
        })
        .await;

        let worker = receiver.recv().unwrap();
        assert_ne!(worker, std::thread::current().id());
    }

    /// The ways in which the real pages write a date, but for the three that
    /// no standard knows.
    #[test]
    fn a_date_is_read_as_pages_write_it() {
        for (written, instant) in [
            ("2024-05-10T08:30:00-03:00", "2024-05-10T11:30:00Z"),
            ("2024-05-10T08:30:00.123Z", "2024-05-10T08:30:00.123Z"),
            ("2024-05-10T08:30:00+0200", "2024-05-10T06:30:00Z"),
            (" 2024-05-10T08:30:00Z ", "2024-05-10T08:30:00Z"),
            ("2024-05-10 08:30:00", "2024-05-10T08:30:00Z"),
            ("2024-05-10", "2024-05-10T12:00:00Z"),
        ] {
            let expected: Timestamp = instant.parse().unwrap();
            assert_eq!(super::instant(written), Some(expected), "{written}");
        }
        for other in [
            "",
            "10/05/2024",
            "Fri May 10 2024 08:30:00 GMT+0000",
            "2024",
        ] {
            assert_eq!(super::instant(other), None, "{other}");
        }
    }
}
