// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a failure means for the item that had it, and how long to wait before
//! the next try. Pure functions, so that every rule has a test of its own.
//!
//! The downloads say what to do after each error in their docs
//! ([`Fetcher::fetch`](crate::content::fetch::Fetcher::fetch),
//! [`ImageCache::download`](crate::content::images::ImageCache::download),
//! [`extract`](crate::content::extract::extract)); this is where those lists
//! become code, for the texts and the images alike.
//!
//! - **Never** again: the address is not a web one, the answer is too large
//!   or the page has too many elements, a 404 or a 410.
//! - **A few times, on different days**, and then never: a page that is not
//!   HTML, a file that is not an image, a page with no article or with
//!   nothing in it, any other 4xx. The wait between the tries is a day, so
//!   that three tries are on three days, and the third gives up. A hotel's
//!   Wi-Fi answers every address alike, and one bad hour must not give up
//!   every image: an item's images, which count their failures together with
//!   those that pass, are given up at the seventh ([`IMAGE_TRIES`]), after
//!   waits that add up to a week or so.
//! - **Again**, waiting longer after each try: the request failed, or the
//!   status is a 5xx, a 408, a 425 or a 429. A site that is gone for ever
//!   looks like one that is down.
//!
//! The library keeps one count of failed tries for the text of an item and
//! one for its images, whatever failed. So a try that failed for a reason that
//! passes counts as one of the "few", and an article may be given up a try or
//! two sooner than three days. Giving up marks the text unavailable, which the
//! user undoes by opening the item, so it was not worth another column.

use jiff::SignedDuration;

use super::ParseStop;
use crate::content::ContentError;
use crate::instapaper::ApiError;
use crate::library::content::LONGEST_WAIT;
use crate::net::RequestFailure;

/// How many failed tries, on different days, it takes to give up what may be
/// of the moment.
pub(super) const DOUBTFUL_TRIES: u32 = 3;

/// How many failed tries it takes to give up the images of an item, for a
/// reason that may be of the moment. More than the text's: a login page of a
/// hotel or two bad hours must not give up an image for good, and the count
/// is the item's, whatever failed, so the passing failures use some of it.
pub(super) const IMAGE_TRIES: u32 = 7;

/// How many failed tries it takes to mark the text of an item that has a
/// bookmark and whose page says that it is gone, when Instapaper answered that
/// the parse failed with it (a 5xx, or an answer that cannot be read), and
/// never said that it has no text. The same as the images', and for the same
/// reason: a 404 with a parse that always gives a 500 is not a text that may
/// come, and asking both every day, for ever, is not worth a text that may
/// not exist.
///
/// The count is the item's, of every failure of its text, the page's or the
/// parse's, the days with the switch off too. So the seventh may come at the
/// first answer that fails after them, and a count past it marks at the next.
/// A silence of the parse (it ran out of time, or its answer broke) is no such
/// answer, and never marks. The mark is not for ever: opening the item asks
/// again.
pub(super) const UNANSWERED_TRIES: u32 = 7;

/// How many failed tries (of the page or of the parse, whichever the item
/// counts) it takes for the page to come first, for an item that has a URL.
pub(super) const PARSE_FAILURES: u32 = 3;

/// How many requests of the parse in a row get no answer (they run out of
/// time, or the answer breaks), with none from Instapaper in between, before
/// it is taken for what is silent, and no article for what is slow.
pub(super) const SILENCES: u32 = 3;

/// The wait after the first failure that may pass; it doubles with each one,
/// up to [`LONGEST_WAIT`].
const FIRST_WAIT: SignedDuration = SignedDuration::from_hours(1);

/// How long to leave Instapaper alone after a 429 that says no time.
const DEFAULT_PAUSE: SignedDuration = SignedDuration::from_mins(1);

/// What a failed download says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Never,
    Doubtful,
    Again,
}

/// What to do with the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Decision {
    /// What cannot be had: mark the text unavailable, skip the image.
    GiveUp,
    /// Try again, not before this long.
    Retry(SignedDuration),
}

