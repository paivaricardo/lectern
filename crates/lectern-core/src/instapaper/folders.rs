// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! [`FoldersApi`](super::FoldersApi) for the client: list, create, delete
//! and reorder. Written by TAR-047.
//!
//! The endpoints are the reference's
//! (<https://www.instapaper.com/developers/v2/reference/folders>), on the
//! transport of `client.rs`. There is none that renames a folder. The client
//! refuses nothing by itself here: every refusal is the server's.
//!
//! # A folder that is gone
//!
//! - On a delete, it is a 400, [`ApiError::BadRequest`]. The reference lists
//!   that one, "No such folder on this account", with the errors of the
//!   bookmarks, and its page of the folders is silent. A delete sends nothing
//!   but the id, so there a 400 means that the folder is already deleted;
//!   the transport can cause it, by sending again a delete that went through
//!   and came back as a 5xx.
//! - On a reorder, it is no error: the server skips the entry, orders the
//!   others, and the folder is not in the list it answers.
//!
//! # A creation that is refused
//!
//! A 400, [`ApiError::BadRequest`], has three causes in the reference: the
//! title is empty, the server cannot use it (why is not said), or the user
//! already has it. Only the message tells which, so the caller looks for the
//! title in [`list_folders`](super::FoldersApi::list_folders) and takes the
//! folder it finds. When there is none, the refusal is for good: the same
//! title would be refused again.
//!
//! # A creation that failed
//!
//! A creation goes once, as [`Retry::NotIdempotent`], whose doc says after
//! which errors the folder may exist. The caller then looks for the title in
//! [`list_folders`](super::FoldersApi::list_folders): it takes the folder it
//! finds, and sends the creation again only when there is none. Sent again
//! with no look, a folder that was created is a 400, as a title that was
//! taken before is.

use jiff::Timestamp;
use reqwest::Method;
use serde::{Deserialize, Serialize};

use super::client::{Client, Retry};
use super::types::{Folder, FolderId, FolderPosition};
use super::{ApiError, FoldersApi};

impl FoldersApi for Client {
    /// The folders come as the server orders them. An answer without the list
    /// is [`ApiError::InvalidResponse`] and not an empty list, which would say
    /// that every folder was deleted.
    async fn list_folders(&self) -> Result<Vec<Folder>, ApiError> {
        let list: FolderList = self.get(&["folders"]).await?;
        Ok(list.folders)
    }

    /// The folders and the `Date` of the answer, which the pull takes for the
    /// server's time (see [`FoldersApi::list_folders_timed`]).
    async fn list_folders_timed(&self) -> Result<(Vec<Folder>, Option<Timestamp>), ApiError> {
        let (list, date): (FolderList, _) = self.get_timed(&["folders"]).await?;
        Ok((list.folders, date))
    }

    async fn create_folder(&self, title: &str) -> Result<Folder, ApiError> {
        self.post(&["folders"], Retry::NotIdempotent, &NewFolder { title })
            .await
    }

    async fn delete_folder(&self, id: FolderId) -> Result<(), ApiError> {
        let path = ["folders", &id.0.to_string()];
        self.empty(Method::DELETE, &path, Retry::Idempotent, Ok)
            .await
    }

    /// `order` goes as it is. The reference says that positions may jump, and
    /// that the folders left out keep theirs. It does not say which of two
    /// folders at the same position comes first, what a folder named twice
    /// gets, or whether a position may be negative: an order that names every
    /// folder once, from 1 up, meets none of these.
    async fn reorder_folders(&self, order: &[FolderPosition]) -> Result<Vec<Folder>, ApiError> {
        let path = ["folders", "reorder"];
        let list: FolderList = self
            .post(&path, Retry::Idempotent, &NewOrder { order })
            .await?;
        Ok(list.folders)
    }
}

/// The answer of `GET /folders` and of `POST /folders/reorder`.
#[derive(Deserialize)]
struct FolderList {
    folders: Vec<Folder>,
}

/// The body of `POST /folders`.
#[derive(Serialize)]
struct NewFolder<'a> {
    title: &'a str,
}

