// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The text of one item: where it comes from, the road from the HTML to the
//! `content` row, and what is written when it cannot be had.
//!
//! **Where from.** An item that lives on Instapaper, has its bookmark, and
//! has the account with the switch on, from the parse; any other, from the
//! page itself. Instapaper's text comes first: the progress the other apps
//! record is a percentage of that text, so it matches only if this is the one
//! read. When the parse has none (its 400, a body that is blank, or one that
//! has nothing left once cleaned) and the item has a URL, the extraction
//! tries before the item is marked; and so does it when the body of the
//! parse cannot be turned into Markdown. After [`PARSE_FAILURES`] failed tries
//! (the library keeps one count, of the page and of the parse alike), the
//! extraction comes first, which takes seven seconds at worst, and the parse
//! is asked only if it fails, in the same try: a parse that comes back every
//! cycle with a failure for one article is not asked first, and one that was
//! never at fault, or that is back, is not left alone for ever.
//!
//! **Marked only after asking, or after seven tries of a parse that fails.**
//! An item that has a bookmark is marked unavailable after the parse answered
//! that it has no text, or that the text is not one. While the parse is not
//! at hand (the switch is off, the account is another, or the parse was left
//! alone for a reason of the account), or does not answer (it ran out of
//! time, or its answer broke), a failure of the page that would give it up
//! only postpones it by a day, for as long as it takes: Instapaper may have
//! the text of a page that is gone. If Instapaper answered that the parse
//! failed with the item (a 5xx, or an answer that cannot be read), it does so
//! until the seventh failed try, and from then on the item is marked: a page
//! that is gone for good and a parse that always gives a 500 would be asked
//! every day, for ever.
//!
//! The count is the item's, and holds every failure of its text, the page's
//! and the parse's alike, and the days with the switch off too. So after a
//! week of them the first answer that fails marks the item, which is why a
//! silence never does. The mark is undone by opening the item.
//!
//! **The parse is looked at again before each call.** The page takes its
//! time, and the parse that comes after it is asked at the end of that: the
//! switch may be off by then, the account another, the item changed or given
//! a text, and an item that was refused (a 401, a 402) or limited (a 429) has
//! left the parse alone for the cycle. So it is checked as for the first call
//! ([`Prefetcher::may_ask`]), the library first, and the flags and the pause
//! last, with nothing awaited between them and the call.
//!
//! **What is written.** Never before the work is done, and always in one
//! transaction that asks again whether the item is as it was when the work
//! began ([`Check`]): the same `url` and `remote_id`, no text yet, and, for
//! Instapaper's text, the same account with the switch on. What a failure
//! records, a wait or a mark, takes only the id in the library, so it is
//! this check that keeps a failure of the old address from being charged to
//! the new home. A text of Instapaper is also what is stored when the user
//! opened the item meanwhile: it is not written over, which keeps a paywalled
//! preview from replacing a text.
//!
//! **What the page says of itself.** An item that lives only in Lectern comes
//! with an address and, if it was shared or imported, no title and no author:
//! the page that gives its text gives them too ([`Titles`]), and they are
//! written in the same transaction as the text, **only where the item has
//! none**: what the user typed, or what the save found, is never replaced. An
//! item on Instapaper has what its bookmark has, and is not touched.

use std::fmt;
use std::sync::Arc;

use jiff::Timestamp;
use rusqlite::Connection;
use tokio::sync::OwnedSemaphorePermit;
use url::Url;

use super::policy::{answered, PARSE_FAILURES};
use super::{Flags, Parse, ParseStop, Prefetcher};
use crate::content::extract::{extract, Article};
use crate::content::markdown::from_html;
use crate::content::metrics::measure;
use crate::content::ContentError;
use crate::instapaper::types::{ArticleContent, BookmarkId, ParseRequest, UserId};
use crate::instapaper::{ApiError, BookmarksApi};
use crate::library::content::{self, Text};
use crate::library::items::Details;
use crate::library::settings::INSTAPAPER_SYNC;
use crate::library::types::{Content, ContentSource, Item, ItemId, Residence, TextDirection};
use crate::library::{items, LibraryError};
use crate::sync::account::connected;

