// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The place of the person, counted in the text and not in the sheet.
//!
//! The bridge counts its progress on what it scrolls: everything from the top
//! of the scrolled area to its end. The reader puts the head of the article
//! above the text and, for a paywalled one, a line below it, and those are in
//! the scrolled area too. The number that goes to the core, and from there to
//! Instapaper, is a share of the **text** (`reader.md`, "Progress"): a phone
//! that reads the same article would resume somewhere else if the head were
//! counted. So the numbers that the bridge says are turned here, with the sizes
//! the sheet had when it said them, and no widget is needed to prove it.

/// The sizes of the scrolled area, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sheet {
    /// The head of the article, above the text.
    pub head: f64,
    /// What follows the text.
    pub tail: f64,
    /// The whole scrolled area: head, text and tail.
    pub upper: f64,
}

impl Sheet {
    /// The height of the text alone.
    fn text(self) -> f64 {
        self.upper - self.head - self.tail
    }

    /// What the bridge counts as a share of the sheet, as a share of the text:
    /// the head and the tail are not in it, so a view that has not left the head
    /// is at 0, and one that has passed the text is at 1.
    pub fn in_text(self, fraction: f64) -> f64 {
        let text = self.text();
        if text <= 0.0 {
            return fraction.clamp(0.0, 1.0);
        }
        ((fraction * self.upper - self.head) / text).clamp(0.0, 1.0)
    }

    /// The share of the sheet that a share of the text stands for: how the tests
    /// scroll to a place.
    #[cfg(test)]
    pub fn in_sheet(self, fraction: f64) -> f64 {
        if self.upper <= 0.0 || self.text() <= 0.0 {
            return fraction.clamp(0.0, 1.0);
        }
        ((self.head + fraction.clamp(0.0, 1.0) * self.text()) / self.upper).clamp(0.0, 1.0)
    }
}

/// The two numbers that the core is told, from what the bridge said. `sheet` is
/// what the scrolled area measured when the bridge said it; with none, the
/// numbers go as they are.
///
/// An article that is finished says 1 and 1, whatever the sizes; what was seen
/// never goes beyond 0.99 until then, and never behind the place.
pub fn in_text(sheet: Option<Sheet>, place: f64, seen: f64) -> (f64, f64) {
    if place >= 1.0 && seen >= 1.0 {
        return (1.0, 1.0);
    }
    let (place, seen) = match sheet {
        Some(sheet) => (sheet.in_text(place), sheet.in_text(seen)),
        None => (place.clamp(0.0, 1.0), seen.clamp(0.0, 1.0)),
    };
    let seen = seen.min(0.99);
    (place.min(seen), seen)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHEET: Sheet = Sheet {
        head: 200.0,
        tail: 0.0,
        upper: 2200.0,
    };

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn a_view_that_has_not_left_the_head_is_at_the_start_of_the_text() {
        // The first visible line is the head's: the text has not begun.
        assert!(near(SHEET.in_text(0.0), 0.0));
        assert!(near(SHEET.in_text(100.0 / 2200.0), 0.0));
    }

    #[test]
    fn the_place_is_a_share_of_the_text_and_not_of_the_sheet() {
        // 1200 px down the sheet is 1000 px into a text of 2000.
        assert!(near(SHEET.in_text(1200.0 / 2200.0), 0.5));
        // The bridge's own number would have been 0.545.
        assert!(near(SHEET.in_text(1.0), 1.0));
    }

    #[test]
    fn a_text_share_goes_back_to_the_sheet_where_it_came_from() {
        for share in [0.0, 0.1, 0.5, 0.6, 0.99, 1.0] {
            assert!(near(SHEET.in_text(SHEET.in_sheet(share)), share), "{share}");
        }
        // Going to 60 % of the text lands 1400 px down the sheet.
        assert!(near(SHEET.in_sheet(0.6) * SHEET.upper, 1400.0));
    }

    #[test]
    fn the_tail_is_not_text_either() {
        let sheet = Sheet {
            head: 200.0,
            tail: 100.0,
            upper: 2300.0,
        };
        // The view that shows the tail has passed the whole text.
        assert!(near(sheet.in_text(1.0), 1.0));
        assert!(near(sheet.in_text(2200.0 / 2300.0), 1.0));
        assert!(near(sheet.in_text(1200.0 / 2300.0), 0.5));
    }

    #[test]
    fn what_the_core_is_told_never_passes_99_until_the_article_is_finished() {
        let (place, seen) = in_text(Some(SHEET), 0.5, 0.99);
        assert!(seen <= 0.99, "{seen}");
        assert!(place <= seen);
        assert_eq!(in_text(Some(SHEET), 1.0, 1.0), (1.0, 1.0));
        assert_eq!(in_text(None, 1.0, 1.0), (1.0, 1.0));
    }

    #[test]
    fn what_was_seen_is_never_behind_the_place() {
        // The head hides the first screen: the view is still in it.
        let (place, seen) = in_text(Some(SHEET), 0.05, 0.08);
        assert!(place <= seen, "{place} {seen}");
        let (place, seen) = in_text(None, 0.4, 0.3);
        assert_eq!((place, seen), (0.3, 0.3));
    }

    #[test]
    fn a_sheet_with_no_text_changes_nothing() {
        let bare = Sheet {
            head: 100.0,
            tail: 0.0,
            upper: 100.0,
        };
        assert!(near(bare.in_text(0.4), 0.4));
        assert!(near(bare.in_sheet(0.4), 0.4));
    }

    #[test]
    fn a_share_of_the_text_beyond_its_ends_goes_to_the_ends_of_the_text() {
        let sheet = Sheet {
            head: 0.0,
            tail: 600.0,
            upper: 1000.0,
        };
        // Past the text is its end, and not the tail.
        assert!(near(sheet.in_sheet(1.5), 0.4));
        assert!(near(sheet.in_sheet(-0.5), 0.0));
        let sheet = Sheet {
            head: 100.0,
            tail: 100.0,
            upper: 1000.0,
        };
        assert!(near(sheet.in_sheet(-0.5), 0.1), "not before the text");
    }

    #[test]
    fn an_article_is_finished_only_when_the_place_and_what_was_seen_say_so() {
        // The place is at the end, but what was seen is not.
        assert_eq!(in_text(None, 1.0, 0.5), (0.5, 0.5));
        assert!(in_text(Some(SHEET), 1.0, 0.5).1 < 1.0);
    }

    #[test]
    fn with_no_measure_the_numbers_still_stay_between_0_and_1() {
        assert_eq!(in_text(None, -0.1, 0.2), (0.0, 0.2));
        assert_eq!(in_text(None, 1.2, 0.5), (0.5, 0.5));
        assert_eq!(in_text(None, 0.2, -0.3), (0.0, 0.0));
    }

    #[test]
    fn what_was_seen_stays_under_99_even_when_it_is_nearly_all() {
        assert_eq!(in_text(None, 0.995, 0.999), (0.99, 0.99));
        let (place, seen) = in_text(Some(SHEET), 0.998, 0.999);
        assert!(seen <= 0.99 && place <= seen, "{place} {seen}");
    }

    #[test]
    fn a_sheet_with_no_text_keeps_the_shares_between_0_and_1() {
        let sheet = Sheet {
            head: 100.0,
            tail: 0.0,
            upper: 100.0,
        };
        assert!(near(sheet.in_text(1.5), 1.0));
        assert!(near(sheet.in_text(-0.5), 0.0));
        assert!(near(sheet.in_sheet(1.5), 1.0));
    }
}