/// The body of `POST /folders/reorder`.
#[derive(Serialize)]
struct NewOrder<'a> {
    order: &'a [FolderPosition],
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
    use crate::instapaper::fake::FakeInstapaper;

    /// Two folders, in an order that neither their positions nor their ids
    /// give.
    const FOLDERS: &str = r#"{"folders": [
        {"id": 100, "title": "Travel Notes", "slug": "travel-notes",
         "position": 1700000000, "public": true, "count": 0},
        {"id": 99, "title": "Recipes", "slug": "recipes",
         "position": 1, "public": false, "count": 12}
    ]}"#;

    /// [`FOLDERS`], read.
    fn folders() -> Vec<Folder> {
        vec![
            Folder {
                id: FolderId(100),
                title: "Travel Notes".to_owned(),
                slug: "travel-notes".to_owned(),
                position: 1_700_000_000,
                public: true,
                count: 0,
            },
            Folder {
                id: FolderId(99),
                title: "Recipes".to_owned(),
                slug: "recipes".to_owned(),
                position: 1,
                public: false,
                count: 12,
            },
        ]
    }

    /// An entry of a new order.
    fn at(folder: i64, position: i64) -> FolderPosition {
        FolderPosition {
            folder_id: FolderId(folder),
            position,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_folders_come_in_the_order_of_the_server() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = mock(&mut server, "GET", "/folders", "")
            .with_body(FOLDERS)
            .create_async()
            .await;

        let listed = paused_client(&server)?.list_folders().await;

        mock.assert_async().await;
        assert_eq!(listed, Ok(folders()));
        Ok(())
    }

    /// The pull takes where the next cycle reads from out of the `Date` of this
    /// answer, the first of the cycle (TAR-082).
    #[tokio::test(start_paused = true)]
    async fn the_folders_come_with_the_date_of_the_answer() -> TestResult {
        let mut server = Server::new_async().await;
        for (date, expected) in [
            // The format of HTTP, as a server sends it.
            (
                "Sun, 06 Nov 1994 08:49:37 GMT",
                Some(Timestamp::from_second(784_111_777)?),
            ),
            (
                "Thu, 31 Dec 2026 23:59:59 GMT",
                Some(Timestamp::from_second(1_798_761_599)?),
            ),
            // Spaces around it are no harm.
            (
                "  Sun, 06 Nov 1994 08:49:37 GMT ",
                Some(Timestamp::from_second(784_111_777)?),
            ),
            // None that can be read is no time, and no error: the folders came.
            // (No header at all is in `client.rs`: the test server always sends
            // one.)
            ("", None),
            ("yesterday", None),
            ("1700000000", None),
            ("Sun, 31 Feb 1994 08:49:37 GMT", None),
        ] {
            let listed = mock(&mut server, "GET", "/folders", "")
                .with_header("date", date)
                .with_body(FOLDERS)
                .create_async()
                .await;

            let answer = paused_client(&server)?.list_folders_timed().await;

            listed.assert_async().await;
            assert_eq!(answer, Ok((folders(), expected)), "{date:?}");
        }
        Ok(())
    }

    /// The list is asked again after a failure, as every `GET` is, and the time
    /// is of the answer that came.
    #[tokio::test(start_paused = true)]
    async fn the_date_is_of_the_answer_that_came_after_a_retry() -> TestResult {
        let mut server = Server::new_async().await;
        let failed = mock(&mut server, "GET", "/folders", "")
            .with_status(503)
            .with_header("date", "Sun, 06 Nov 1994 08:49:00 GMT")
            .create_async()
            .await;
        let listed = mock(&mut server, "GET", "/folders", "")
            .with_header("date", "Sun, 06 Nov 1994 08:49:37 GMT")
            .with_body(FOLDERS)
            .create_async()
            .await;

        let answer = paused_client(&server)?.list_folders_timed().await;

        failed.assert_async().await;
        listed.assert_async().await;
        assert_eq!(
            answer,
            Ok((folders(), Some(Timestamp::from_second(784_111_777)?)))
        );
        Ok(())
    }

    /// A date that is no answer: the folders that cannot be read are an error,
    /// with or without a header.
    #[tokio::test(start_paused = true)]
    async fn a_list_that_cannot_be_read_has_no_date_either() -> TestResult {
        let mut server = Server::new_async().await;
        let listed = mock(&mut server, "GET", "/folders", "")
            .with_header("date", "Sun, 06 Nov 1994 08:49:37 GMT")
            .with_body("{}")
            .create_async()
            .await;

        let answer = paused_client(&server)?.list_folders_timed().await;

        listed.assert_async().await;
        assert_eq!(answer, Err(ApiError::InvalidResponse));
        Ok(())
    }

    /// The pull would take a folder that is not in the list for a deleted
    /// one.
    #[tokio::test(start_paused = true)]
    async fn a_list_that_cannot_be_read_is_not_a_shorter_one() -> TestResult {
        let mut server = Server::new_async().await;
        for (answer, expected) in [
            (r#"{"folders": []}"#, Ok(Vec::new())),
            ("{}", Err(ApiError::InvalidResponse)),
            (r#"{"folders": null}"#, Err(ApiError::InvalidResponse)),
            ("[]", Err(ApiError::InvalidResponse)),
            ("", Err(ApiError::InvalidResponse)),
            // One folder that can be read, and one that cannot.
            (
                r#"{"folders": [{"id": 1, "title": "Work", "slug": "work",
                    "position": 1, "public": false, "count": 0}, {"id": 2}]}"#,
                Err(ApiError::InvalidResponse),
            ),
        ] {
            let listed = mock(&mut server, "GET", "/folders", "")
                .with_body(answer)
                .create_async()
                .await;
            let body = r#"{"order":[{"folder_id":99,"position":1}]}"#;
            let reordered = mock(&mut server, "POST", "/folders/reorder", body)
                .with_body(answer)
                .create_async()
                .await;

            let client = paused_client(&server)?;
            let list = client.list_folders().await;
            let order = client.reorder_folders(&[at(99, 1)]).await;

            listed.assert_async().await;
            reordered.assert_async().await;
            assert_eq!(list, expected, "{answer}");
            assert_eq!(order, expected, "{answer}");
        }
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_folder_is_created_with_its_title() -> TestResult {
        let mut server = Server::new_async().await;
        let body = r#"{"title":" \"Água\" & co. "}"#;
        let mock = mock(&mut server, "POST", "/folders", body)
            .with_body(
                r#"{"id": 101, "title": "\"Água\" & co.", "slug": "agua-co",
                    "position": 1700000001, "public": false, "count": 0}"#,
            )
            .create_async()
            .await;

        let created = paused_client(&server)?
            .create_folder(" \"Água\" & co. ")
            .await;

        mock.assert_async().await;
        // What the server made of it, and not what was sent.
        let expected = Folder {
            id: FolderId(101),
            title: "\"Água\" & co.".to_owned(),
            slug: "agua-co".to_owned(),
            position: 1_700_000_001,
            public: false,
            count: 0,
        };
        assert_eq!(created, Ok(expected));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_title_the_user_already_has_is_a_bad_request() -> TestResult {
        let mut server = Server::new_async().await;
        let message = "User already has a folder with this title";
        let mock = mock(&mut server, "POST", "/folders", r#"{"title":"Recipes"}"#)
            .with_status(400)
            .with_body(error_body(400, message))
            .create_async()
            .await;

        let created = paused_client(&server)?.create_folder("Recipes").await;

        mock.assert_async().await;
        assert_eq!(created, Err(bad_request(message)));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_delete_reads_no_answer() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = mock(&mut server, "DELETE", "/folders/99", "")
            .create_async()
            .await;

        let deleted = paused_client(&server)?.delete_folder(FolderId(99)).await;

        mock.assert_async().await;
        assert_eq!(deleted, Ok(()));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_reorder_sends_the_positions_and_returns_every_folder() -> TestResult {
        let mut server = Server::new_async().await;
        // Only some of the folders, at positions that jump and repeat, and
        // one that is gone, which the server skips: all go as they are.
        let body = concat!(
            r#"{"order":[{"folder_id":99,"position":40},"#,
            r#"{"folder_id":7,"position":-1},{"folder_id":100,"position":40}]}"#,
        );
        let mock = mock(&mut server, "POST", "/folders/reorder", body)
            .with_body(FOLDERS)
            .create_async()
            .await;

        let order = [at(99, 40), at(7, -1), at(100, 40)];
        let reordered = paused_client(&server)?.reorder_folders(&order).await;

        mock.assert_async().await;
        assert_eq!(reordered, Ok(folders()));
        Ok(())
    }

    // --- Every endpoint -----------------------------------------------------

    /// The requests [`errors`] sends, in its order.
    const ENDPOINTS: [Sent; 4] = [
        ("GET", "/folders", 4),
        ("POST", "/folders", 1),
        ("DELETE", "/folders/99", 4),
        ("POST", "/folders/reorder", 4),
    ];

    /// Calls every endpoint, with a secret in the only text one sends, and
    /// returns the error of each, in the order of [`ENDPOINTS`].
    async fn errors(client: &Client) -> [Option<ApiError>; 4] {
        [
            client.list_folders().await.err(),
            client.create_folder("My secret").await.err(),
            client.delete_folder(FolderId(99)).await.err(),
            client.reorder_folders(&[at(99, 1)]).await.err(),
        ]
    }

    /// A creation is not sent again after a 5xx: the folder may be there.
    #[tokio::test(start_paused = true)]
    async fn the_endpoints_have_no_error_of_their_own() -> TestResult {
        assert_errors(&ENDPOINTS, errors, &[]).await
    }

    /// The error of each request that the reference has a 400 for. `api` has
    /// a folder called "Recipes", and none with the id 7.
    async fn refusals(api: &impl FoldersApi) -> [Option<ApiError>; 4] {
        [
            api.create_folder("").await.err(),
            api.create_folder(" \n").await.err(),
            api.create_folder("Recipes").await.err(),
            api.delete_folder(FolderId(7)).await.err(),
        ]
    }

    /// The sync engine's tests run on the fake, so both say the same of each
    /// request: here the client with the server's answers, from the
    /// reference, which shows too that it refuses none of them by itself.
    #[tokio::test(start_paused = true)]
    async fn the_fake_refuses_what_the_server_does() -> TestResult {
        let mut server = Server::new_async().await;
        let no_title = "Invalid or missing title";
        let mut mocks = Vec::new();
        for (method, target, body, message) in [
            ("POST", "/folders", r#"{"title":""}"#, no_title),
            ("POST", "/folders", r#"{"title":" \n"}"#, no_title),
            (
                "POST",
                "/folders",
                r#"{"title":"Recipes"}"#,
                "User already has a folder with this title",
            ),
            ("DELETE", "/folders/7", "", "Invalid or missing folder_id"),
        ] {
            let mock = mock(&mut server, method, target, body)
                .with_status(400)
                .with_body(error_body(400, message));
            mocks.push(mock.create_async().await);
        }
        let fake = FakeInstapaper::new();
        fake.add_folder("Recipes");

        let client = refusals(&paused_client(&server)?).await;
        let fake = refusals(&fake).await;

        assert_all(&mocks).await;
        assert!(client.iter().all(Option::is_some), "{client:?}");
        assert_eq!(client, fake);
        Ok(())
    }

    /// A folder's title goes into no error and no log line, even when the
    /// server sends it back. (The message of a `BadRequest` is the server's
    /// own, by contract: a fixed sentence, in the reference.)
    #[tokio::test(start_paused = true)]
    async fn no_error_and_no_log_line_holds_anything_private() -> TestResult {
        let log = LogCapture::start();
        for (status, body, failed) in [
            (503, "My secret", 4),
            // An answer that is not the type, and quotes the request; a
            // delete's is not read.
            (200, r#"{"folders": "My secret", "id": "My secret"}"#, 3),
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
}
