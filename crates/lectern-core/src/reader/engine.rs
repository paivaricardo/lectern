// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The search engine of "Search the Web": the six choices of Preferences, and
//! the address of a custom one. Written by TAR-095; the types and the checks
//! of a custom address are TAR-088's, since the reading settings hold them.
//!
//! "Search the Web" opens the browser with the engine's address, in which `%s`
//! stands for the selected text; it sends the selection out of Lectern, so it
//! has no shortcut (`design/spec/reader.md`, "Selection bar and context menu").
//! The engines and the rule for the custom address are in
//! `design/spec/preferences.md`, "Reading".

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use url::Url;

use super::ReaderError;

/// The address of a custom engine: a web address (`http` or `https`) that has
/// `%s` in it, where the selected text goes. "Without it the row
/// is in `.error` and has no Apply button" (`preferences.md`), so a value of
/// this type is always one that can be used.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SearchAddress(String);

impl SearchAddress {
    /// The most characters an address has.
    pub const MAX_CHARS: usize = 1000;

    /// The address in `text`, without the space around it, or `None` when it
    /// is not a web address with a host and a `%s`, has a space or a control
    /// character inside, or is longer than [`MAX_CHARS`](Self::MAX_CHARS).
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let plain = !text
            .chars()
            .any(|character| character.is_whitespace() || character.is_control());
        // A web address always has a host: `Url` refuses `https:///`.
        let web = Url::parse(text).is_ok_and(|url| matches!(url.scheme(), "http" | "https"));
        let fits = text.chars().count() <= Self::MAX_CHARS;
        (plain && web && fits && text.contains("%s")).then(|| Self(text.to_owned()))
    }

    /// The address, as the owner wrote it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// The address is what the owner typed: no log or test failure quotes it.
impl std::fmt::Debug for SearchAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchAddress").finish_non_exhaustive()
    }
}

impl Serialize for SearchAddress {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SearchAddress {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::new(&text).ok_or_else(|| D::Error::custom("not a web address with %s"))
    }
}

/// The engine that "Search the Web" uses. `DuckDuckGo` is the default.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchEngine {
    #[default]
    DuckDuckGo,
    Startpage,
    Ecosia,
    Google,
    Bing,
    /// The owner's own, by its [`SearchAddress`].
    Custom(SearchAddress),
}

impl SearchEngine {
    /// The five engines that need no address, in the order of the combo.
    pub const PRESETS: [Self; 5] = [
        Self::DuckDuckGo,
        Self::Startpage,
        Self::Ecosia,
        Self::Google,
        Self::Bing,
    ];

    /// The address to open for `selection`: the engine's, with `%s` replaced
    /// by the selected text, percent-encoded as a query value. Written by
    /// TAR-095.
    pub fn address(&self, selection: &str) -> Result<String, ReaderError> {
        let _ = selection;
        Err(ReaderError::NotBuilt)
    }
}
