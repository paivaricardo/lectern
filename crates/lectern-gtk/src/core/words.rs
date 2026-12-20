// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sentences of the errors of the facade: the core says what went wrong in
//! a type, and the interface owns every sentence the person reads. They are
//! all here, so that one failure is told in the same words wherever it
//! happens, and the translators find them in one file.

use gettextrs::gettext;
use lectern_core::content::ContentError;
use lectern_core::facade::notice::{Change, Notice, Reason};
use lectern_core::facade::state::Problem;
use lectern_core::facade::FacadeError;
use lectern_core::instapaper::ApiError;
use lectern_core::library::LibraryError;
use lectern_core::secrets::SecretError;

/// What to tell the person about `error`, in a sentence of its own, translated,
/// in the form of a toast or of the line of a status page.
pub fn sentence(error: &FacadeError) -> String {
    match error {
        FacadeError::Paths | FacadeError::Io(_) => {
            gettext("Lectern could not use its folders. Check the disk and the permissions.")
        }
        FacadeError::Offline => gettext("You are offline. Try again when you are connected."),
        FacadeError::NotConnected => gettext("Connect your Instapaper account first."),
        FacadeError::InvalidToken => gettext("Instapaper did not accept this token."),
        FacadeError::SyncOff => gettext("Turn on Sync with Instapaper to do that."),
        FacadeError::Closed => gettext("Lectern is closing."),
        FacadeError::Library(error) => library(*error),
        FacadeError::Api(error) => api(error),
        FacadeError::Content(error) => content(error),
        FacadeError::Secret(error) => secret(*error),
    }
}

/// What the window of an app that could not start says when another Lectern has
/// the library open, shows no window and does not answer.
pub fn library_held() -> String {
    gettext("Lectern is already running and is not answering. Log out, log in and try again.")
}

/// What the toast says of a connection that did not go through, and whether it
/// offers Try Again (`preferences.md`, "Accounts"): when there was nobody to
/// hear the token, and not when Instapaper heard it and refused it.
pub fn connection(error: &FacadeError) -> (String, bool) {
    match error {
        FacadeError::InvalidToken => (gettext("Instapaper did not accept this token"), false),
        FacadeError::Offline => (gettext("You’re offline"), true),
        FacadeError::Api(ApiError::Network(_) | ApiError::Server { .. }) => {
            (gettext("Instapaper is not answering"), true)
        }
        other => (sentence(other), false),
    }
}

/// Why a cycle that the person asked for did not do all it could, in a
/// sentence of its own, or `None` when the screens already say it: no network
/// is the banner's, a token that stopped is the bar's, and the parser's quota
/// is for Preferences. A cycle that nobody asked for says nothing at all (the
/// caller's rule); this is the words for the one that was asked.
pub fn problem(problem: &Problem) -> Option<String> {
    match problem {
        Problem::TokenRefused | Problem::ParseQuota => None,
        // The network is there and Instapaper is not: the banner says nothing.
        Problem::Offline => Some(gettext("Lectern could not reach Instapaper.")),
        Problem::Suspended => Some(api(&ApiError::Forbidden {
            message: String::new(),
        })),
        Problem::RateLimited { .. } => Some(api(&ApiError::RateLimited { retry_after: None })),
        Problem::ServerFailing => Some(api(&ApiError::InvalidResponse)),
        Problem::Storage(error) => Some(library(*error)),
        Problem::Cache(kind) => Some(sentence(&FacadeError::Io(*kind))),
        Problem::Internal => Some(gettext(
            "Syncing stopped because of a problem in Lectern. Try again later.",
        )),
    }
}

/// What to tell the person about a notice of the sync (`Event::Notice`), or
/// `None` when it is for the screens and not for the person: two articles that
/// became one are followed by the list, and need no words.
pub fn notice(notice: &Notice) -> Option<String> {
    match notice {
        Notice::Merged { .. } => None,
        Notice::OnlyHere { reason, .. } => Some(format!(
            "{} {}",
            gettext("Instapaper did not take an article, and it stays only in Lectern."),
            reason_sentence(*reason)
        )),
        Notice::FolderOnlyHere { .. } => Some(gettext(
            "Instapaper did not take a folder, and it stays only in Lectern.",
        )),
        Notice::TagOnlyHere { .. } => Some(gettext(
            "Instapaper did not take a tag, and it stays only in Lectern.",
        )),
        Notice::Refused { change, reason, .. } => Some(format!(
            "{} {}",
            change_sentence(*change),
            reason_sentence(*reason)
        )),
        Notice::Unreadable => Some(gettext(
            "A change that was waiting could not be read, so it was not sent. Lectern shows what Instapaper has.",
        )),
    }
}