/// An item whose text is to be fetched, as the library listed it.
#[derive(Debug, Clone)]
pub(super) struct Target {
    pub(super) id: ItemId,
    pub(super) residence: Residence,
    pub(super) remote_id: Option<BookmarkId>,
    pub(super) url: Option<String>,
    /// How many tries failed.
    pub(super) attempts: u32,
    /// Whether the text it has gives way to the new one.
    pub(super) replace: bool,
}

impl From<&content::Unfetched> for Target {
    fn from(item: &content::Unfetched) -> Self {
        Self {
            id: item.id,
            residence: item.residence,
            remote_id: item.remote_id,
            url: item.url.clone(),
            attempts: item.attempts,
            replace: false,
        }
    }
}

/// Where the text of an item comes from, now.
pub(super) enum Route<'a, A> {
    /// Instapaper's parse of the bookmark, and then the page, if the parse
    /// has no text.
    Parse(&'a Parse<A>, BookmarkId),
    /// The page at this address, and then the parse of the bookmark, if there
    /// is one at hand and the page fails.
    Page(&'a str, Option<(&'a Parse<A>, BookmarkId)>),
}

impl<A> Route<'_, A> {
    /// The account whose parse is asked, if one is.
    pub(super) fn account(&self) -> Option<UserId> {
        match self {
            Self::Parse(parse, _) | Self::Page(_, Some((parse, _))) => Some(parse.account),
            Self::Page(_, None) => None,
        }
    }

    /// The same, without the parse, if the page alone can give a text.
    pub(super) fn without_parse(&self) -> Option<Self> {
        match self {
            Self::Parse(..) => None,
            Self::Page(url, _) => Some(Self::Page(url, None)),
        }
    }
}

impl Target {
    /// Where the text comes from, or `None` when it cannot be had now: a
    /// private bookmark, which has no page, with the switch off.
    pub(super) fn route<'a, A>(&'a self, parse: Option<&'a Parse<A>>) -> Option<Route<'a, A>> {
        let url = self.url.as_deref();
        match (parse, self.residence, self.remote_id) {
            (Some(parse), Residence::Instapaper, Some(remote)) => match url {
                // It failed enough times: the page, and the parse if the
                // page fails.
                Some(url) if self.attempts >= PARSE_FAILURES => {
                    Some(Route::Page(url, Some((parse, remote))))
                }
                _ => Some(Route::Parse(parse, remote)),
            },
            _ => url.map(|url| Route::Page(url, None)),
        }
    }

    /// Whether the item has a bookmark, which only the parse can say has no
    /// text.
    pub(super) fn has_bookmark(&self) -> bool {
        self.residence == Residence::Instapaper && self.remote_id.is_some()
    }
}

/// Why a text could not be had.
#[derive(Debug)]
pub(super) enum Failure {
    /// The parse, and nothing else was tried: only its failures that are not
    /// a 400.
    Api(ApiError),
    /// The page, or the conversion of the parse.
    Content {
        error: ContentError,
        /// Where they were.
        source: ContentSource,
        /// The parse answered that it has no text, or one that is not: the
        /// bookmark has been asked.
        asked: bool,
        /// The parse was asked after the page failed, and failed itself.
        parse: Option<ApiError>,
    },
}

/// The title and the author that a page gave itself.
#[derive(Clone, Default)]
pub(super) struct Titles {
    pub(super) title: Option<String>,
    pub(super) author: Option<String>,
}

// What the page said of itself is the user's reading: not in a log.
impl fmt::Debug for Titles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Titles").finish_non_exhaustive()
    }
}

