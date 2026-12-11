// SPDX-FileCopyrightText: 2025 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: Apache-2.0 AND GPL-3.0-or-later

use anyhow::Context;
use relm4::gtk::gdk::prelude::DisplayExt;
use relm4::gtk::gdk::Display;

/// Puts `text` on the clipboard of the default display.
pub fn copy(text: &str) -> anyhow::Result<()> {
    let display = Display::default().context("there is no display")?;
    display.clipboard().set_text(text);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use relm4::gtk;

    #[gtk::test]
    fn test_copy_succeeds_on_a_display() {
        assert!(copy("https://example.com/article").is_ok());
    }
}
