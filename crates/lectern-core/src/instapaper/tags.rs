// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! [`TagsApi`](super::TagsApi) for the client: list, create and rename.
//! Written by TAR-048.
//!
//! The endpoints are the reference's
//! (<https://www.instapaper.com/developers/v2/reference/tags>), on the
//! transport of `client.rs`. There is none that deletes a tag. The client
//! refuses nothing by itself here: every refusal is the server's.
//!
//! # A rename that is refused
//!
//! A 400, [`ApiError::BadRequest`], has four causes in the reference: the name
//! is empty, the server cannot use it (why is not said), another tag has it,
//! or the tag is gone. Only the message tells which, so the caller finds out
//! in [`list_tags`](super::TagsApi::list_tags): a tag that is gone is not
//! there, and a name that is taken is on another id. The tag may also be there
//! with the new name already: the transport sends a rename again when it comes
//! back as a 5xx, the first one may have gone through, and the reference does
//! not say what a second one gives. When the list shows none of these, the
//! refusal is for good: the same name would be refused again.
//!
//! The reference does not say whether names that differ only by case are the
//! same name to the server: whether "recipes" is taken when another tag is
//! "Recipes", or a tag may go from one to the other. The caller is ready for
//! a 400 to both.
//!
//! # A creation that is refused
//!
//! A 400 has the first three of those causes: the name is empty, unusable or
//! taken. The caller looks for the name in the list and takes the tag it
//! finds; when there is none, the refusal is for good.
//!
//! # A creation that failed
//!
//! A creation goes once, as [`Retry::NotIdempotent`], whose doc says after
//! which errors the tag may exist. The caller then looks for the name in
//! [`list_tags`](super::TagsApi::list_tags): it takes the tag it finds, and
//! sends the creation again only when there is none. Sent again with no look,
//! a tag that was created is a 400, as a name that was taken before is.
//! Naming the new tag on a bookmark, with
//! [`tag_bookmark`](super::BookmarksApi::tag_bookmark), creates it too, and
//! does no harm when it is sent twice.

use serde::{Deserialize, Serialize};

use super::client::{Client, Retry};
use super::types::{Tag, TagId};
use super::{ApiError, TagsApi};

impl TagsApi for Client {
    /// An answer without the list is [`ApiError::InvalidResponse`] and not an
    /// empty list, which would say that every tag was deleted. The reference
    /// gives the list no order.
    async fn list_tags(&self) -> Result<Vec<Tag>, ApiError> {
        let list: TagList = self.get(&["tags"]).await?;
        Ok(list.tags)
    }

    async fn create_tag(&self, name: &str) -> Result<Tag, ApiError> {
        self.post(&["tags"], Retry::NotIdempotent, &NamedTag { name })
            .await
    }

    async fn rename_tag(&self, id: TagId, name: &str) -> Result<Tag, ApiError> {
        let path = ["tags", &id.0.to_string()];
        self.post(&path, Retry::Idempotent, &NamedTag { name })
            .await
    }
}

/// The answer of `GET /tags`.
#[derive(Deserialize)]
struct TagList {
    tags: Vec<Tag>,
}

/// The body of `POST /tags` and of `POST /tags/{id}`.
#[derive(Serialize)]
struct NamedTag<'a> {
    name: &'a str,
}

#[cfg(test)]
mod tests {
    use mockito::Server;

    use super::*;
    use crate::instapaper::client::testing::{
        answer_all, assert_all, assert_errors, assert_hidden, bad_request, error_body, mock,
        paused_client, LogCapture, Sent, TestResult,
    };
    use crate::instapaper::fake::FakeInstapaper;

    /// The server's answer to a name that is taken.
    const TAKEN: &str = "User already has a tag with this name";

