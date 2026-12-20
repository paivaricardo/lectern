// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The head and the tail of the article, in the scrolled area of the bridge.
//!
//! The bridge (`article::bridge`) owns a `GtkScrolledWindow` whose only content
//! is a column of text. The head has to scroll with the text, so it goes in
//! that same scrolled area: this module takes the text's clamp out of the
//! viewport and puts it back in a box with a slot above it and another below.
//! The bridge does not know: it keeps the clamp, and everything it does with it
//! (it builds the column in it, it finds the block at the top edge by the
//! clamp's own coordinates) stays true, since it keeps the same offset from
//! what it follows.
//!
//! What the bridge counts as a share of the sheet then includes the slots, and
//! [`place`](super::place) takes them out again before the number is written.
//! A bridge that is not built the way this expects is left as it was: the
//! reader has no head then, and the numbers go as they are.

use relm4::{adw, gtk};

use gtk::prelude::*;

use super::place;

/// The clamp of the text, as the bridge draws it (`article::bridge`): the
/// slots use the same, so that the head and the text share a column.
/// 555 px of text, the measure of the spec, and the side margins.
const WIDEST: i32 = 603;
const TIGHTENING: i32 = 500;
/// The side margins of the bridge's column.
const SIDE: i32 = 24;

/// The slots around the text.
#[derive(Debug)]
pub struct Sheet {
    scroller: gtk::ScrolledWindow,
    head: adw::Clamp,
    tail: adw::Clamp,
}

impl Sheet {
    /// Puts a slot above and one below the text of the bridge whose scrolled
    /// area is `scroller`. `None` if it is not built as expected.
    pub fn around(scroller: &gtk::ScrolledWindow) -> Option<Self> {
        let viewport = scroller.child().and_downcast::<gtk::Viewport>()?;
        let text = viewport.child().and_downcast::<adw::Clamp>()?;
        let (head, tail) = (slot(), slot());
        let sheet = gtk::Box::new(gtk::Orientation::Vertical, 0);
        viewport.set_child(None::<&gtk::Widget>);
        sheet.append(&head);
        sheet.append(&text);
        sheet.append(&tail);
        viewport.set_child(Some(&sheet));
        Some(Self {
            scroller: scroller.clone(),
            head,
            tail,
        })
    }

    /// The head above the text, or none.
    pub fn set_head(&self, head: Option<&gtk::Box>) {
        fill(&self.head, head);
    }

    /// What follows the text, or nothing.
    pub fn set_tail(&self, tail: Option<&gtk::Box>) {
        fill(&self.tail, tail);
    }

    /// The scrolled area, for what has to be told when it moves.
    pub fn adjustment(&self) -> gtk::Adjustment {
        self.scroller.vadjustment()
    }

    /// The sizes of the sheet now, or `None` while there is no text to speak
    /// of (nothing is built, or the pane is not laid out).
    pub fn measure(&self) -> Option<place::Sheet> {
        let adjustment = self.adjustment();
        let sheet = place::Sheet {
            head: slot_height(&self.head),
            tail: slot_height(&self.tail),
            upper: adjustment.upper(),
        };
        (sheet.upper > sheet.head + sheet.tail).then_some(sheet)
    }

    /// Where the person is in the text: the share of it above the top edge of
    /// the view. `None` when nothing can be measured.
    pub fn place(&self) -> Option<f64> {
        let sheet = self.measure()?;
        Some(sheet.in_text(self.adjustment().value() / sheet.upper))
    }
}

fn slot() -> adw::Clamp {
    let slot = adw::Clamp::builder()
        .maximum_size(WIDEST)
        .tightening_threshold(TIGHTENING)
        .visible(false)
        .build();
    slot.add_css_class("reader-slot");
    slot
}

fn fill(slot: &adw::Clamp, what: Option<&gtk::Box>) {
    if let Some(what) = what {
        what.set_margin_start(SIDE);
        what.set_margin_end(SIDE);
    }
    slot.set_child(what);
    slot.set_visible(what.is_some());
}

fn slot_height(slot: &adw::Clamp) -> f64 {
    if slot.is_visible() {
        f64::from(slot.height())
    } else {
        0.0
    }
}
