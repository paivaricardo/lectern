// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Look Up: what Wiktionary and Wikipedia answer for a selected word, as the
//! popover needs it. Written by TAR-095; the types are TAR-088's, from the
//! proof in `plans/TAR-086.md`, section "What the entry and the summary keep".
//!
//! The types are typed values, with no sentence for the user: the screen owns
//! every word of the popover, "From Wiktionary" and "shortened" included. They
//! hold what the rule reads and the screen cuts (the first senses of a class,
//! with a "more" row, is the design's question). Anything of an answer that
//! the popover does not show is left out: the thumbnail, the revision, the
//! other fields. A reader of an answer ignores the keys it does not know.
//!
//! The text of Wiktionary and Wikipedia is under CC BY-SA 4.0 (question 6):
//! the tests write their own samples by hand, so that none of it enters this
//! repository.

use std::fmt;
use std::sync::OnceLock;
use std::time::Duration;

use jiff::Timestamp;
use url::Url;

use super::ReaderError;

/// The language of an article, of the two that have a route (TAR-086,
/// "Route to take, by language of the article"). Another language has no
/// dictionary: the popover says "No Definition Found".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    English,
    Portuguese,
}

/// Where an [`Entry`] came from: the route, which decides how it was read and
/// what the footer says (question 2). It is part of the cache key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// `en.wiktionary.org`, `rest_v1/page/definition/<word>`, key `en`.
    EnWiktionaryDefinition,
    /// `pt.wiktionary.org`, `rest_v1/page/html/<word>`, the `Português`
    /// section.
    PtWiktionaryHtml,
    /// The fallback for Portuguese: the English route's `pt` key, whose senses
    /// are glossed in English, which the popover must say ("Definitions in
    /// English").
    EnWiktionaryDefinitionPt,
}

/// A text of a dictionary with bold and italic and nothing else: what the
/// answer's `<b>` and `<i>` become, as a list of runs. **The type is the
/// promise**: whatever else the wiki sent (links, templates, scripts, styles,
/// attributes) is gone before a `Markup` exists, and the text of a run is plain
/// text, never markup, so the screen can show it with no further care.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Markup(Vec<Run>);

/// A piece of a [`Markup`] with one style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
}

impl Markup {
    /// The text `text`, with no style.
    pub fn plain(text: &str) -> Self {
        Self::from_runs(vec![Run {
            text: text.to_owned(),
            bold: false,
            italic: false,
        }])
    }

    /// The runs in order. A run with no text is left out, and two neighbours
    /// with the same style become one, so that equal texts are equal values.
    pub fn from_runs(runs: Vec<Run>) -> Self {
        let mut merged: Vec<Run> = Vec::with_capacity(runs.len());
        for run in runs.into_iter().filter(|run| !run.text.is_empty()) {
            match merged.last_mut() {
                Some(last) if (last.bold, last.italic) == (run.bold, run.italic) => {
                    last.text.push_str(&run.text);
                }
                _ => merged.push(run),
            }
        }
        Self(merged)
    }

    pub fn runs(&self) -> &[Run] {
        &self.0
    }

    /// The text with no style.
    pub fn text(&self) -> String {
        self.0.iter().map(|run| run.text.as_str()).collect()
    }

    /// The text as Pango markup, for a label: `&`, `<` and `>` escaped, and
    /// `<b>` and `<i>` where the runs have them. Nothing else is ever in it.
    pub fn to_pango(&self) -> String {
        let mut out = String::new();
        for run in &self.0 {
            if run.bold {
                out.push_str("<b>");
            }
            if run.italic {
                out.push_str("<i>");
            }
            for character in run.text.chars() {
                match character {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    other => out.push(other),
                }
            }
            if run.italic {
                out.push_str("</i>");
            }
            if run.bold {
                out.push_str("</b>");
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// An address on Wikipedia or Wiktionary, as the popover's footer links it:
/// `https`, a host of `wikipedia.org` or `wiktionary.org` (or one of their
/// languages), no user and no port. What the answer of a server says is a link
/// is not one until it is this; the interface opens it with the browser.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct WikiUrl(Url);

impl WikiUrl {
    /// The address, or `None` when it is not one of Wikimedia's.
    pub fn new(address: &str) -> Option<Self> {
        let url = Url::parse(address).ok()?;
        let host = url.host_str()?;
        let wikimedia = ["wikipedia.org", "wiktionary.org"].iter().any(|site| {
            host.strip_suffix(site)
                .is_some_and(|front| front.is_empty() || front.ends_with('.'))
        });
        let valid = url.scheme() == "https"
            && wikimedia
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none();
        valid.then_some(Self(url))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

// What the person looked up is in the address.
impl fmt::Debug for WikiUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WikiUrl").finish_non_exhaustive()
    }
}

/// How a word is said, from the page routes; the English route has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pronunciation {
    /// The IPA, with its slashes: `/ˈka.zɐ/`.
    pub ipa: String,
    /// "Brasil", "Portugal": the nearest `h3`; Brazil is preferred.
    pub region: Option<String>,
}

/// An example of a sense.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    pub text: Markup,
    pub translation: Option<Markup>,
}

/// One sense of a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sense {
    /// The citation of the sense is not in it.
    pub text: Markup,
    pub examples: Vec<Example>,
}

/// The senses under one head line and one list: `passar` has six under Verbo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// "pas.sar, transitivo direto"; `None` in English.
    pub head: Option<Markup>,
    /// All of them; the empty ones are skipped.
    pub senses: Vec<Sense>,
}

/// A class of word, with its senses: Noun, Verb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordClass {
    /// "Noun", "Substantivo": as the wiki wrote it, without the number.
    pub label: String,
    pub groups: Vec<Group>,
}

