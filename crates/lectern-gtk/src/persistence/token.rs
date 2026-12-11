// SPDX-FileCopyrightText: 2024-2025 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: Apache-2.0 AND GPL-3.0-or-later

use crate::config::APP_ID;
use anyhow::Result;
use relm4::gtk::glib;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::io::Write;

/// The Instapaper OAuth token and its secret.
#[derive(Clone, Serialize, Deserialize)]
pub struct TokenPair {
    pub oauth_token: String,
    pub oauth_token_secret: String,
}

/// Hides both values: a `?tokens` in a log, or a message that carries the
/// pair (relm4 records every component message's `Debug` output), shows no
/// secret.
impl fmt::Debug for TokenPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenPair")
            .field("oauth_token", &format_args!("<redacted>"))
            .field("oauth_token_secret", &format_args!("<redacted>"))
            .finish()
    }
}

pub fn save_tokens(tokens: &TokenPair) -> Result<()> {
    let mut path = glib::user_data_dir();
    path.push(APP_ID);
    std::fs::create_dir_all(&path).expect("Could not create directory.");
    path.push("tokens.json");

    let json = serde_json::to_string(tokens)?;
    let mut file = File::create(path)?;
    file.write_all(json.as_bytes())?;
    Ok(())
}

pub fn read_tokens() -> Result<TokenPair> {
    let mut path = glib::user_data_dir();
    path.push(APP_ID);
    path.push("tokens.json");

    let mut file = File::open(path)?;
    let mut contents = String::new();
    file.read_to_string(&mut contents)?;
    let tokens: TokenPair = serde_json::from_str(&contents)?;
    Ok(tokens)
}

pub fn clear_tokens() -> Result<()> {
    let mut path = glib::user_data_dir();
    path.push(APP_ID);
    path.push("tokens.json");

    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_the_token_and_the_secret() {
        let tokens = TokenPair {
            oauth_token: "fake-token-value".to_string(),
            oauth_token_secret: "fake-secret-value".to_string(),
        };

        for debug in [format!("{tokens:?}"), format!("{tokens:#?}")] {
            assert!(!debug.contains("fake-token-value"), "{debug}");
            assert!(!debug.contains("fake-secret-value"), "{debug}");
            assert!(debug.contains("<redacted>"), "{debug}");
        }
    }
}