/// Why Instapaper did not take a change, in a sentence that follows another.
fn reason_sentence(reason: Reason) -> String {
    match reason {
        Reason::NotAccepted => gettext("Instapaper does not accept it."),
        Reason::Gone => gettext("It is no longer on Instapaper."),
        Reason::NeedsPremium => gettext("Uploading needs an Instapaper Premium account."),
        Reason::UnsupportedFile => gettext("Only plain text and Markdown files can be uploaded."),
        Reason::FileTooLarge { .. } => gettext("The file is too large."),
        Reason::Failing => gettext("It failed ten times, while the rest went through."),
    }
}

/// What the change that Instapaper did not take was.
fn change_sentence(change: Change) -> String {
    match change {
        Change::Save => gettext("Instapaper did not take a saved article."),
        Change::Upload => gettext("Instapaper did not take an uploaded file."),
        Change::Move => gettext("Instapaper did not take a move."),
        Change::Like => gettext("Instapaper did not take a favorite."),
        Change::Progress => gettext("Instapaper did not take your reading progress."),
        Change::AddTag | Change::RemoveTag | Change::CreateTag | Change::RenameTag => {
            gettext("Instapaper did not take a change of tags.")
        }
        Change::Delete => gettext("Instapaper did not take a deletion."),
        Change::CreateFolder | Change::DeleteFolder | Change::ReorderFolders => {
            gettext("Instapaper did not take a change of folders.")
        }
    }
}

fn library(error: LibraryError) -> String {
    match error {
        LibraryError::NotFound => gettext("That article is no longer in your library."),
        LibraryError::Duplicate => gettext("It is already in your library."),
        LibraryError::LocalFolder => {
            gettext("An article from Instapaper cannot go in a folder that is only in Lectern.")
        }
        LibraryError::RemoteFolder => {
            gettext("A folder that comes from Instapaper can only be renamed there.")
        }
        _ => gettext("Lectern could not read or write your library."),
    }
}

fn api(error: &ApiError) -> String {
    match error {
        ApiError::Unauthorized => {
            gettext("Instapaper needs a new token. Connect your account again.")
        }
        ApiError::RateLimited { .. } => {
            gettext("Instapaper asked Lectern to slow down. Try again in a few minutes.")
        }
        ApiError::PremiumRequired => gettext("That needs an Instapaper Premium account."),
        ApiError::QuotaExhausted => gettext("Instapaper has no room left for that."),
        ApiError::Forbidden { .. } => gettext("Instapaper does not allow that."),
        ApiError::UploadTooLarge { .. } => gettext("That file is too large to send."),
        ApiError::UnsupportedUpload => gettext("Instapaper does not take that kind of file."),
        ApiError::ContentUnavailable => {
            gettext("Instapaper could not get the text of that article.")
        }
        ApiError::Network(_) => gettext("Lectern could not reach Instapaper."),
        _ => gettext("Instapaper did not answer as expected. Try again later."),
    }
}

fn content(error: &ContentError) -> String {
    match error {
        ContentError::NotWebAddress => gettext("That is not a web address."),
        ContentError::NotHtml(_) | ContentError::NoArticle | ContentError::Empty => {
            gettext("Lectern found no article on that page.")
        }
        _ => gettext("Lectern could not download that page."),
    }
}