/// What an error of a page or an image says about the next try.
pub(super) fn kind(error: &ContentError) -> Kind {
    match error {
        ContentError::NotWebAddress
        | ContentError::TooLarge { .. }
        | ContentError::TooManyPixels { .. }
        | ContentError::TooManyElements { .. }
        | ContentError::Status(404 | 410) => Kind::Never,
        ContentError::NotHtml(_)
        | ContentError::NotImage(_)
        | ContentError::Empty
        | ContentError::NoArticle
        | ContentError::Conversion => Kind::Doubtful,
        ContentError::Status(status)
            if (400..500).contains(status) && !matches!(status, 408 | 425 | 429) =>
        {
            Kind::Doubtful
        }
        ContentError::Status(_)
        | ContentError::Request(_)
        | ContentError::Setup
        | ContentError::Io(_) => Kind::Again,
    }
}

/// Whether the host of an image did not answer, so that asking it for another
/// would take as long: it ran out of time, or no connection was made, or its
/// name did not resolve.
pub(super) fn does_not_answer(error: &ContentError) -> bool {
    matches!(
        error,
        ContentError::Request(
            RequestFailure::Timeout | RequestFailure::Connect(_) | RequestFailure::Dns
        )
    )
}

/// What to do after a failure of a text of `kind` that is the item's
/// `attempts + 1`th.
pub(super) fn decide(kind: Kind, attempts: u32) -> Decision {
    decide_in(kind, attempts, DOUBTFUL_TRIES)
}

/// The same for an image: it takes more tries to give one up.
pub(super) fn decide_image(kind: Kind, attempts: u32) -> Decision {
    decide_in(kind, attempts, IMAGE_TRIES)
}

/// What to do with a text that the page says cannot be had, when the item has
/// a bookmark that Instapaper did not say has no text. If the parse was not
/// asked (the switch is off, the account is another, or the parse was left
/// alone for a reason of the account), or did not answer, Instapaper may still
/// have the text, and the item waits a day, for as long as it takes. If
/// Instapaper answered that the parse failed with this item (`failed`), it
/// waits a day until it has failed [`UNANSWERED_TRIES`] times (of any kind:
/// see there), and from then on it is marked.
pub(super) fn decide_unanswered(attempts: u32, failed: bool) -> Decision {
    if failed {
        decide_in(Kind::Doubtful, attempts, UNANSWERED_TRIES)
    } else {
        Decision::Retry(LONGEST_WAIT)
    }
}

fn decide_in(kind: Kind, attempts: u32, tries: u32) -> Decision {
    match kind {
        Kind::Never => Decision::GiveUp,
        Kind::Doubtful if attempts.saturating_add(1) >= tries => Decision::GiveUp,
        Kind::Doubtful => Decision::Retry(LONGEST_WAIT),
        Kind::Again => Decision::Retry(backoff(attempts)),
    }
}

/// The wait after the `attempts + 1`th failure that may pass: an hour, and
/// twice as long each time, to a day.
pub(super) fn backoff(attempts: u32) -> SignedDuration {
    cap(FIRST_WAIT.saturating_mul(1 << attempts.min(5)))
}

/// `wait`, but never more than [`LONGEST_WAIT`]: the library takes a later
/// time for one that a clock far ahead wrote.
pub(super) fn cap(wait: SignedDuration) -> SignedDuration {
    wait.min(LONGEST_WAIT)
}

/// What the answer of Instapaper to a parse says, when it is not a text and
/// not the "no text" of a 400.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    /// Nothing the parse can do now, whatever the item: leave Instapaper
    /// alone until the next cycle, and charge nobody.
    Stop(ParseStop),
    /// A 429: leave Instapaper alone this long, and charge nobody.
    Pause(SignedDuration),
    /// The server failed with this item, or its answer cannot be read. It is
    /// the item's failure to count, and may be its own: a 500 that comes back
    /// for the same article, every cycle. `Some` when the server said when
    /// to come back.
    Count(Option<SignedDuration>),
    /// The request ran out of time, or its answer broke: no answer. It may
    /// be the article that is too slow, and then it is the item's to count;
    /// or Instapaper that is silent for every article, and then no item is to
    /// blame. What comes with it tells which: [`SILENCES`] in a row, with no
    /// answer in between, are Instapaper's (`Flags::silent`).
    Silence,
}

