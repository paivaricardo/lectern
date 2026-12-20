// SPDX-FileCopyrightText: 2025 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: Apache-2.0 AND GPL-3.0-or-later

//! Copy Link (TAR-069): puts an address on the clipboard. The function is
//! Cauldron's (`persistence/clipboard.rs`), which leaves with the old window.

use relm4::gtk::{self, prelude::WidgetExt};

/// Puts `text` on the clipboard of `widget`'s display.
pub fn copy(widget: &impl gtk::prelude::IsA<gtk::Widget>, text: &str) {
    widget.clipboard().set_text(text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use relm4::gtk;

    use relm4::gtk::{glib, prelude::WidgetExt};

    #[gtk::test]
    fn test_copy_puts_the_text_on_the_widgets_clipboard() {
        let widget = gtk::Label::new(None);

        copy(&widget, "https://example.com/article");

        let text = glib::MainContext::default()
            .block_on(widget.clipboard().read_text_future())
            .unwrap();
        assert_eq!(text.as_deref(), Some("https://example.com/article"));
    }
}
