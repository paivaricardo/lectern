// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What to do when the place of the article that is open changes in the core:
//! the phone read further while it was open here.
//!
//! The rule is that **the person who is reading is never pulled**. No widget
//! is needed to say it, so it is plain Rust:
//!
//! - Only a place **further on** than the person's counts; one behind it, or
//!   the same, or the echo of what this window wrote itself, is nothing.
//! - If the person has not touched the article since it opened, it goes to the
//!   new place by itself: nobody is reading yet.
//! - If they have, a band offers to go there. It goes when the person passes
//!   that place, or closes it, and it does not come back for the same place.

/// A place must be this much further on to count: a line or two of a short
/// article, a screen of a long one. Smaller than that is the same place.
const FURTHER: f64 = 0.01;

/// The numbers that differ by less than this are the same.
const SAME: f64 = 1e-6;

/// What the screen does with a place that came from the core.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Nothing: it is behind, the same, or this window's own.
    Nothing,
    /// The article goes to this place now.
    Go(f64),
    /// The band offers this place, or offers it anew if it was another.
    Offer(f64),
}

/// What is known of the article that is open.
#[derive(Debug, Default)]
pub struct Phone {
    /// Where the article opened, until the person has a place of their own.
    opened: f64,
    /// The person has done something to the article: scrolled, pressed a key,
    /// clicked. Once true it stays so for as long as the article is open.
    touched: bool,
    /// The last place that the core is known to have: the one the article opened
    /// at, the one this window wrote, the last one heard. The core says it again
    /// with every change of the article (a tag, the star), and it is not news.
    known: f64,
    /// The place that the band offers, if it is on screen.
    offered: Option<f64>,
    /// The furthest place that the person has closed the band on.
    dismissed: Option<f64>,
}

impl Phone {
    /// An article opens at `place`.
    pub fn opened_at(place: f64) -> Self {
        Self {
            opened: place,
            known: place,
            ..Self::default()
        }
    }

    /// The person did something to the article.
    pub fn touch(&mut self) {
        self.touched = true;
    }

    #[cfg(test)]
    pub fn is_touched(&self) -> bool {
        self.touched
    }

    /// This window wrote `place`.
    #[cfg(test)]
    pub fn wrote(&mut self, place: f64) {
        self.known = place;
    }

    /// The article went to `place`, by the band or by itself.
    pub fn went_to(&mut self, place: f64) {
        self.opened = place;
        self.offered = None;
    }

    /// The core says that the place is `place`. `now` is where the person is:
    /// `None` when it cannot be measured (the text is not built yet), and the
    /// place the article opened at stands for it.
    pub fn heard(&mut self, place: f64, now: Option<f64>) -> Verdict {
        if (self.known - place).abs() < SAME {
            return Verdict::Nothing;
        }
        self.known = place;
        let here = if self.touched {
            now.unwrap_or(self.opened)
        } else {
            self.opened
        };
        if place < here + FURTHER {
            return Verdict::Nothing;
        }
        if !self.touched {
            return Verdict::Go(place);
        }
        if self.dismissed.is_some_and(|closed| place < closed + SAME) {
            return Verdict::Nothing;
        }
        self.offered = Some(place);
        Verdict::Offer(place)
    }

    /// The place on offer, if the band is on screen.
    pub fn offered(&self) -> Option<f64> {
        self.offered
    }

    /// The person is at `place`: whether the band goes away, because they have
    /// reached what it offered.
    pub fn passed(&mut self, place: f64) -> bool {
        if self.offered.is_some_and(|offered| place >= offered) {
            self.offered = None;
            return true;
        }
        false
    }

