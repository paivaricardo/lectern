// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! How big a page is for `dom_smoothie`, which is not only in bytes: what it
//! does grows with the elements. How deep they nest, which counts even more, is
//! bounded by `balance`.

use super::super::markdown::balance::{Token, Tokens, RAW_TEXT};

/// How many elements the page `html` has, in a page that `balance` has left.
pub(super) fn elements(html: &str) -> usize {
    let mut tokens = Tokens::new(html);
    let mut elements = 0;
    while let Some(token) = tokens.next_token() {
        if let Token::Start { name, .. } = token {
            elements += 1;
            if RAW_TEXT.contains(&&*name) {
                tokens.skip_raw_text(&name);
            }
        }
    }
    elements
}