impl Titles {
    /// What the extraction found, with nothing that is blank.
    fn of(article: &Article) -> Self {
        let said = |text: &Option<String>| {
            text.as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        Self {
            title: said(&article.title),
            author: said(&article.author),
        }
    }

    /// The details to write for `item`: only what the page has and the item
    /// has not, and only for an item that lives in Lectern alone.
    fn missing_in(self, item: &Item) -> Option<Details> {
        if item.residence != Residence::Local {
            return None;
        }
        let details = Details {
            title: self.title.filter(|_| item.title.is_none()),
            author: self.author.filter(|_| item.author.is_none()),
            ..Details::default()
        };
        (details != Details::default()).then_some(details)
    }
}

/// What the work for a text came to, when it did not fail.
#[derive(Debug)]
pub(super) enum Obtained {
    Text(Content, Titles),
    /// There is no text to be had, and `source` is who said so last.
    NoText(ContentSource),
}

/// What the parse says of the article, besides its HTML.
struct Said {
    source: ContentSource,
    words: Option<u64>,
    paywalled: bool,
    direction: Option<TextDirection>,
}

impl Prefetcher {
    /// Gets the text for `target` by `route`.
    pub(super) async fn obtain<A: BookmarksApi>(
        &self,
        target: &Target,
        route: Route<'_, A>,
        flags: &Flags,
    ) -> Result<Obtained, Failure> {
        let (url, then, asked) = match route {
            Route::Parse(parse, remote) => {
                match self.parsed(parse, remote, target, flags).await {
                    Ok(Some(content)) => return Ok(Obtained::Text(content, Titles::default())),
                    Ok(None) => {}
                    // A body that is not worth converting is no reason not to
                    // try the page, if there is one.
                    Err(Failure::Content { .. }) if target.url.is_some() => {}
                    Err(failure) => return Err(failure),
                }
                match target.url.as_deref() {
                    Some(url) => (url, None, true),
                    None => return Ok(Obtained::NoText(ContentSource::Instapaper)),
                }
            }
            Route::Page(url, then) => (url, then, false),
        };
        let error = match self.page(url).await {
            Ok((content, titles)) => return Ok(Obtained::Text(content, titles)),
            Err(error) => error,
        };
        let failed = |asked, parse| Failure::Content {
            error,
            source: ContentSource::Local,
            asked,
            parse,
        };
        // The page failed, and the parse was not asked yet: now it is, if it
        // may be. The page took its time, and the account, the switch, and
        // what other items were told have to be looked at again.
        let Some((parse, remote)) = then else {
            return Err(failed(asked, None));
        };
        if !self.may_ask(target, parse.account, flags).await {
            return Err(failed(asked, None));
        }
        match self.parsed(parse, remote, target, flags).await {
            Ok(Some(content)) => Ok(Obtained::Text(content, Titles::default())),
            Ok(None) | Err(Failure::Content { .. }) => Err(failed(true, None)),
            Err(Failure::Api(trouble)) => Err(failed(false, Some(trouble))),
        }
    }

    /// Whether the parse of `target` may be asked now, which is the check
    /// that goes with every call of the parse: the item is as it was and has
    /// no text, the account is still connected with the switch on, and the
    /// parse was not left alone, by an item that was refused or by a 429,
    /// since the last look. The library is read first and the flags and the
    /// pause last, with nothing awaited between them and the call, so that
    /// what is told in between is not missed.
    pub(super) async fn may_ask(&self, target: &Target, account: UserId, flags: &Flags) -> bool {
        match self.write(target, Some(account), Act::Look).await {
            Ok(Check::Go) => !self.held(account, flags),
            Ok(Check::AccountOff) => {
                flags.stop_parse(ParseStop::AccountChanged);
                false
            }
            // The item changed, or got its text, or is gone; or the library
            // failed, which the write that comes next says.
            Ok(Check::Gone | Check::Changed | Check::Had) | Err(_) => false,
        }
    }