    fn tag(id: i64, name: &str, slug: &str, count: u64) -> Tag {
        Tag {
            id: TagId(id),
            name: name.to_owned(),
            slug: slug.to_owned(),
            count,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_tags_come_as_the_server_lists_them() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = mock(&mut server, "GET", "/tags", "")
            .with_body(
                r#"{"tags": [
                    {"id": 9, "name": "Recipes", "slug": "recipes", "count": 12, "baton": null},
                    {"id": 4, "name": "Água", "slug": "agua", "count": 0, "baton": null}
                ]}"#,
            )
            .create_async()
            .await;

        let listed = paused_client(&server)?.list_tags().await;

        mock.assert_async().await;
        assert_eq!(
            listed,
            Ok(vec![
                tag(9, "Recipes", "recipes", 12),
                tag(4, "Água", "agua", 0),
            ])
        );
        Ok(())
    }

    /// The pull would take a tag that is not in the list for a deleted one.
    #[tokio::test(start_paused = true)]
    async fn a_list_that_cannot_be_read_is_not_a_shorter_one() -> TestResult {
        let mut server = Server::new_async().await;
        for (answer, expected) in [
            (r#"{"tags": []}"#, Ok(Vec::new())),
            ("{}", Err(ApiError::InvalidResponse)),
            (r#"{"tags": null}"#, Err(ApiError::InvalidResponse)),
            ("[]", Err(ApiError::InvalidResponse)),
            ("", Err(ApiError::InvalidResponse)),
            // One tag that can be read, and one that cannot.
            (
                r#"{"tags": [{"id": 1, "name": "Work", "slug": "work", "count": 0}, {"id": 2}]}"#,
                Err(ApiError::InvalidResponse),
            ),
        ] {
            let mock = mock(&mut server, "GET", "/tags", "")
                .with_body(answer)
                .create_async()
                .await;

            let listed = paused_client(&server)?.list_tags().await;

            mock.assert_async().await;
            assert_eq!(listed, expected, "{answer}");
        }
        Ok(())
    }

    /// What comes back is what the server made of the name, and not what was
    /// sent.
    #[tokio::test(start_paused = true)]
    async fn a_tag_is_created_with_its_name() -> TestResult {
        let mut server = Server::new_async().await;
        let body = r#"{"name":" \"Água\" & co. "}"#;
        let mock = mock(&mut server, "POST", "/tags", body)
            .with_body(
                r#"{"id": 10, "name": "\"Água\" & co.", "slug": "agua-co",
                    "count": 0, "baton": null}"#,
            )
            .create_async()
            .await;

        let created = paused_client(&server)?.create_tag(" \"Água\" & co. ").await;

        mock.assert_async().await;
        assert_eq!(created, Ok(tag(10, "\"Água\" & co.", "agua-co", 0)));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_renamed_tag_has_a_new_slug() -> TestResult {
        let mut server = Server::new_async().await;
        let body = r#"{"name":" Slow cooking "}"#;
        let mock = mock(&mut server, "POST", "/tags/9", body)
            .with_body(
                r#"{"id": 9, "name": "Slow cooking", "slug": "slow-cooking",
                    "count": 12, "baton": null}"#,
            )
            .create_async()
            .await;

        let renamed = paused_client(&server)?
            .rename_tag(TagId(9), " Slow cooking ")
            .await;

        mock.assert_async().await;
        assert_eq!(renamed, Ok(tag(9, "Slow cooking", "slow-cooking", 12)));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_name_the_user_already_has_is_a_bad_request() -> TestResult {
        let mut server = Server::new_async().await;
        let mut mocks = Vec::new();
        for target in ["/tags", "/tags/9"] {
            let mock = mock(&mut server, "POST", target, r#"{"name":"Cooking"}"#)
                .with_status(400)
                .with_body(error_body(400, TAKEN));
            mocks.push(mock.create_async().await);
        }

        let client = paused_client(&server)?;
        let created = client.create_tag("Cooking").await;
        let renamed = client.rename_tag(TagId(9), "Cooking").await;

        assert_all(&mocks).await;
        assert_eq!(created, Err(bad_request(TAKEN)));
        assert_eq!(renamed, Err(bad_request(TAKEN)));
        Ok(())
    }

    // --- Every endpoint -----------------------------------------------------

    /// The requests [`errors`] sends, in its order.
    const ENDPOINTS: [Sent; 3] = [
        ("GET", "/tags", 4),
        ("POST", "/tags", 1),
        ("POST", "/tags/9", 4),
    ];

    /// Calls every endpoint, with a secret in each name, and returns the
    /// error of each, in the order of [`ENDPOINTS`].
    async fn errors(client: &Client) -> [Option<ApiError>; 3] {
        [
            client.list_tags().await.err(),
            client.create_tag("My secret").await.err(),
            client.rename_tag(TagId(9), "My secret").await.err(),
        ]
    }

    /// A creation is not sent again after a 5xx: the tag may be there.
    #[tokio::test(start_paused = true)]
    async fn the_endpoints_have_no_error_of_their_own() -> TestResult {
        assert_errors(&ENDPOINTS, errors, &[]).await
    }

    /// The error of each request that the reference has a 400 for. `api` has
    /// the tag `id` and another, "Cooking", and none with the id 7.
    async fn refusals(api: &impl TagsApi, id: TagId) -> [Option<ApiError>; 6] {
        [
            api.create_tag("").await.err(),
            api.create_tag(" \n").await.err(),
            api.create_tag("Cooking").await.err(),
            api.rename_tag(id, "").await.err(),
            api.rename_tag(id, "Cooking").await.err(),
            api.rename_tag(TagId(7), "Baking").await.err(),
        ]
    }

    /// The sync engine's tests run on the fake, so both say the same of each
    /// request: here the client with the server's answers, from the
    /// reference, which shows too that it refuses none of them by itself.
    #[tokio::test(start_paused = true)]
    async fn the_fake_refuses_what_the_server_does() -> TestResult {
        let fake = FakeInstapaper::new();
        let id = fake.add_tag("Recipes");
        fake.add_tag("Cooking");
        let rename = format!("/tags/{}", id.0);
        let mut server = Server::new_async().await;
        let no_name = "Invalid or missing name";
        let mut mocks = Vec::new();
        for (target, body, message) in [
            ("/tags", r#"{"name":""}"#, no_name),
            ("/tags", r#"{"name":" \n"}"#, no_name),
            ("/tags", r#"{"name":"Cooking"}"#, TAKEN),
            (&rename, r#"{"name":""}"#, no_name),
            (&rename, r#"{"name":"Cooking"}"#, TAKEN),
            (
                "/tags/7",
                r#"{"name":"Baking"}"#,
                "Invalid or missing tag_id",
            ),
        ] {
            let mock = mock(&mut server, "POST", target, body)
                .with_status(400)
                .with_body(error_body(400, message));
            mocks.push(mock.create_async().await);
        }

        let client = refusals(&paused_client(&server)?, id).await;
        let fake = refusals(&fake, id).await;

        assert_all(&mocks).await;
        assert!(client.iter().all(Option::is_some), "{client:?}");
        assert_eq!(client, fake);
        Ok(())
    }

    /// A tag's name goes into no error and no log line, even when the server
    /// sends it back. (The message of a `BadRequest` is the server's own, by
    /// contract: a fixed sentence, in the reference.)
    #[tokio::test(start_paused = true)]
    async fn no_error_and_no_log_line_holds_anything_private() -> TestResult {
        let log = LogCapture::start();
        for (status, body) in [
            (503, "My secret"),
            // An answer that is not the type, and quotes the request.
            (200, r#"{"tags": "My secret", "id": "My secret"}"#),
        ] {
            let mut server = Server::new_async().await;
            let _mocks = answer_all(&mut server, &ENDPOINTS, status, body).await;

            let errors = errors(&paused_client(&server)?).await;

            assert_eq!(errors.iter().flatten().count(), 3);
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
}
