// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! [`HighlightsApi`](super::HighlightsApi) for the client: list, create and
//! delete. Written by TAR-049.
//!
//! The endpoints are the reference's
//! (<https://www.instapaper.com/developers/v2/reference/highlights>), on the
//! transport of `client.rs`. There is none that changes a highlight or its
//! note. The client refuses nothing by itself here: an empty text, and a
//! highlight the bookmark already has, are 400s of the server,
//! [`ApiError::BadRequest`], as a bookmark that is gone is.
//!
//! # The position
//!
//! The position of a highlight is which occurrence of its text, in the
//! article's body, it marks, from 0. The server trims the text and keeps the
//! trimmed one, which every app then looks for, so the caller counts the
//! occurrences of that: in "other the", " the" is there once, and "the" twice.
//!
//! # A highlight that is gone
//!
//! On a delete, it is a 400, [`ApiError::BadRequest`]: the reference says so
//! of one that does not exist, is somebody else's or was already deleted. So
//! there a 400 means that nothing is left to delete; the transport can cause
//! it, by sending again a delete that went through and came back as a 5xx.
//!
//! # A creation that failed
//!
//! A creation goes once, as [`Retry::NotIdempotent`], whose doc says after
//! which errors the highlight may exist. The caller then looks for the
//! trimmed text, at the same position, in
//! [`list_highlights`](super::HighlightsApi::list_highlights): it takes the
//! highlight it finds, and sends the creation again only when there is none.
//! Sent again with no look, a highlight that was created is a 400, or, when
//! it was the last of the month, perhaps the 403 of the limit.

use reqwest::Method;
use serde::Deserialize;

use super::client::{Client, Retry};
use super::types::{BookmarkId, Highlight, HighlightId, HighlightRequest};
use super::{ApiError, HighlightsApi};

impl HighlightsApi for Client {
    /// An answer without the list is [`ApiError::InvalidResponse`] and not an
    /// empty list, which would say that every highlight was deleted. The
    /// reference gives the list no order.
    async fn list_highlights(&self, bookmark: BookmarkId) -> Result<Vec<Highlight>, ApiError> {
        let path = ["bookmarks", &bookmark.0.to_string(), "highlights"];
        let list: HighlightList = self.get(&path).await?;
        Ok(list.highlights)
    }

    /// Any 403 is [`ApiError::HighlightLimit`], since only its message would
    /// tell it from an application that is suspended or not approved. The
    /// caller, which knows the user, tells them apart: an account with
    /// [`premium`](super::types::User::premium) has no limit, so there the
    /// 403 is the application's. That one fails the reads too, as
    /// [`ApiError::Forbidden`].
    async fn create_highlight(
        &self,
        bookmark: BookmarkId,
        request: &HighlightRequest,
    ) -> Result<Highlight, ApiError> {
        let path = ["bookmarks", &bookmark.0.to_string(), "highlights"];
        self.post(&path, Retry::NotIdempotent, request)
            .await
            .map_err(|error| match error {
                ApiError::Forbidden { .. } => ApiError::HighlightLimit,
                error => error,
            })
    }

    async fn delete_highlight(&self, id: HighlightId) -> Result<(), ApiError> {
        let path = ["highlights", &id.0.to_string()];
        self.empty(Method::DELETE, &path, Retry::Idempotent, Ok)
            .await
    }
}

/// The answer of `GET /bookmarks/{id}/highlights`.
#[derive(Deserialize)]
struct HighlightList {
    highlights: Vec<Highlight>,
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use mockito::Server;

    use super::*;
    use crate::instapaper::client::testing::{
        answer_all, assert_all, assert_errors, assert_hidden, bad_request, error_body, mock,
        paused_client, LogCapture, Sent, TestResult,
    };
    use crate::instapaper::fake::{FakeInstapaper, NewBookmark};

    /// The bookmark every request is about.
    const ID: BookmarkId = BookmarkId(12345);

    /// The server's answer past the monthly limit of a free account.
    const LIMIT: &str = "Non-subscribers are limited to 5 highlights per month";

