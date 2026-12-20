// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a push does when Instapaper does not answer as hoped: the waits, the
//! refusals and the stops.

use super::{
    account, folders, is_renamed_again, items, last_pull, leave, queue, Action, ApiError, Duration,
    ItemId, LibraryError, Notice, Pass, Refusal, Request, RequestFailure, RowId, Sending, Stopped,
    Stored, Then, Timestamp, Transaction, ATTEMPTS, DAY, FAILURES, LONGEST_BACKOFF, LONGEST_WAIT,
    MINUTE, RATE_LIMIT_WAIT, SAVE_REFUSALS, SAVE_REFUSED_WAIT,
};

// --- The failures -----------------------------------------------------------

pub(super) enum Failure {
    Stop(Stopped),
    RateLimited(Option<Duration>),
    Later(Option<Duration>),
    Unreadable,
    Refused(Refusal),
}

/// What a failure means, and whether the server may have done what it was
/// asked.
pub(super) fn classify(error: &ApiError) -> (Failure, bool) {
    match error {
        ApiError::Unauthorized => (Failure::Stop(Stopped::TokenRefused), false),
        ApiError::Forbidden { .. } => (Failure::Stop(Stopped::Suspended), false),
        ApiError::Network(
            RequestFailure::Dns | RequestFailure::Connect(_) | RequestFailure::Tls,
        ) => (Failure::Stop(Stopped::Offline), false),
        ApiError::RateLimited { retry_after } => (Failure::RateLimited(*retry_after), false),
        ApiError::Setup => (Failure::Later(None), false),
        ApiError::Network(_) => (Failure::Later(None), true),
        ApiError::Server { retry_after, .. } => (Failure::Later(*retry_after), true),
        ApiError::InvalidResponse => (Failure::Unreadable, true),
        ApiError::UnexpectedStatus { status } if !(400..500).contains(status) || *status == 408 => {
            (Failure::Later(None), true)
        }
        ApiError::PremiumRequired => (Failure::Refused(Refusal::NeedsPremium), false),
        ApiError::UnsupportedUpload => (Failure::Refused(Refusal::UnsupportedFile), false),
        ApiError::UploadTooLarge { limit } => (
            Failure::Refused(Refusal::FileTooLarge { limit: *limit }),
            false,
        ),
        ApiError::BadRequest { .. }
        | ApiError::QuotaExhausted
        | ApiError::NotFound
        | ApiError::UnexpectedStatus { .. }
        | ApiError::ContentUnavailable
        | ApiError::HighlightLimit => (Failure::Refused(Refusal::NotAccepted), false),
    }
}