fn secret(error: SecretError) -> String {
    match error {
        SecretError::Locked => gettext("The keyring is locked. Unlock it and try again."),
        SecretError::Denied => gettext("Lectern was not allowed to use the keyring."),
        SecretError::Unavailable => gettext("There is no keyring to keep the account in."),
        SecretError::Failed => gettext("The keyring did not answer."),
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;

    use super::*;

    #[test]
    fn every_error_has_a_sentence_of_its_own_and_none_shows_a_name_of_the_code() {
        let errors = [
            FacadeError::Paths,
            FacadeError::Offline,
            FacadeError::NotConnected,
            FacadeError::InvalidToken,
            FacadeError::SyncOff,
            FacadeError::Closed,
            FacadeError::Library(LibraryError::NotFound),
            FacadeError::Library(LibraryError::Migration),
            FacadeError::Api(ApiError::Unauthorized),
            FacadeError::Api(ApiError::InvalidResponse),
            FacadeError::Content(ContentError::NotWebAddress),
            FacadeError::Content(ContentError::Conversion),
            FacadeError::Secret(SecretError::Locked),
            FacadeError::Secret(SecretError::Failed),
        ];
        for error in &errors {
            let text = sentence(error);
            assert!(text.ends_with('.'), "{error:?}: {text}");
            assert!(
                !text.contains("Error") && !text.contains("::") && !text.contains('{'),
                "{error:?}: {text}"
            );
        }
        // The folders have one sentence whatever the reason.
        assert_eq!(
            sentence(&FacadeError::Io(ErrorKind::PermissionDenied)),
            sentence(&FacadeError::Paths)
        );
    }

    #[test]
    fn every_notice_of_the_sync_has_words_except_the_one_that_is_for_the_screens() {
        use lectern_core::library::types::{FolderId, ItemId, TagId};

        let item = ItemId(1);
        let reasons = [
            Reason::NotAccepted,
            Reason::Gone,
            Reason::NeedsPremium,
            Reason::UnsupportedFile,
            Reason::FileTooLarge { limit: 10 },
            Reason::Failing,
        ];
        let mut notices = vec![
            Notice::FolderOnlyHere {
                folder: FolderId(1),
            },
            Notice::TagOnlyHere { tag: TagId(1) },
            Notice::Unreadable,
        ];
        for reason in reasons {
            notices.push(Notice::OnlyHere { item, reason });
            notices.push(Notice::Refused {
                change: Change::Move,
                item: Some(item),
                reason,
            });
        }
        for notice_of in &notices {
            let text = notice(notice_of).expect("words for it");
            assert!(text.ends_with('.'), "{notice_of:?}: {text}");
            assert!(!text.contains('{') && !text.contains("::"), "{text}");
        }
        assert_eq!(
            notice(&Notice::Merged {
                gone: item,
                kept: ItemId(2)
            }),
            None
        );
    }

    #[test]
    fn a_cycle_that_was_asked_for_and_failed_says_why_except_what_the_screens_already_say() {
        use std::io::ErrorKind;

        let told = [
            Problem::Offline,
            Problem::Suspended,
            Problem::RateLimited { until: None },
            Problem::ServerFailing,
            Problem::Storage(LibraryError::NotFound),
            Problem::Cache(ErrorKind::StorageFull),
            Problem::Internal,
        ];
        for one in &told {
            let text = problem(one).expect("words for it");
            assert!(text.ends_with('.'), "{one:?}: {text}");
            assert!(!text.contains('{') && !text.contains("::"), "{text}");
        }
        for one in [Problem::TokenRefused, Problem::ParseQuota] {
            assert_eq!(problem(&one), None, "{one:?}");
        }
        // Told apart: what the person can do about each is not the same.
        let all: Vec<_> = told.iter().filter_map(problem).collect();
        for (at, one) in all.iter().enumerate() {
            assert!(!all[at + 1..].contains(one), "{one}");
        }
    }

    #[test]
    fn a_connection_that_nobody_heard_can_be_tried_again_and_a_refused_token_cannot() {
        let server = ApiError::Server {
            status: 503,
            retry_after: None,
        };
        for (error, text, again) in [
            (
                FacadeError::InvalidToken,
                "Instapaper did not accept this token",
                false,
            ),
            (FacadeError::Offline, "You’re offline", true),
            (
                FacadeError::Api(server),
                "Instapaper is not answering",
                true,
            ),
        ] {
            assert_eq!(connection(&error), (text.to_owned(), again));
        }
        // What the design has no words for keeps the sentence of the app.
        let locked = FacadeError::Secret(SecretError::Locked);
        assert_eq!(connection(&locked), (sentence(&locked), false));
    }

    #[test]
    fn the_causes_the_person_can_act_on_are_told_apart() {
        let told = |error: FacadeError| sentence(&error);
        assert_ne!(
            told(FacadeError::Offline),
            told(FacadeError::Api(ApiError::Setup))
        );
        assert_ne!(
            told(FacadeError::Secret(SecretError::Locked)),
            told(FacadeError::Secret(SecretError::Unavailable))
        );
        assert_ne!(
            told(FacadeError::Api(ApiError::Unauthorized)),
            told(FacadeError::InvalidToken),
            "a token that stopped working, and one that was refused when given"
        );
    }
}