    /// The server's answer to a highlight the bookmark already has.
    const REPEATED: &str = "Highlight already exists with same bookmark ID, position, and text";

    /// A new highlight with no note and no position.
    fn passage(text: &str) -> HighlightRequest {
        HighlightRequest {
            text: text.to_owned(),
            note: None,
            position: None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_highlights_come_as_the_server_lists_them() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = mock(&mut server, "GET", "/bookmarks/12345/highlights", "")
            .with_body(
                r#"{"highlights": [
                    {"id": 502, "bookmark_id": 12345, "text": "Dear reader", "note": null,
                     "position": 2, "time": 1755000001},
                    {"id": 501, "bookmark_id": 12345, "text": "The passage the reader marked.",
                     "note": "Worth revisiting.", "position": 0, "time": 1755000000}
                ]}"#,
            )
            .create_async()
            .await;

        let listed = paused_client(&server)?.list_highlights(ID).await;

        mock.assert_async().await;
        assert_eq!(
            listed,
            Ok(vec![
                Highlight {
                    id: HighlightId(502),
                    bookmark_id: ID,
                    text: "Dear reader".to_owned(),
                    note: None,
                    position: 2,
                    time: Timestamp::from_second(1_755_000_001)?,
                },
                Highlight {
                    id: HighlightId(501),
                    bookmark_id: ID,
                    text: "The passage the reader marked.".to_owned(),
                    note: Some("Worth revisiting.".to_owned()),
                    position: 0,
                    time: Timestamp::from_second(1_755_000_000)?,
                },
            ])
        );
        Ok(())
    }

    /// The caller would take a highlight that is not in the list for a
    /// deleted one.
    #[tokio::test(start_paused = true)]
    async fn a_list_that_cannot_be_read_is_not_a_shorter_one() -> TestResult {
        let mut server = Server::new_async().await;
        for (answer, expected) in [
            (r#"{"highlights": []}"#, Ok(Vec::new())),
            ("{}", Err(ApiError::InvalidResponse)),
            (r#"{"highlights": null}"#, Err(ApiError::InvalidResponse)),
            ("[]", Err(ApiError::InvalidResponse)),
            ("", Err(ApiError::InvalidResponse)),
            // One highlight that can be read, and one that cannot.
            (
                r#"{"highlights": [{"id": 1, "bookmark_id": 12345, "text": "Dear reader",
                    "note": null, "position": 0, "time": 1755000000}, {"id": 2}]}"#,
                Err(ApiError::InvalidResponse),
            ),
        ] {
            let mock = mock(&mut server, "GET", "/bookmarks/12345/highlights", "")
                .with_body(answer)
                .create_async()
                .await;

            let listed = paused_client(&server)?.list_highlights(ID).await;

            mock.assert_async().await;
            assert_eq!(listed, expected, "{answer}");
        }
        Ok(())
    }

    /// What comes back is what the server made of it, and not what was sent.
    #[tokio::test(start_paused = true)]
    async fn a_highlight_sends_only_what_it_names() -> TestResult {
        let mut server = Server::new_async().await;
        let whole = HighlightRequest {
            note: Some("\"Yes\"\nand no".to_owned()),
            position: Some(1),
            ..passage("The passage")
        };
        let first = HighlightRequest {
            position: Some(0),
            ..passage("The passage")
        };
        for (request, body) in [
            (passage(" Água & \n"), r#"{"text":" Água & \n"}"#),
            (first, r#"{"text":"The passage","position":0}"#),
            (
                whole,
                r#"{"text":"The passage","note":"\"Yes\"\nand no","position":1}"#,
            ),
        ] {
            let mock = mock(&mut server, "POST", "/bookmarks/12345/highlights", body)
                .with_body(
                    r#"{"id": 501, "bookmark_id": 12345, "text": "As stored",
                        "note": "Stored too", "position": 3, "time": 1755000000}"#,
                )
                .create_async()
                .await;

            let created = paused_client(&server)?.create_highlight(ID, &request).await;

            mock.assert_async().await;
            let expected = Highlight {
                id: HighlightId(501),
                bookmark_id: ID,
                text: "As stored".to_owned(),
                note: Some("Stored too".to_owned()),
                position: 3,
                time: Timestamp::from_second(1_755_000_000)?,
            };
            assert_eq!(created, Ok(expected), "{body}");
        }
        Ok(())
    }

    /// Whatever the message, which may be reworded: a suspended application
    /// is the same 403.
    #[tokio::test(start_paused = true)]
    async fn every_403_of_a_new_highlight_is_the_monthly_limit() -> TestResult {
        let mut server = Server::new_async().await;
        for message in [LIMIT, "Application is suspended", ""] {
            let target = "/bookmarks/12345/highlights";
            let mock = mock(&mut server, "POST", target, r#"{"text":"The passage"}"#)
                .with_status(403)
                .with_body(error_body(403, message))
                .create_async()
                .await;

            let created = paused_client(&server)?
                .create_highlight(ID, &passage("The passage"))
                .await;

            mock.assert_async().await;
            assert_eq!(created, Err(ApiError::HighlightLimit), "{message}");
        }
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_highlight_the_bookmark_already_has_is_a_bad_request() -> TestResult {
        let mut server = Server::new_async().await;
        let target = "/bookmarks/12345/highlights";
        let mock = mock(&mut server, "POST", target, r#"{"text":"The passage"}"#)
            .with_status(400)
            .with_body(error_body(400, REPEATED))
            .create_async()
            .await;

        let created = paused_client(&server)?
            .create_highlight(ID, &passage("The passage"))
            .await;

        mock.assert_async().await;
        assert_eq!(created, Err(bad_request(REPEATED)));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_delete_reads_no_answer() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = mock(&mut server, "DELETE", "/highlights/501", "")
            .create_async()
            .await;

        let deleted = paused_client(&server)?
            .delete_highlight(HighlightId(501))
            .await;

        mock.assert_async().await;
        assert_eq!(deleted, Ok(()));
        Ok(())
    }

    // --- Every endpoint -----------------------------------------------------

    /// The requests [`errors`] sends, in its order.
    const ENDPOINTS: [Sent; 3] = [
        ("GET", "/bookmarks/12345/highlights", 4),
        ("POST", "/bookmarks/12345/highlights", 1),
        ("DELETE", "/highlights/501", 4),
    ];

    /// The place of the creation in [`ENDPOINTS`].
    const CREATE: usize = 1;

    /// Calls every endpoint, with a secret in the text and in the note, and
    /// returns the error of each, in the order of [`ENDPOINTS`].
    async fn errors(client: &Client) -> [Option<ApiError>; 3] {
        let request = HighlightRequest {
            note: Some("My secret".to_owned()),
            ..passage("My secret")
        };
        [
            client.list_highlights(ID).await.err(),
            client.create_highlight(ID, &request).await.err(),
            client.delete_highlight(HighlightId(501)).await.err(),
        ]
    }

    /// A rate limit, a quota or an answer that cannot be read would otherwise
    /// tell the reader that the month is used up. And a creation is not sent
    /// again after a 5xx: the highlight may be there.
    #[tokio::test(start_paused = true)]
    async fn only_the_403_of_a_new_highlight_is_its_own() -> TestResult {
        let own = [(403, CREATE, ApiError::HighlightLimit)];
        assert_errors(&ENDPOINTS, errors, &own).await
    }

    /// The error of each request that the reference has one for. `api` has
    /// the bookmark `id`, with "The passage" highlighted at its first
    /// occurrence, on a free account that used up the month; and nothing
    /// with the id 7.
    async fn refusals(api: &impl HighlightsApi, id: BookmarkId) -> [Option<ApiError>; 7] {
        let gone = BookmarkId(7);
        [
            api.list_highlights(gone).await.err(),
            api.create_highlight(gone, &passage("Any")).await.err(),
            api.create_highlight(id, &passage("")).await.err(),
            api.create_highlight(id, &passage(" \n")).await.err(),
            api.create_highlight(id, &passage(" The passage"))
                .await
                .err(),
            api.create_highlight(id, &passage("Another")).await.err(),
            api.delete_highlight(HighlightId(7)).await.err(),
        ]
    }

    /// The sync engine's tests run on the fake, so both say the same of each
    /// request: here the client with the server's answers, from the
    /// reference, which shows too that it refuses none of them by itself.
    #[tokio::test(start_paused = true)]
    async fn the_fake_refuses_what_the_server_does() -> TestResult {
        let fake = FakeInstapaper::new();
        let id = fake.add_bookmark(NewBookmark::url("https://example.com/article"));
        for text in ["The passage", "Two", "Three", "Four", "Five"] {
            fake.create_highlight(id, &passage(text)).await?;
        }
        let of = |id: i64| format!("/bookmarks/{id}/highlights");
        let gone = "Bookmark not found";
        let empty = "Cannot create highlight with empty text";
        let mut server = Server::new_async().await;
        let mut mocks = Vec::new();
        for (method, target, body, status, message) in [
            ("GET", of(7), "", 400, gone),
            ("POST", of(7), r#"{"text":"Any"}"#, 400, gone),
            ("POST", of(id.0), r#"{"text":""}"#, 400, empty),
            ("POST", of(id.0), r#"{"text":" \n"}"#, 400, empty),
            (
                "POST",
                of(id.0),
                r#"{"text":" The passage"}"#,
                400,
                REPEATED,
            ),
            ("POST", of(id.0), r#"{"text":"Another"}"#, 403, LIMIT),
            (
                "DELETE",
                "/highlights/7".to_owned(),
                "",
                400,
                "Invalid or missing highlight_id",
            ),
        ] {
            let mock = mock(&mut server, method, &target, body)
                .with_status(status.into())
                .with_body(error_body(status, message));
            mocks.push(mock.create_async().await);
        }

        let client = refusals(&paused_client(&server)?, id).await;
        let fake = refusals(&fake, id).await;

        assert_all(&mocks).await;
        assert!(client.iter().all(Option::is_some), "{client:?}");
        assert_eq!(client, fake);
        Ok(())
    }

    /// A highlight's text and note go into no error and no log line, even
    /// when the server sends them back. (The message of a `BadRequest` or a
    /// `Forbidden` is the server's own, by contract: a fixed sentence, in the
    /// reference.)
    #[tokio::test(start_paused = true)]
    async fn no_error_and_no_log_line_holds_anything_private() -> TestResult {
        let log = LogCapture::start();
        for (status, body, failed) in [
            (503, "My secret", 3),
            // An answer that is not the type, and quotes the request; a
            // delete's is not read.
            (200, r#"{"highlights": "My secret", "id": "My secret"}"#, 2),
        ] {
            let mut server = Server::new_async().await;
            let _mocks = answer_all(&mut server, &ENDPOINTS, status, body).await;

            let errors = errors(&paused_client(&server)?).await;

            assert_eq!(errors.iter().flatten().count(), failed);
            for error in errors.iter().flatten() {
                let shown = format!("{error} {error:?}");
                assert_hidden(&shown, &server);
                assert!(!shown.contains("secret"), "{shown}");
            }
            assert_hidden(&log.text(), &server);
        }

        let log = log.text();
        for logged in ["status=503", "category=Data"] {
            assert!(log.contains(logged), "{log}");
        }
        assert!(!log.contains("secret"), "{log}");
        Ok(())
    }

    /// Nor does the message of a refusal that has a type of its own.
    #[tokio::test(start_paused = true)]
    async fn the_limit_keeps_no_message_of_the_server() -> TestResult {
        let log = LogCapture::start();
        let mut server = Server::new_async().await;
        let body = error_body(403, "My secret is one too many");
        let _mocks = answer_all(&mut server, &ENDPOINTS, 403, &body).await;

        let created = paused_client(&server)?
            .create_highlight(ID, &passage("My secret"))
            .await;

        let error = created.err().ok_or("the highlight was created")?;
        assert_eq!(error, ApiError::HighlightLimit);
        assert!(!log.text().contains("secret"), "{}", log.text());
        Ok(())
    }
}