    /// The person closed the band: it does not come back for this place.
    pub fn dismiss(&mut self) {
        if let Some(offered) = self.offered.take() {
            self.dismissed = Some(self.dismissed.map_or(offered, |old| old.max(offered)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_article_that_nobody_touched_goes_to_the_new_place_by_itself() {
        let mut phone = Phone::opened_at(0.2);
        assert_eq!(phone.heard(0.6, None), Verdict::Go(0.6));
    }

    #[test]
    fn an_article_that_was_touched_is_never_pulled_and_offers_the_place() {
        let mut phone = Phone::opened_at(0.2);
        phone.touch();
        assert_eq!(phone.heard(0.6, Some(0.3)), Verdict::Offer(0.6));
        assert_eq!(phone.offered(), Some(0.6));
    }

    #[test]
    fn only_a_place_further_on_counts() {
        let mut phone = Phone::opened_at(0.5);
        // Behind, the same, and a hair further: nothing.
        assert_eq!(phone.heard(0.3, None), Verdict::Nothing);
        assert_eq!(phone.heard(0.5, None), Verdict::Nothing);
        assert_eq!(phone.heard(0.505, None), Verdict::Nothing);
        // A touched article is measured by where the person is, not by where it
        // opened.
        phone.touch();
        assert_eq!(phone.heard(0.6, Some(0.8)), Verdict::Nothing);
        assert_eq!(phone.heard(0.9, Some(0.8)), Verdict::Offer(0.9));
    }

    #[test]
    fn what_this_window_wrote_comes_back_and_is_not_news() {
        let mut phone = Phone::opened_at(0.0);
        phone.touch();
        // The person is at the end of the text, finished: the first visible line
        // is behind the 1 that was written.
        phone.wrote(1.0);
        assert_eq!(phone.heard(1.0, Some(0.9)), Verdict::Nothing);
        // A place that is not the one written is another device's.
        assert_eq!(phone.heard(0.99, Some(0.5)), Verdict::Offer(0.99));
    }

    #[test]
    fn the_place_it_opened_at_is_not_news_for_a_person_who_went_back() {
        let mut phone = Phone::opened_at(0.8);
        phone.touch();
        // A tag came, before the new place was written: the core says 0.8 still.
        assert_eq!(phone.heard(0.8, Some(0.1)), Verdict::Nothing);
    }

    #[test]
    fn a_place_that_was_passed_is_not_offered_again() {
        let mut phone = Phone::opened_at(0.0);
        phone.touch();
        assert_eq!(phone.heard(0.6, Some(0.3)), Verdict::Offer(0.6));
        assert!(phone.passed(0.7));
        assert_eq!(phone.heard(0.6, Some(0.2)), Verdict::Nothing);
    }

    #[test]
    fn the_band_goes_when_the_person_passes_the_place() {
        let mut phone = Phone::opened_at(0.0);
        phone.touch();
        let _ = phone.heard(0.6, Some(0.3));
        assert!(!phone.passed(0.5));
        assert_eq!(phone.offered(), Some(0.6));
        assert!(phone.passed(0.6));
        assert_eq!(phone.offered(), None);
        assert!(!phone.passed(0.9), "there is no band to take away");
    }

    #[test]
    fn a_band_that_was_closed_does_not_come_back_for_the_same_place() {
        let mut phone = Phone::opened_at(0.0);
        phone.touch();
        let _ = phone.heard(0.6, Some(0.3));
        phone.dismiss();
        assert_eq!(phone.offered(), None);
        assert_eq!(phone.heard(0.6, Some(0.3)), Verdict::Nothing);
        assert_eq!(phone.heard(0.55, Some(0.3)), Verdict::Nothing);
        // A place further than the one that was closed is news.
        assert_eq!(phone.heard(0.8, Some(0.3)), Verdict::Offer(0.8));
    }

    #[test]
    fn a_newer_place_replaces_the_one_on_offer() {
        let mut phone = Phone::opened_at(0.0);
        phone.touch();
        let _ = phone.heard(0.5, Some(0.1));
        assert_eq!(phone.heard(0.7, Some(0.1)), Verdict::Offer(0.7));
        assert_eq!(phone.offered(), Some(0.7));
    }

    #[test]
    fn going_to_a_place_makes_it_where_the_article_is() {
        let mut phone = Phone::opened_at(0.0);
        phone.touch();
        let _ = phone.heard(0.6, Some(0.1));
        phone.went_to(0.6);
        assert_eq!(phone.offered(), None);
        assert!(phone.touched, "going there is something the person did");
        // Where the person is now is measured; with no measure, it is there.
        assert_eq!(phone.heard(0.6, None), Verdict::Nothing);
    }

    #[test]
    fn an_article_that_nobody_touched_is_judged_by_where_it_opened() {
        // Where the view is says nothing until the person has moved it.
        let mut phone = Phone::opened_at(0.0);
        assert_eq!(phone.heard(0.5, Some(0.6)), Verdict::Go(0.5));
    }

    #[test]
    fn the_band_stays_away_from_every_place_up_to_the_furthest_one_closed() {
        let mut phone = Phone::opened_at(0.0);
        phone.touch();
        assert_eq!(phone.heard(0.5, Some(0.1)), Verdict::Offer(0.5));
        phone.dismiss();
        assert_eq!(phone.heard(0.8, Some(0.1)), Verdict::Offer(0.8));
        phone.dismiss();
        // The person closed the band on 0.8: 0.6 is behind what was closed.
        assert_eq!(phone.heard(0.6, Some(0.1)), Verdict::Nothing);
        assert_eq!(phone.heard(0.9, Some(0.1)), Verdict::Offer(0.9));
    }
}
