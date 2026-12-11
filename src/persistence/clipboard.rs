// SPDX-FileCopyrightText: 2025 Alessio Biancalana <alessio@dottorblaster.it>
// SPDX-License-Identifier: Apache-2.0 AND GPL-3.0-or-later

use relm4::gtk::gdk::prelude::DisplayExt;
use relm4::gtk::gdk::Display;

// TODO: convert the return to a result
pub fn copy(text: &str) {
    let display = Display::default().unwrap();
    let clipboard = display.clipboard();
    clipboard.set_text(text);
}