/// The dictionary's answer for one word and one language. What the cache adds
/// (when it stored it, the `ETag`) is [`Cached`], not here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The word as asked, after the trim.
    pub word: String,
    /// The title that came back, the page's own word; the cache points to it.
    pub title: String,
    pub language: Language,
    pub source: Source,
    /// `https://<lang>.wiktionary.org/wiki/<percent-encoded title>`: the
    /// footer's link, which the answer does not have.
    pub page_url: WikiUrl,
    pub pronunciation: Option<Pronunciation>,
    /// The etymology; `None` on the English route.
    pub origin: Option<Markup>,
    /// In the order of the page, only those in the language of the article.
    pub classes: Vec<WordClass>,
    /// Only on an entry whose first class has forms and nothing else
    /// (`walnuts`, `casas`): the entry of the word it is a form of, which one
    /// more request asked for ([`Parsed::lemma`] says the word). One hop, never
    /// two (TAR-086, "Inflected forms"): the entry inside has no `lemma` of its
    /// own.
    pub lemma: Option<Box<Entry>>,
}

/// What kind of page a [`Summary`] is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SummaryKind {
    Standard,
    /// The extract is one misleading line: the popover says that the word has
    /// several meanings and does not show it (question 4).
    Disambiguation,
    /// Any other `type` of the API's schema, as it came: not shown as an
    /// answer.
    Other(String),
}

/// Wikipedia's summary of one title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// The title returned, after the redirects.
    pub title: String,
    pub language: Language,
    pub kind: SummaryKind,
    pub description: Option<String>,
    /// Plain text; for a disambiguation it is not shown.
    pub extract: String,
    /// `content_urls.desktop.page`: the "Read on Wikipedia" link, checked: an
    /// answer whose address is not Wikimedia's is [`ReaderError::Lookup`].
    pub page_url: WikiUrl,
}

/// What the cache of lookups keeps beside a value: when it stored it, which
/// is the age the popover may show offline, and the `ETag` header, whole, for
/// the routes that send one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cached<T> {
    pub value: T,
    pub fetched_at: Timestamp,
    pub etag: Option<String>,
}

/// The three states of the popover's tabs once the answer is in
/// (`design/spec/reader.md`, "Look Up"). **The fourth, loading, is the
/// screen's**: the spinner shows after 200 ms of waiting, and the core never
/// answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupState<T> {
    Found(T),
    /// A `404`, a page with no entry in the article's language, or a language
    /// with no route.
    NotFound,
    /// No connection: a failure to resolve, connect, secure or finish in time.
    /// Words looked up before come from the cache, and are `Found`.
    Offline,
}

/// The client of the lookups: the one thing that talks to Wikimedia, held by
/// the core in `Inner::lookups` for as long as it lives. It sends **one
/// request at a time**, to Wiktionary and Wikipedia over `https` only, with
/// the `USER_AGENT` of the app and no cookie, and it keeps what a `Retry-After`
/// said: until that time has passed every request is
/// [`ReaderError::Busy`] without being sent (DEC-070). The word looked up goes
/// nowhere else and into no log.
///
/// What a test needs is [`set_servers`](Self::set_servers): it sends every
/// request to a fake server instead of Wikimedia's hosts, on a core that was
/// opened in the ordinary way (`Inner::lookups` is made by `Client::new()`, and
/// a test reaches it through the core). Written by TAR-095; the type is declared
/// here so that the core has its field, and it holds nothing yet but the
/// address of the servers.
#[derive(Default)]
pub struct Client {
    servers: OnceLock<Url>,
}

// The address of a fake server is nothing to hide, but nothing to show either.
impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}

impl Client {
    /// The client, with nothing sent yet. Builds nothing that can fail: the
    /// HTTP client is made by the first request.
    pub fn new() -> Self {
        Self::default()
    }

    /// For tests: from now on the requests go to `server`, a fake server's
    /// address, in place of `https://<language>.<site>.org`; how the language
    /// and the site are kept in the path is TAR-095's. **It is set once**: it
    /// answers whether this call did it, and a second call changes nothing. The
    /// word that is looked up never reaches a real server.
    pub fn set_servers(&self, server: &Url) -> bool {
        self.servers.set(server.clone()).is_ok()
    }

    /// How long a request is held back by an earlier `Retry-After`, when one
    /// said to wait and the time has not passed. Written by TAR-095.
    pub fn wait_left(&self) -> Option<Duration> {
        let _ = &self.servers;
        None
    }
}

/// What [`parse_entry`] found: the entry, and the word of the base form when
/// the answer is an inflected form of another word (`walnuts`, `casas`), which
/// the caller asks for in a second request (one hop, never two) and puts in
/// [`Entry::lemma`], which holds the entry already fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub entry: Entry,
    /// The word of the base form, as the page names it; `None` when the entry
    /// is not a form of another word.
    pub lemma: Option<String>,
}

/// Reads the answer of a dictionary route, `body`, for `word` asked in
/// `source`: `None` when it has no entry in the language of the article. Does
/// not fetch anything. Written by TAR-095.
pub fn parse_entry(source: Source, word: &str, body: &[u8]) -> Result<Option<Parsed>, ReaderError> {
    let _ = (source, word, body);
    Err(ReaderError::NotBuilt)
}

/// Reads the answer of Wikipedia's `rest_v1/page/summary`. Does not fetch
/// anything. Written by TAR-095.
pub fn parse_summary(language: Language, body: &[u8]) -> Result<Summary, ReaderError> {
    let _ = (language, body);
    Err(ReaderError::NotBuilt)
}