    /// Whether the parse is left alone for `account`: by the cycle, which
    /// said so for the reason that stopped it, or by a 429, which Instapaper
    /// asked to wait for and which holds in the cycles that come.
    pub(super) fn held(&self, account: UserId, flags: &Flags) -> bool {
        if flags.parse_stop().is_some() {
            return true;
        }
        match self.session.paused(account, self.now()) {
            Some(until) => {
                flags.stop_parse(ParseStop::RateLimited { until });
                true
            }
            None => false,
        }
    }

    /// The text Instapaper parsed, or `None` when it has none.
    async fn parsed<A: BookmarksApi>(
        &self,
        parse: &Parse<A>,
        remote: BookmarkId,
        target: &Target,
        flags: &Flags,
    ) -> Result<Option<Content>, Failure> {
        let result = parse
            .api
            .parse_bookmark(remote, &ParseRequest::default())
            .await;
        // Told here, before anything else is awaited, so that the order of
        // the answers and the silences is the order they came in.
        if result.as_ref().err().is_none_or(answered) {
            flags.heard();
        }
        let parsed = match result {
            Ok(parsed) => parsed,
            Err(ApiError::ContentUnavailable) => return Ok(None),
            Err(error) => return Err(Failure::Api(error)),
        };
        let ArticleContent {
            body,
            words,
            paywalled,
            direction,
            ..
        } = parsed.content;
        let Some(body) = body.filter(|body| !body.trim().is_empty()) else {
            return Ok(None);
        };
        let said = Said {
            source: ContentSource::Instapaper,
            words,
            paywalled,
            direction: direction.as_deref().and_then(text_direction),
        };
        let base = target.url.as_deref().and_then(|url| Url::parse(url).ok());
        let failed = |error| Failure::Content {
            error,
            source: ContentSource::Instapaper,
            asked: true,
            parse: None,
        };
        let permit = Arc::clone(&self.heavy)
            .acquire_owned()
            .await
            .map_err(|error| failed(closed(error)))?;
        match self.convert(body, base, said, permit).await {
            Ok(content) => Ok(Some(content)),
            // Nothing is left to read once it is cleaned.
            Err(ContentError::Empty) => Ok(None),
            Err(error) => Err(failed(error)),
        }
    }

    /// The article of the page at `url`.
    ///
    /// The download takes no turn: it waits for the network, and a thousand
    /// sites are a thousand different hosts. The extraction and the
    /// conversion do, see [`Prefetcher`]. The turn of the extraction is the
    /// future's, as `extract` cannot be stopped nor take a turn into its
    /// thread: dropped during it, the future gives the turn back before the
    /// extraction ends.
    pub(super) async fn page(&self, url: &str) -> Result<(Content, Titles), ContentError> {
        let page = self.fetcher.fetch(url).await?;
        let permit = Arc::clone(&self.heavy)
            .acquire_owned()
            .await
            .map_err(closed)?;
        let article = extract(page).await?;
        let titles = Titles::of(&article);
        let said = Said {
            source: ContentSource::Local,
            words: None,
            paywalled: false,
            direction: None,
        };
        let content = self
            .convert(article.html, Some(article.base), said, permit)
            .await?;
        Ok((content, titles))
    }