/// What an error of the parse says.
pub(super) fn answer(error: &ApiError) -> Answer {
    match error {
        ApiError::Unauthorized => Answer::Stop(ParseStop::Unauthorized),
        ApiError::QuotaExhausted => Answer::Stop(ParseStop::QuotaExhausted),
        // That the name does not resolve, or no connection is made, or the
        // handshake fails, is for every article alike.
        ApiError::Network(
            RequestFailure::Dns
            | RequestFailure::Connect(_)
            | RequestFailure::Tls
            | RequestFailure::Redirects
            | RequestFailure::Other,
        ) => Answer::Stop(ParseStop::Unreachable),
        ApiError::RateLimited { retry_after } => {
            Answer::Pause(asked(*retry_after).unwrap_or(DEFAULT_PAUSE))
        }
        ApiError::Server { retry_after, .. } => Answer::Count(asked(*retry_after)),
        // A request that ran out of time, or whose answer broke, may be the
        // fault of this article alone (the parse takes long for a large one),
        // and the page comes first after a few. Or it is Instapaper that does
        // not answer, which the cycle tells by the ones that follow.
        ApiError::Network(RequestFailure::Timeout | RequestFailure::Body) => Answer::Silence,
        ApiError::InvalidResponse | ApiError::UnexpectedStatus { .. } => Answer::Count(None),
        // The rest is a refusal that no other article would escape: the
        // application is not allowed, an endpoint is gone, or the client
        // refused its own request.
        ApiError::Setup
        | ApiError::BadRequest { .. }
        | ApiError::Forbidden { .. }
        | ApiError::NotFound
        | ApiError::PremiumRequired
        | ApiError::ContentUnavailable
        | ApiError::HighlightLimit
        | ApiError::UnsupportedUpload
        | ApiError::UploadTooLarge { .. } => Answer::Stop(ParseStop::Refused),
    }
}

/// Whether Instapaper answered, with anything, a refusal included: what did
/// not reach it, or did not come back, is not an answer. The silence before
/// an answer was an article's own.
pub(super) fn answered(error: &ApiError) -> bool {
    !matches!(error, ApiError::Network(_))
}

