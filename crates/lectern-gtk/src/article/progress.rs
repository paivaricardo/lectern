// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The two numbers of the progress (`design/spec/reader.md`, "Progress"), with
//! no widget: what the view says in pixels goes in, what the core is told
//! comes out.
//!
//! - The **place** is the first visible line: where to resume, and what goes
//!   to Instapaper. A finished article sends 1.
//! - What was **seen** is the last visible line. It is 0 until the person first
//!   moves, stops at 0.99 until the article is finished, and is 1 once it is.
//!
//! Nothing here asks for time: the caller knows how long the end has been in
//! view (five seconds, or a Space or Page Down there) and says `finish`.

/// How close to the end of the text, in pixels, counts as the end.
const END: f64 = 2.0;

/// What is seen of an article stops here until it is finished.
const NOT_YET: f64 = 0.99;

/// The numbers that differ by less than this are the same.
const SAME: f64 = 0.001;

/// Where the person is, as the two fractions that the core takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub place: f64,
    pub seen: f64,
}

/// What the view says, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// The top edge of the view.
    pub value: f64,
    /// The height of the view.
    pub page: f64,
    /// The height of the whole text.
    pub upper: f64,
}

impl View {
    /// Whether the end of the text is in view.
    pub fn at_end(self) -> bool {
        self.upper > 0.0 && self.value + self.page >= self.upper - END
    }
}

/// What the progress knows: whether the person moved, whether the article is
/// finished, and the last thing that was said.
#[derive(Debug, Default)]
pub struct Tracker {
    moved: bool,
    finished: bool,
    said: Option<Position>,
}

impl Tracker {
    /// The person scrolled: from now on the view is followed.
    pub fn moved(&mut self) {
        self.moved = true;
    }

    /// The end has been in view long enough, or the person asked for more at
    /// the end.
    pub fn finish(&mut self) {
        self.finished = true;
    }

    /// The article was finished already when it was opened: it is, and the core
    /// knows, so it is not said again.
    pub fn finished_before(&mut self) {
        self.finished = true;
        self.said = Some(Position {
            place: 1.0,
            seen: 1.0,
        });
    }