pub(super) fn settle_failure(
    transaction: &mut Transaction<'_>,
    pass: &mut Pass,
    sending: Sending,
    error: &ApiError,
    now: Timestamp,
    notices: &mut Vec<Notice>,
) -> Result<Then, LibraryError> {
    tracing::debug!(%error, "an action did not reach Instapaper");
    let (failure, arrived) = classify(error);
    if !arrived && sending.request.is_marked() {
        queue::set_sent(transaction, sending.row, sending.sent_at)?;
        for (id, sent_at) in &sending.marks {
            queue::set_sent(transaction, *id, *sent_at)?;
        }
        if sending.sent_at.is_none() {
            cancel_deleted_save(transaction, &sending)?;
        }
    }
    let looks = matches!(
        sending.request,
        Request::FindTags { .. } | Request::FindFolder { .. }
    );
    let rows: Vec<RowId> = match sending.request {
        // The others of a save wait for it.
        Request::Save(_) | Request::Upload(_) => vec![sending.row],
        _ => sending.rows().collect(),
    };
    let after = match failure {
        Failure::Stop(stopped) => return Ok(Then::Stop(stopped)),
        Failure::RateLimited(retry_after) => {
            // It asks everyone to wait, so the stop puts off the whole queue.
            let wait = retry_after.map_or(RATE_LIMIT_WAIT, seconds);
            let until = now.as_second() + wait.min(LONGEST_WAIT);
            pass.until = pass.until.max(until);
            pass.paused = until;
            return Ok(Then::Stop(Stopped::RateLimited));
        }
        Failure::Refused(reason) if !looks => {
            return settle_refusal(transaction, pass, sending, error, reason, now, notices);
        }
        Failure::Unreadable if !looks => match sending.request {
            Request::CreateTag(_) => {
                return Ok(Then::Send(Box::new(
                    sending.instead(Request::FindTags { refused: false }),
                )));
            }
            Request::CreateFolder(_) => {
                return Ok(Then::Send(Box::new(
                    sending.instead(Request::FindFolder { refused: false }),
                )));
            }
            // It is there, and a pull brings it.
            Request::Save(_) | Request::Upload(_) => None,
            _ => {
                if let Some(Stored {
                    action: Some(action),
                    ..
                }) = queue::get(transaction, sending.row)?
                {
                    if is_renamed_again(transaction, &sending, &action)? {
                        return Ok(Then::Again);
                    }
                }
                leave(transaction, pass, &sending)?;
                account::request_complete_pull(transaction)?;
                return Ok(Then::GoOn);
            }
        },
        // A list that is refused tells nothing, so it counts as a failure.
        Failure::Refused(_) | Failure::Unreadable => None,
        Failure::Later(retry_after) => retry_after,
    };
    pass.until = pass
        .until
        .max(put_off(transaction, &rows, after, now, notices)?);
    pass.failures += 1;
    Ok(if pass.failures >= FAILURES {
        Then::Stop(Stopped::Failing)
    } else {
        Then::GoOn
    })
}

/// A save that surely did not arrive, of an article that was deleted while the
/// request was on its way: Instapaper never heard of it, so the save and the
/// delete cancel out, with no pull.
pub(super) fn cancel_deleted_save(
    transaction: &Transaction<'_>,
    sending: &Sending,
) -> Result<(), LibraryError> {
    let Some(Stored {
        action: Some(Action::Save { item, .. } | Action::Upload { item, .. }),
        ..
    }) = queue::get(transaction, sending.row)?
    else {
        return Ok(());
    };
    // The rows of an article that is gone: those of one that is there are not.
    for row in queue::of_gone(transaction, item)? {
        queue::remove(transaction, row.id)?;
    }
    Ok(())
}

pub(super) fn seconds(duration: Duration) -> i64 {
    i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
}

/// Instapaper answered that it does not take the action.
pub(super) fn settle_refusal(
    transaction: &mut Transaction<'_>,
    pass: &mut Pass,
    sending: Sending,
    error: &ApiError,
    reason: Refusal,
    now: Timestamp,
    notices: &mut Vec<Notice>,
) -> Result<Then, LibraryError> {
    let is_400 = matches!(error, ApiError::BadRequest { .. });
    match &sending.request {
        Request::Delete(_) | Request::DeleteFolder(_) if is_400 => {
            leave(transaction, pass, &sending)?;
            return Ok(Then::GoOn);
        }
        Request::CreateFolder(_) => {
            return Ok(Then::Send(Box::new(
                sending.instead(Request::FindFolder { refused: true }),
            )));
        }
        Request::CreateTag(_) | Request::RenameTag(..) | Request::Tags(..) => {
            return Ok(Then::Send(Box::new(
                sending.instead(Request::FindTags { refused: true }),
            )));
        }
        Request::Save(_) => {
            let row = queue::get(transaction, sending.row)?;
            if let Some(Stored {
                attempts,
                action: Some(Action::Save { item, url, refused }),
                ..
            }) = row
            {
                let refused = refused + 1;
                if refused < SAVE_REFUSALS {
                    let action = Action::Save { item, url, refused };
                    queue::rewrite(transaction, sending.row, &action)?;
                    let not_before = now.as_second() + SAVE_REFUSED_WAIT;
                    queue::put_off(transaction, sending.row, attempts, not_before)?;
                    return Ok(Then::GoOn);
                }
            }
        }
        _ => {}
    }
    refuse(transaction, &sending, reason, notices)?;
    Ok(Then::GoOn)
}