/// The wait that a server asked for. One too long to count is a very long one.
fn asked(retry_after: Option<std::time::Duration>) -> Option<SignedDuration> {
    retry_after.map(|wait| SignedDuration::try_from(wait).unwrap_or(SignedDuration::MAX))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const HOUR: SignedDuration = SignedDuration::from_hours(1);

    fn server_error() -> ApiError {
        ApiError::Server {
            status: 500,
            retry_after: None,
        }
    }

    #[test]
    fn what_never_comes_is_given_up_at_once() {
        for error in [
            ContentError::NotWebAddress,
            ContentError::TooLarge {
                limit: 1,
                announced: None,
            },
            ContentError::TooManyPixels { limit: 1 },
            ContentError::TooManyElements { limit: 1 },
            ContentError::Status(404),
            ContentError::Status(410),
        ] {
            assert_eq!(kind(&error), Kind::Never, "{error:?}");
            assert_eq!(decide(Kind::Never, 0), Decision::GiveUp);
        }
    }

    #[test]
    fn what_may_be_of_the_moment_is_a_few_tries_on_different_days() {
        for error in [
            ContentError::NotHtml(None),
            ContentError::NotImage(None),
            ContentError::Empty,
            ContentError::NoArticle,
            ContentError::Conversion,
            ContentError::Status(400),
            ContentError::Status(403),
            ContentError::Status(407),
            ContentError::Status(418),
            ContentError::Status(499),
        ] {
            assert_eq!(kind(&error), Kind::Doubtful, "{error:?}");
        }
        // A day between tries, and the third failure gives up.
        assert_eq!(decide(Kind::Doubtful, 0), Decision::Retry(LONGEST_WAIT));
        assert_eq!(decide(Kind::Doubtful, 1), Decision::Retry(LONGEST_WAIT));
        assert_eq!(decide(Kind::Doubtful, 2), Decision::GiveUp);
        assert_eq!(decide(Kind::Doubtful, 7), Decision::GiveUp);
        assert_eq!(decide(Kind::Doubtful, u32::MAX), Decision::GiveUp);
    }

    #[test]
    fn what_passes_is_tried_again() {
        for error in [
            ContentError::Request(RequestFailure::Timeout),
            ContentError::Setup,
            ContentError::Io(std::io::ErrorKind::StorageFull),
            ContentError::Status(408),
            ContentError::Status(425),
            ContentError::Status(429),
            ContentError::Status(500),
            ContentError::Status(503),
            ContentError::Status(302),
            ContentError::Status(399),
        ] {
            assert_eq!(kind(&error), Kind::Again, "{error:?}");
        }
    }

    #[test]
    fn the_wait_doubles_to_a_day_and_never_more() {
        let waits: Vec<_> = (0..8).map(backoff).collect();
        let hours = |hours| SignedDuration::from_hours(hours);
        assert_eq!(
            waits,
            [
                hours(1),
                hours(2),
                hours(4),
                hours(8),
                hours(16),
                hours(24),
                hours(24),
                hours(24)
            ]
        );
        assert_eq!(backoff(u32::MAX), LONGEST_WAIT);
        assert_eq!(decide(Kind::Again, 3), Decision::Retry(hours(8)));
        assert_eq!(cap(hours(25)), LONGEST_WAIT);
        assert_eq!(cap(hours(24)), hours(24));
        assert_eq!(cap(HOUR), HOUR);
    }

    #[test]
    fn an_answer_that_stops_the_parse_charges_no_item() {
        for (error, stop) in [
            (ApiError::Unauthorized, ParseStop::Unauthorized),
            (ApiError::QuotaExhausted, ParseStop::QuotaExhausted),
            (
                ApiError::Network(RequestFailure::Dns),
                ParseStop::Unreachable,
            ),
            (
                ApiError::Network(RequestFailure::Connect(None)),
                ParseStop::Unreachable,
            ),
            (
                ApiError::Network(RequestFailure::Tls),
                ParseStop::Unreachable,
            ),
            (ApiError::NotFound, ParseStop::Refused),
            (
                ApiError::Forbidden {
                    message: String::new(),
                },
                ParseStop::Refused,
            ),
            (ApiError::Setup, ParseStop::Refused),
        ] {
            assert_eq!(answer(&error), Answer::Stop(stop), "{error:?}");
        }
    }

    #[test]
    fn a_host_that_does_not_answer_is_one_that_times_out_or_cannot_be_reached() {
        for failure in [
            RequestFailure::Timeout,
            RequestFailure::Connect(None),
            RequestFailure::Dns,
        ] {
            assert!(
                does_not_answer(&ContentError::Request(failure)),
                "{failure:?}"
            );
        }
        for failure in [
            RequestFailure::Tls,
            RequestFailure::Redirects,
            RequestFailure::Body,
            RequestFailure::Other,
        ] {
            assert!(
                !does_not_answer(&ContentError::Request(failure)),
                "{failure:?}"
            );
        }
        assert!(!does_not_answer(&ContentError::Status(503)));
        assert!(!does_not_answer(&ContentError::NotImage(None)));
    }

    #[test]
    fn a_request_of_the_parse_that_gets_no_answer_is_a_silence() {
        for failure in [RequestFailure::Timeout, RequestFailure::Body] {
            assert_eq!(answer(&ApiError::Network(failure)), Answer::Silence);
        }
    }

    #[test]
    fn what_instapaper_says_is_an_answer_and_what_does_not_reach_it_is_not() {
        for error in [
            server_error(),
            ApiError::InvalidResponse,
            ApiError::UnexpectedStatus { status: 418 },
            ApiError::Unauthorized,
            ApiError::QuotaExhausted,
            ApiError::RateLimited { retry_after: None },
            ApiError::NotFound,
        ] {
            assert!(answered(&error), "{error:?}");
        }
        for failure in [
            RequestFailure::Timeout,
            RequestFailure::Body,
            RequestFailure::Dns,
            RequestFailure::Connect(None),
            RequestFailure::Tls,
        ] {
            assert!(!answered(&ApiError::Network(failure)), "{failure:?}");
        }
    }

    #[test]
    fn an_image_is_given_up_at_the_seventh_failure_that_may_be_of_the_moment() {
        for attempts in 0..IMAGE_TRIES - 1 {
            assert_eq!(
                decide_image(Kind::Doubtful, attempts),
                Decision::Retry(LONGEST_WAIT),
                "{attempts}"
            );
        }
        assert_eq!(
            decide_image(Kind::Doubtful, IMAGE_TRIES - 1),
            Decision::GiveUp
        );
        assert_eq!(decide_image(Kind::Doubtful, u32::MAX), Decision::GiveUp);
        assert_eq!(decide_image(Kind::Never, 0), Decision::GiveUp);
        // What passes is never given up, and waits as for a text.
        assert_eq!(decide_image(Kind::Again, 3), decide(Kind::Again, 3));
        // The text keeps its three.
        assert_eq!(decide(Kind::Doubtful, DOUBTFUL_TRIES - 1), Decision::GiveUp);
    }

    #[test]
    fn a_text_that_a_parse_that_fails_never_said_is_gone_waits_a_day_until_the_seventh_failure() {
        for attempts in 0..UNANSWERED_TRIES - 1 {
            assert_eq!(
                decide_unanswered(attempts, true),
                Decision::Retry(LONGEST_WAIT),
                "{attempts}"
            );
        }
        assert_eq!(
            decide_unanswered(UNANSWERED_TRIES - 1, true),
            Decision::GiveUp
        );
        assert_eq!(decide_unanswered(u32::MAX, true), Decision::GiveUp);
    }

    #[test]
    fn a_text_that_the_parse_was_never_asked_for_waits_a_day_for_ever() {
        for attempts in [0, 5, UNANSWERED_TRIES - 1, UNANSWERED_TRIES, u32::MAX] {
            assert_eq!(
                decide_unanswered(attempts, false),
                Decision::Retry(LONGEST_WAIT),
                "{attempts}"
            );
        }
    }

    #[test]
    fn a_429_pauses_for_what_the_server_asked() {
        let limited = |retry_after| ApiError::RateLimited { retry_after };
        let minutes = |minutes: u64| Some(Duration::from_secs(minutes * 60));
        assert_eq!(answer(&limited(None)), Answer::Pause(DEFAULT_PAUSE));
        assert_eq!(
            answer(&limited(minutes(10))),
            Answer::Pause(SignedDuration::from_mins(10))
        );
        // The cap is `later`'s, where every time is written.
        assert_eq!(
            answer(&limited(minutes(60 * 24 * 10))),
            Answer::Pause(SignedDuration::from_hours(240))
        );
        // Too long for a signed duration, and so a very long wait.
        assert_eq!(
            answer(&limited(Some(Duration::MAX))),
            Answer::Pause(SignedDuration::MAX)
        );
    }

    #[test]
    fn a_failure_of_the_server_is_the_items_to_count() {
        let server = |retry_after| ApiError::Server {
            status: 500,
            retry_after,
        };
        assert_eq!(answer(&server(None)), Answer::Count(None));
        assert_eq!(
            answer(&server(Some(Duration::from_secs(90)))),
            Answer::Count(Some(SignedDuration::from_secs(90)))
        );
        assert_eq!(answer(&ApiError::InvalidResponse), Answer::Count(None));
        assert_eq!(
            answer(&ApiError::UnexpectedStatus { status: 418 }),
            Answer::Count(None)
        );
    }
}