    /// The HTML as a text of the library, on a thread for blocking work. The
    /// turn of `permit` goes with the work, and is given back when it ends: a
    /// future that is dropped cannot stop the thread, and the turn is not
    /// free while it runs.
    async fn convert(
        &self,
        html: String,
        base: Option<Url>,
        said: Said,
        permit: OwnedSemaphorePermit,
    ) -> Result<Content, ContentError> {
        let fetched_at = self.now();
        let work = tokio::task::spawn_blocking(move || {
            let _turn = permit;
            let markdown = from_html(&html, base.as_ref())?;
            let metrics = measure(&markdown.text);
            Ok(Content {
                markdown: markdown.text,
                plain_text: metrics.plain_text,
                // Instapaper's count is the one its apps show.
                words: said
                    .words
                    .and_then(|words| u32::try_from(words).ok())
                    .or(Some(metrics.words)),
                paywalled: said.paywalled,
                direction: said.direction.or(metrics.direction),
                language: metrics.language.map(str::to_owned),
                images: markdown.images,
                source: said.source,
                fetched_at,
            })
        });
        work.await.unwrap_or(Err(ContentError::Conversion))
    }
}

/// The error of a semaphore that is closed, which this one never is.
fn closed(_: tokio::sync::AcquireError) -> ContentError {
    ContentError::Conversion
}

/// The direction Instapaper names: `"ltr"` or `"rtl"`.
fn text_direction(direction: &str) -> Option<TextDirection> {
    match direction.trim().to_ascii_lowercase().as_str() {
        "ltr" => Some(TextDirection::LeftToRight),
        "rtl" => Some(TextDirection::RightToLeft),
        _ => None,
    }
}

/// What the library has to say before something is written for a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Check {
    /// The item is as it was: write.
    Go,
    /// The item is gone.
    Gone,
    /// The item has another address or another bookmark: the work was for the
    /// old one, and the next cycle begins again for the new.
    Changed,
    /// The item has a text.
    Had,
    /// The account of the Instapaper text is not the one connected with the
    /// switch on.
    AccountOff,
}

/// What to write for a text, if the [`Check`] says go.
pub(super) enum Act {
    /// Nothing: only the check.
    Look,
    /// The text, and what the page called itself, which an item of Lectern
    /// that has no title or no author takes.
    Store(Content, Titles),
    Mark(ContentSource, Timestamp),
    Postpone(Timestamp),
}

/// Whether `target` is as it was, and what it asks. `account` is that of the
/// parse that the work needs, if it needs one.
pub(super) fn check(
    connection: &Connection,
    target: &Target,
    account: Option<UserId>,
) -> Result<Check, LibraryError> {
    let item = match items::get(connection, target.id) {
        Ok(item) => item,
        Err(LibraryError::NotFound) => return Ok(Check::Gone),
        Err(error) => return Err(error),
    };
    if item.url != target.url || item.remote_id != target.remote_id {
        return Ok(Check::Changed);
    }
    if let Some(account) = account {
        if connected(connection)? != Some(account) || !INSTAPAPER_SYNC.read(connection)? {
            return Ok(Check::AccountOff);
        }
    }
    if target.replace {
        return Ok(Check::Go);
    }
    Ok(match content::get(connection, target.id)? {
        Text::Ready(_) => Check::Had,
        Text::NotFetched | Text::Unavailable => Check::Go,
    })
}

impl Prefetcher {
    /// Checks `target`, and writes `act` in the same transaction if it says
    /// go. The account counts only for a text of Instapaper's.
    pub(super) async fn write(
        &self,
        target: &Target,
        account: Option<UserId>,
        act: Act,
    ) -> Result<Check, LibraryError> {
        let target = target.clone();
        self.library
            .call(move |connection| {
                let transaction = connection.transaction()?;
                let checked = check(&transaction, &target, account)?;
                if checked == Check::Go {
                    match act {
                        Act::Look => {}
                        Act::Store(content, titles) => {
                            content::store(&transaction, target.id, &content)?;
                            let item = items::get(&transaction, target.id)?;
                            if let Some(details) = titles.missing_in(&item) {
                                items::set_details(&transaction, target.id, &details)?;
                            }
                        }
                        Act::Mark(source, at) => {
                            content::mark_unavailable(&transaction, target.id, source, at)?;
                        }
                        Act::Postpone(not_before) => {
                            content::postpone(&transaction, target.id, not_before)?;
                        }
                    }
                }
                transaction.commit()?;
                Ok(checked)
            })
            .await
    }
}
