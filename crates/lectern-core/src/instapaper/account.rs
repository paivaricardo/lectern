// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! [`AccountApi`](super::AccountApi) for the client: `GET /me`. Written
//! by TAR-039.
//!
//! The reference (<https://www.instapaper.com/developers/v2/reference/account>)
//! makes `/me` the way to check a token too: a 200 means the token is good,
//! and a 401, [`ApiError::Unauthorized`], means it is not.

use super::client::Client;
use super::types::User;
use super::{AccountApi, ApiError};

impl AccountApi for Client {
    async fn me(&self) -> Result<User, ApiError> {
        self.get(&["me"]).await
    }
}

#[cfg(test)]
mod tests {
    use mockito::{Server, ServerGuard};

    use super::*;
    use crate::instapaper::client::Connector;
    use crate::instapaper::types::UserId;
    use crate::instapaper::ApiConnector;
    use crate::net::USER_AGENT;
    use crate::secrets::Secret;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A value no real token has.
    const FAKE_TOKEN: &str = "fake-token-0123456789";

    /// A connector to the API on `server`, under the real API's path.
    fn connector(server: &ServerGuard) -> Result<Connector, ApiError> {
        Connector::with_base_url(&format!("{}/api/2", server.url()))
    }

    /// Checks a token the way the account (TAR-056) will: through any
    /// connector whose client has the account.
    async fn check_token<C>(connector: &C, token: Secret) -> Result<User, ApiError>
    where
        C: ApiConnector,
        C::Api: AccountApi,
    {
        connector.connect(token)?.me().await
    }

    #[tokio::test]
    async fn me_returns_the_account_of_the_token() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", "/api/2/me")
            .match_header("authorization", format!("Bearer {FAKE_TOKEN}").as_str())
            .match_header("user-agent", USER_AGENT)
            .with_header("content-type", "application/json")
            .with_body(r#"{"id": 42, "username": "reader@example.com", "premium": true}"#)
            .expect(1)
            .create_async()
            .await;

        let user = check_token(&connector(&server)?, Secret::new(FAKE_TOKEN)).await?;

        mock.assert_async().await;
        assert_eq!(
            user,
            User {
                id: UserId(42),
                username: "reader@example.com".to_owned(),
                premium: true,
            }
        );
        Ok(())
    }

    #[tokio::test]
    async fn me_reads_a_free_account() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", "/api/2/me")
            .with_body(r#"{"id": 7, "username": "reader", "premium": false}"#)
            .create_async()
            .await;

        let user = connector(&server)?
            .connect(Secret::new(FAKE_TOKEN))?
            .me()
            .await?;

        mock.assert_async().await;
        assert_eq!(user.id, UserId(7));
        assert!(!user.premium);
        Ok(())
    }

    #[tokio::test]
    async fn me_with_a_bad_token_is_unauthorized() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", "/api/2/me")
            .with_status(401)
            .with_header("content-type", "application/json")
            .with_body(r#"{"error": {"code": 401, "message": "Authentication failed"}}"#)
            .expect(1)
            .create_async()
            .await;

        let result = check_token(&connector(&server)?, Secret::new(FAKE_TOKEN)).await;

        mock.assert_async().await;
        assert_eq!(result, Err(ApiError::Unauthorized));
        Ok(())
    }

    #[tokio::test]
    async fn me_with_an_answer_that_is_not_a_user_is_invalid() -> TestResult {
        let mut server = Server::new_async().await;
        let mock = server
            .mock("GET", "/api/2/me")
            .with_body(r#"{"id": 42, "username": "reader@example.com"}"#)
            .create_async()
            .await;

        let result = check_token(&connector(&server)?, Secret::new(FAKE_TOKEN)).await;

        mock.assert_async().await;
        assert_eq!(result, Err(ApiError::InvalidResponse));
        Ok(())
    }
}