/// How long a row is put off after its `attempts`-th failure, when the server
/// does not say.
pub(super) fn backoff(attempts: u32) -> i64 {
    (MINUTE << attempts.saturating_sub(1).min(ATTEMPTS)).min(LONGEST_BACKOFF)
}

/// Puts rows off after a failure. One that failed too often, while whole pulls
/// go through, is refused: it counts only if a whole pull ended after the
/// failure before the last one, so that something did go through since the
/// row began to fail. Says the latest time that a row was put off to, or 0.
pub(super) fn put_off(
    transaction: &mut Transaction<'_>,
    rows: &[RowId],
    retry_after: Option<Duration>,
    now: Timestamp,
    notices: &mut Vec<Notice>,
) -> Result<i64, LibraryError> {
    let now = now.as_second();
    let pulled = last_pull(transaction)?;
    let mut until = 0;
    for id in rows {
        let Some(row) = queue::get(transaction, *id)? else {
            continue;
        };
        let attempts = row.attempts.saturating_add(1);
        if attempts >= ATTEMPTS && pulled.is_some_and(|pulled| pulled > last_failure(&row, now)) {
            refuse_row(transaction, &row, Refusal::Failing, notices)?;
            continue;
        }
        let asked = retry_after.map_or(0, seconds).min(LONGEST_WAIT);
        let not_before = now + backoff(attempts).max(asked);
        queue::put_off(transaction, row.id, attempts, not_before)?;
        until = until.max(not_before);
    }
    Ok(until)
}

/// When the row failed the last time, as far as the wait it was given says.
/// Not before the day that is gone, for one that was never put off.
pub(super) fn last_failure(row: &Stored, now: i64) -> i64 {
    row.not_before
        .map_or(now - DAY, |until| until - backoff(row.attempts))
        .min(now)
}

/// The rows of a request are refused for good.
pub(super) fn refuse(
    transaction: &mut Transaction<'_>,
    sending: &Sending,
    reason: Refusal,
    notices: &mut Vec<Notice>,
) -> Result<(), LibraryError> {
    // The rows that went along with a save leave with its article, and are gone
    // by the time they come up.
    for row in sending.rows() {
        if let Some(row) = queue::get(transaction, row)? {
            refuse_row(transaction, &row, reason, notices)?;
        }
    }
    Ok(())
}

/// A row is refused for good: it leaves with a complete pull and a notice, and
/// what it would have created stays, only in Lectern.
pub(super) fn refuse_row(
    transaction: &mut Transaction<'_>,
    row: &Stored,
    reason: Refusal,
    notices: &mut Vec<Notice>,
) -> Result<(), LibraryError> {
    queue::remove(transaction, row.id)?;
    account::request_complete_pull(transaction)?;
    match &row.action {
        Some(Action::Save { item, .. } | Action::Upload { item, .. }) => {
            keep_here(transaction, *item, reason, notices)?;
        }
        Some(Action::CreateFolder { folder }) => {
            folders::make_local(transaction, *folder)?;
            notices.push(Notice::FolderOnlyHere { folder: *folder });
        }
        Some(Action::CreateTag { tag }) => notices.push(Notice::TagOnlyHere { tag: tag.id }),
        Some(action) => notices.push(Notice::Refused {
            action: action.clone(),
            reason,
        }),
        None => {}
    }
    Ok(())
}

/// An article that Instapaper did not take stays only in Lectern, and nothing
/// more is sent of it.
pub(super) fn keep_here(
    transaction: &Transaction<'_>,
    item: ItemId,
    reason: Refusal,
    notices: &mut Vec<Notice>,
) -> Result<(), LibraryError> {
    let mut rows = queue::of_item(transaction, item)?;
    match items::set_local_only(transaction, item) {
        Ok(()) => notices.push(Notice::OnlyHere { item, reason }),
        // Deleted meanwhile: there is nothing to delete there either.
        Err(LibraryError::NotFound) => rows = queue::of_gone(transaction, item)?,
        Err(error) => return Err(error),
    }
    for row in rows {
        queue::remove(transaction, row.id)?;
    }
    Ok(())
}