    /// The person went back into the text: it is not finished any more.
    pub fn reopen(&mut self) {
        self.finished = false;
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// A new article: nothing was moved, nothing said.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The numbers of this view, as the core is to be told.
    pub fn position(&self, view: View) -> Position {
        if self.finished {
            return Position {
                place: 1.0,
                seen: 1.0,
            };
        }
        if view.upper <= 0.0 {
            return Position {
                place: 0.0,
                seen: 0.0,
            };
        }
        let seen = ((view.value + view.page) / view.upper).clamp(0.0, NOT_YET);
        let place = (view.value / view.upper).clamp(0.0, seen);
        Position { place, seen }
    }

    /// What is to be said now, if anything: nothing while the person has not
    /// moved and the article is not finished, and nothing that was said
    /// already. What it returns counts as said.
    pub fn due(&mut self, view: View) -> Option<Position> {
        if !self.moved && !self.finished {
            return None;
        }
        let now = self.position(view);
        let same = self.said.is_some_and(|said| {
            (said.place - now.place).abs() < SAME && (said.seen - now.seen).abs() < SAME
        });
        if same {
            return None;
        }
        self.said = Some(now);
        Some(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn view(value: f64) -> View {
        View {
            value,
            page: 500.0,
            upper: 5_000.0,
        }
    }

    #[test]
    fn nothing_is_said_until_the_person_moves() {
        let mut tracker = Tracker::default();

        assert_eq!(tracker.due(view(0.0)), None);
        assert_eq!(tracker.due(view(1_000.0)), None);
    }

    #[test]
    fn the_place_is_the_top_of_the_view_and_what_was_seen_is_the_bottom() {
        let mut tracker = Tracker::default();
        tracker.moved();

        let said = tracker.due(view(1_000.0)).expect("something to say");

        assert!((said.place - 0.2).abs() < 1e-9, "{said:?}");
        assert!((said.seen - 0.3).abs() < 1e-9, "{said:?}");
    }

    #[test]
    fn what_was_said_is_not_said_again_until_it_changes() {
        let mut tracker = Tracker::default();
        tracker.moved();
        assert!(tracker.due(view(1_000.0)).is_some());

        assert_eq!(tracker.due(view(1_000.0)), None);
        assert_eq!(tracker.due(view(1_001.0)), None, "less than a thousandth");
        assert!(tracker.due(view(1_100.0)).is_some());
    }

    #[test]
    fn going_back_lowers_what_was_seen() {
        let mut tracker = Tracker::default();
        tracker.moved();
        tracker.due(view(3_000.0));

        let said = tracker.due(view(500.0)).expect("it went back");

        assert!((said.seen - 0.2).abs() < 1e-9);
    }

    #[test]
    fn a_view_a_few_lines_short_of_the_end_is_not_at_the_end() {
        assert!(view(4_500.0).at_end());
        assert!(view(4_498.5).at_end(), "a pixel or two is the end");
        assert!(!view(4_480.0).at_end());
        assert!(!view(4_000.0).at_end());
    }

    #[test]
    fn an_article_finished_before_does_not_say_so_again_until_the_person_goes_back() {
        let mut tracker = Tracker::default();
        tracker.finished_before();

        assert!(tracker.is_finished());
        assert_eq!(tracker.due(view(4_500.0)), None);
        tracker.finish();
        assert_eq!(tracker.due(view(4_500.0)), None);

        tracker.reopen();
        tracker.moved();
        let said = tracker.due(view(2_000.0)).expect("it is said now");
        assert!(said.seen < 0.99, "{said:?}");
    }

    #[test]
    fn at_the_end_it_stops_at_99_until_it_is_finished() {
        let mut tracker = Tracker::default();
        tracker.moved();
        let end = view(4_500.0);
        assert!(end.at_end());

        let said = tracker.due(end).expect("something to say");
        assert!((said.seen - 0.99).abs() < 1e-9, "{said:?}");
        assert!((said.place - 0.9).abs() < 1e-9, "{said:?}");

        tracker.finish();
        assert_eq!(
            tracker.due(end),
            Some(Position {
                place: 1.0,
                seen: 1.0
            }),
            "a finished article sends 1 and 1"
        );
    }

    #[test]
    fn a_text_that_fits_the_view_is_finished_the_same_way() {
        let short = View {
            value: 0.0,
            page: 800.0,
            upper: 300.0,
        };
        assert!(short.at_end());
        let mut tracker = Tracker::default();
        assert_eq!(tracker.due(short), None, "not before it is finished");

        tracker.finish();

        assert_eq!(
            tracker.due(short),
            Some(Position {
                place: 1.0,
                seen: 1.0
            })
        );
    }

    #[test]
    fn going_back_into_the_text_reopens_the_article() {
        let mut tracker = Tracker::default();
        tracker.moved();
        tracker.finish();
        tracker.due(view(4_500.0));

        tracker.reopen();
        let said = tracker.due(view(2_000.0)).expect("it is said again");

        assert!(!tracker.is_finished());
        assert!((said.seen - 0.5).abs() < 1e-9, "{said:?}");
    }

    #[test]
    fn a_view_with_no_text_says_zero_and_never_a_number_out_of_range() {
        let mut tracker = Tracker::default();
        tracker.moved();
        let empty = View {
            value: 0.0,
            page: 0.0,
            upper: 0.0,
        };
        assert!(!empty.at_end());
        assert_eq!(
            tracker.position(empty),
            Position {
                place: 0.0,
                seen: 0.0
            }
        );
        for value in [-50.0, 1.0e9] {
            let said = tracker.position(view(value));
            assert!((0.0..=1.0).contains(&said.place) && (0.0..=1.0).contains(&said.seen));
            assert!(said.place <= said.seen);
        }
    }

    #[test]
    fn a_new_article_starts_from_nothing() {
        let mut tracker = Tracker::default();
        tracker.moved();
        tracker.finish();
        tracker.due(view(0.0));

        tracker.reset();

        assert!(!tracker.is_finished());
        assert_eq!(tracker.due(view(1_000.0)), None);
    }
}
