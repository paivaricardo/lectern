// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where the reader has got in an article: the place, what was seen, and
//! whether it is finished. Written by TAR-094 (`library/place.rs` and
//! `facade/reader/progress.rs`); the type is TAR-088's.
//!
//! The rule is in `design/spec/reader.md`, "Progress", and the proof in
//! `plans/TAR-084.md`, part 3: the **place** is the first visible line, as an
//! index into the text over its length (0 to 1), and is what goes to and comes
//! from Instapaper; **what was seen** is the end of the last visible line, and
//! never goes anywhere. An article is **finished** when what was seen is 1, and
//! it then sends a place of 1 (question 7: no column holds "finished").
//!
//! Written by TAR-094 on top of the type: [`ReadingSession`] is the rule of
//! `design/spec/reader.md`, "Progress", as a state machine that the screen only
//! feeds. It reads no time of its own (a [`Clock`] is given to it), writes
//! nothing and sends nothing: what it answers is a [`Save`], a place for
//! [`ReaderDoor::save_reading_place`](crate::facade::ReaderDoor::save_reading_place)
//! or the end, for
//! [`ReaderDoor::finish_reading`](crate::facade::ReaderDoor::finish_reading);
//! the library and the outbox do the rest (`library/place.rs`). The core does
//! not finish an article by itself: a place saved stops at 0.99, so what the
//! session says is what finishes it ([`ReadingPlace::as_saved`]).
//!
//! # The rule, in the words of the design
//!
//! - What was seen is 0 until the reader first moves, follows the view up and
//!   down, and **stops at 0.99** until the article is finished.
//! - It is **finished** when its end has been in view for five seconds, or the
//!   reader pressed Space, Page Down or the key of the next page there. An
//!   article that fits on one screen follows the same rule, from the opening.
//! - Once finished, going back into the text lowers what was seen again and the
//!   article is no longer finished. The place that goes to Instapaper is the first
//!   visible line, and **1 when finished**.
//!
//! # What the page says, and what is not a gesture
//!
//! [`View`] is what the page measures. [`ReadingSession::moved`] is called after
//! a gesture of the reader and is the only way to save a place; a restore, a new
//! layout or a late image are [`ReadingSession::shown`], which never saves
//! one (`plans/TAR-084.md`, part 3, step 6) but still watches the end of the
//! article, as a restore may land there. The five seconds are asked of the
//! clock when [`ReadingSession::tick`] is called (the screen sleeps until
//! [`ReadingSession::deadline`]). The clock stops while the window is not the one
//! in use ([`ReadingSession::pause`]), so that nobody's absence finishes an
//! article; and a place is saved at most once a second ([`SAVE_EVERY`]): what
//! comes sooner waits, and the last of it is always saved, by the tick, on
//! leaving ([`ReadingSession::flush`]) or on closing.
//!
//! # The phone
//!
//! Instapaper's apps read and write the same place. What they write arrives in
//! the library by the pull, where the newer time wins (`sync/pull.rs`); the
//! session is told with [`ReadingSession::adopt`], and takes it as it is,
//! without sending it back, and **without starting the five seconds again** for
//! an end that was already in view: an article finished here and begun again on
//! the phone would otherwise be finished again, and sent, under the reader's eyes.
//!
//! The session cannot tell a place of the phone from its own save told back, but
//! it counts its saves that the core has not answered: while any is out, or a
//! place waits its turn, a change of the library is not adopted
//! ([`ReadingSession::answered`] says when to read it again). What is news is
//! returned, and the screen decides what to do with it: go there if the reader
//! has not moved, offer it if they have (`lectern-gtk`, `reader/phone.rs`).

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use crate::content::metrics::reading_minutes;

/// What was seen never goes above this until the article is finished.
pub const SEEN_CAP: f64 = 0.99;

/// How long the end of the article stays in view before it is finished.
pub const FINISH_AFTER: Duration = Duration::from_secs(5);

/// The most often that a place is saved: one a second. Each save moves the time
/// of the place a second past the stored one when the clock is not later, so
/// faster than this the time runs ahead of the phone's and the server ignores it.
pub const SAVE_EVERY: Duration = Duration::from_secs(1);

/// The place and what was seen, as the library keeps them: `items.progress` and
/// `items.seen` (`0001_initial.sql`), which already hold what the reader needs
/// (`plans/TAR-088.md` says why no migration was made).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReadingPlace {
    place: f64,
    seen: f64,
}

impl ReadingPlace {
    /// The place and what was seen, or `None` when one is not a number from 0
    /// to 1, or what was seen is behind the place: the library never has it
    /// so (its triggers raise `seen` to the place), and neither does a finished
    /// article, whose place is 1.
    pub fn new(place: f64, seen: f64) -> Option<Self> {
        let valid = (0.0..=1.0).contains(&place) && (0.0..=1.0).contains(&seen) && place <= seen;
        valid.then_some(Self { place, seen })
    }

    /// The first visible line: where to resume, and what goes to Instapaper.
    pub fn place(self) -> f64 {
        self.place
    }

    /// The end of the last visible line: what the row, the thin line and the
    /// minutes show.
    pub fn seen(self) -> f64 {
        self.seen
    }

    /// Whether the article is finished: what was seen is 1.
    pub fn finished(self) -> bool {
        self.seen >= 1.0
    }

    /// The place that goes to Instapaper: the place, or 1 when the article is
    /// finished (`design/spec/reader.md`, "Progress"). Whatever was seen, a
    /// finished article never sends a number behind the end.
    pub fn sent(self) -> f64 {
        if self.finished() {
            1.0
        } else {
            self.place
        }
    }

    /// What a save of this place leaves in the library, given what it holds
    /// (`stored`): the core never finishes an article by itself.
    ///
    /// - A place that has not got to the end ([`SEEN_CAP`]) is saved as it is,
    ///   going back in the text from a finished article included: that ends
    ///   "finished".
    /// - A place that has got to the end stops at [`SEEN_CAP`], and so does
    ///   what was seen: only [`ReaderDoor::finish_reading`](crate::facade::ReaderDoor::finish_reading)
    ///   finishes. But an article that is finished already, and a place that is
    ///   still at its end (the last save of the same screen, a little late),
    ///   stays finished.
    #[must_use]
    pub fn as_saved(self, stored: Option<Self>) -> Self {
        if self.seen < SEEN_CAP {
            return self;
        }
        if stored.is_some_and(Self::finished) {
            return Self::FINISHED;
        }
        Self {
            place: self.place.min(SEEN_CAP),
            seen: SEEN_CAP,
        }
    }

    /// An article that is finished: the place is the end, and all of it was seen.
    pub const FINISHED: Self = Self {
        place: 1.0,
        seen: 1.0,
    };

    /// An article marked as unread: nothing seen, back to the start.
    pub const UNREAD: Self = Self {
        place: 0.0,
        seen: 0.0,
    };
}

/// The time, as a count from any start that never changes while the window
/// lives. The session asks it and compares: it never reads the wall clock,
/// and a clock that goes back is not an error.
pub trait Clock {
    /// How long since the start of the clock.
    fn now(&self) -> Duration;
}

impl<F: Fn() -> Duration> Clock for F {
    fn now(&self) -> Duration {
        self()
    }
}

/// The clock of the program: monotonic, from the moment it was made.
#[derive(Debug, Clone, Copy)]
pub struct MonotonicClock(Instant);

impl MonotonicClock {
    pub fn new() -> Self {
        Self(Instant::now())
    }
}

impl Default for MonotonicClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for MonotonicClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

/// What the page measures of the view: the first visible line (the place), the
/// end of the last one (what was seen), and whether the end of the article is
/// in view (the last block of it, for a table or code that scrolls, the box:
/// `plans/TAR-084.md`, part 3, step 8).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    place: f64,
    seen: f64,
    end: bool,
}

impl View {
    /// `None` when a number is not from 0 to 1, or what was seen is behind
    /// the place: the page measured something that is not a view.
    pub fn new(place: f64, seen: f64, end: bool) -> Option<Self> {
        ReadingPlace::new(place, seen).map(|_| Self { place, seen, end })
    }
}

/// What the session says the core must do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Save {
    /// Save this place (`save_reading_place`).
    Place(ReadingPlace),
    /// The reader got to the end (`finish_reading`).
    Finished,
}

/// What a key that turns the page does at the end of the article.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KeyAtEnd {
    /// The end is not in view: the key is the page's, to scroll or turn.
    Passes,
    /// The end is in view and the key is spent on it: the page does nothing
    /// more, and no next article opens by surprise. What this finished, if it
    /// was not finished yet, is to be saved.
    Swallowed(Option<Save>),
}

/// The place, what was seen and the end of one article that is open.
///
/// Every [`Save`] that it answers is **one** call of the core, and the core
/// answers each with an event or a failure: the screen tells the session which
/// ([`answered`](Self::answered), [`failed`](Self::failed)). That is how the
/// session knows that a change of the library is its own save told back and not
/// news (see the module's "The phone").
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent facts of the state, none of them a mode of another"
)]
pub struct ReadingSession<C: Clock> {
    clock: C,
    /// What the library holds, as far as the session knows: what it last
    /// answered, or what it was told to adopt.
    kept: Option<ReadingPlace>,
    finished: bool,
    /// Whether the last view had the end in it.
    end_in_view: bool,
    /// When the end came in view, for the five seconds.
    end_since: Option<Duration>,
    /// The end was in view when something else decided the state (the phone,
    /// "Mark as unread"): it counts again only once it has left the view.
    waits_for_the_end_to_leave: bool,
    /// When the last save was answered, for [`SAVE_EVERY`].
    last_sent: Option<Duration>,
    /// The place of a gesture that came too soon after the last save, and
    /// waits for its turn (the last place is always saved).
    held: Option<ReadingPlace>,
    /// What was answered last, to ask again if the core fails it.
    wanted: Option<Save>,
    /// The saves answered that the core has not answered yet.
    unanswered: u32,
    /// The library changed while a save was out or waiting: what it holds is
    /// to be read again when they are done.
    deferred: bool,
    /// The clock stops here, while the window is not the one in use.
    paused_at: Option<Duration>,
}

impl<C: Clock> ReadingSession<C> {
    /// An article opened with what the library holds of it.
    pub fn open(clock: C, stored: Option<ReadingPlace>) -> Self {
        Self {
            clock,
            kept: stored,
            finished: stored.is_some_and(ReadingPlace::finished),
            end_in_view: false,
            end_since: None,
            waits_for_the_end_to_leave: false,
            last_sent: None,
            held: None,
            wanted: None,
            unanswered: 0,
            deferred: false,
            paused_at: None,
        }
    }

    /// Where to resume, from 0 to 1: the place that is kept, or the start.
    pub fn resume_at(&self) -> f64 {
        self.kept.map_or(0.0, ReadingPlace::place)
    }

    /// What the session believes the library holds.
    pub fn kept(&self) -> Option<ReadingPlace> {
        self.kept
    }

    /// Whether the article is finished.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// When on the clock [`tick`](Self::tick) has something to do, if it will:
    /// the end will have been in view for long enough, or a place waits its
    /// turn. `None` while the clock is stopped.
    pub fn deadline(&self) -> Option<Duration> {
        if self.paused_at.is_some() {
            return None;
        }
        let end = self.end_since.map(|since| since + FINISH_AFTER);
        let turn = self.held.and(self.last_sent).map(|sent| sent + SAVE_EVERY);
        end.into_iter().chain(turn).min()
    }

    /// The page showed `view` with no gesture of the reader (a restore, a new
    /// layout, an image that came late). Nothing is saved for a move that
    /// nobody made, but an end in view counts, and five seconds of it
    /// finish the article: that is what is answered then ([`Save::Finished`]).
    pub fn shown(&mut self, view: View) -> Option<Save> {
        self.watch_end(view.end);
        self.finish_if_due()
    }

    /// The reader moved and the page settled on `view`: what to save, when it
    /// is not what the library holds already. What was seen follows the view
    /// and stops at [`SEEN_CAP`]; the end that is not in view any more ends
    /// "finished", and an end that has been in view long enough finishes.
    ///
    /// At most one place is answered a second: a place that comes sooner waits,
    /// and is answered by [`tick`](Self::tick) when its turn comes (or by
    /// [`flush`](Self::flush)), the last of them and not each. So a minute of
    /// leafing is a minute of places, never a minute and a half of time ahead
    /// of the phone's.
    pub fn moved(&mut self, view: View) -> Option<Save> {
        self.watch_end(view.end);
        if let Some(finished) = self.finish_if_due() {
            return Some(finished);
        }
        if !view.end {
            self.finished = false;
        }
        let reading = if self.finished {
            ReadingPlace::FINISHED
        } else {
            let seen = view.seen.min(SEEN_CAP);
            ReadingPlace::new(view.place.min(seen), seen)?
        };
        self.keep(reading, true)
    }

    /// The clock has run: finishes the article if its end has been in view for
    /// five seconds, and answers the place that waited its turn. What to save,
    /// if so.
    pub fn tick(&mut self) -> Option<Save> {
        if let Some(finished) = self.finish_if_due() {
            return Some(finished);
        }
        if self.due() {
            return self.release();
        }
        None
    }

    /// The reader leaves the article, or the window closes: what is left to
    /// save, now and whatever the time, as the end that is due and the last
    /// place that waited. The last place is always saved.
    pub fn flush(&mut self) -> Option<Save> {
        self.finish_if_due().or_else(|| self.release())
    }

    /// The window is not the one in use any more: the clock stops, so that an
    /// article that nobody reads (a short one, open behind another window) does
    /// not finish. What is due is answered first, as by [`flush`](Self::flush).
    pub fn pause(&mut self) -> Option<Save> {
        if self.paused_at.is_some() {
            return None;
        }
        let save = self.flush();
        self.paused_at = Some(self.clock.now());
        save
    }

    /// The window is the one in use again: the clock goes on from where it
    /// stopped, and the time that went by counts for nothing.
    pub fn resume(&mut self) {
        let Some(stopped) = self.paused_at.take() else {
            return;
        };
        let gone = self.clock.now().saturating_sub(stopped);
        for time in [&mut self.end_since, &mut self.last_sent]
            .into_iter()
            .flatten()
        {
            *time += gone;
        }
    }

    /// The reader pressed Space, Page Down or the key of the next page. A key
    /// that repeats because it is held down is spent too, and does not finish:
    /// that takes a press.
    pub fn key_at_end(&mut self, repeat: bool) -> KeyAtEnd {
        if !self.end_in_view {
            return KeyAtEnd::Passes;
        }
        if self.finished || repeat {
            return KeyAtEnd::Swallowed(None);
        }
        KeyAtEnd::Swallowed(self.finish())
    }

    /// The library changed. What it holds is returned when it is news, which is
    /// when it is not what the session wrote: a place that came from the phone
    /// (a library that lost the place is no place to go to, and is not returned).
    /// The session takes it, with its finished or not, and does not send it
    /// back. An end in view is not a new arrival (see the module's "The phone").
    ///
    /// While a save is out, or a place waits its turn, what the library holds is
    /// not told: the change may be that save, and the session does not know yet.
    /// [`answered`](Self::answered) says when to read the library again.
    pub fn adopt(&mut self, stored: Option<ReadingPlace>) -> Option<ReadingPlace> {
        if self.unanswered > 0 || self.held.is_some() {
            self.deferred = true;
            return None;
        }
        self.deferred = false;
        if stored == self.kept {
            return None;
        }
        self.kept = stored;
        self.finished = stored.is_some_and(ReadingPlace::finished);
        self.end_since = None;
        self.waits_for_the_end_to_leave = self.end_in_view;
        stored
    }

    /// The core answered one of the saves. `true` when nothing is out or waiting
    /// any more and the library changed meanwhile: read it again (`adopt`).
    pub fn answered(&mut self) -> bool {
        self.unanswered = self.unanswered.saturating_sub(1);
        self.unanswered == 0 && self.held.is_none() && self.deferred
    }

    /// The core failed one of the saves, and the library holds `stored`. The
    /// session goes back to it, finished or not, and asks again what it can:
    /// the place that failed waits its turn, and an end that failed counts its
    /// five seconds again if it is in view, with no holding back as for what
    /// came from the phone.
    pub fn failed(&mut self, stored: Option<ReadingPlace>) {
        self.unanswered = self.unanswered.saturating_sub(1);
        self.deferred = false;
        self.kept = stored;
        self.finished = stored.is_some_and(ReadingPlace::finished);
        match self.wanted.take() {
            Some(Save::Place(place)) if stored != Some(place) => self.held = Some(place),
            Some(Save::Finished) if self.end_in_view => {
                self.waits_for_the_end_to_leave = false;
                self.end_since = Some(self.now());
            }
            _ => {}
        }
    }

    /// "Mark as unread": nothing seen, back to the start, not finished. What to
    /// save, which Instapaper takes as a progress of 0.
    pub fn mark_unread(&mut self) -> Option<Save> {
        self.finished = false;
        self.end_since = None;
        self.waits_for_the_end_to_leave = self.end_in_view;
        self.keep(ReadingPlace::UNREAD, false)
    }

    /// The clock of the session: the real one, or where it stopped.
    fn now(&self) -> Duration {
        self.paused_at.unwrap_or_else(|| self.clock.now())
    }

    /// The end of the article is in view, or is not.
    fn watch_end(&mut self, end: bool) {
        self.end_in_view = end;
        if !end {
            self.end_since = None;
            self.waits_for_the_end_to_leave = false;
        } else if self.end_since.is_none() && !self.finished && !self.waits_for_the_end_to_leave {
            self.end_since = Some(self.now());
        }
    }

    /// Finishes the article when the end has been in view for five seconds. A
    /// clock that went back since the end came in view starts the five seconds
    /// again from now: they are never counted on a time that has not come.
    fn finish_if_due(&mut self) -> Option<Save> {
        let since = self.end_since?;
        let now = self.now();
        if now < since {
            self.end_since = Some(now);
            return None;
        }
        if now.saturating_sub(since) >= FINISH_AFTER {
            return self.finish();
        }
        None
    }

    fn finish(&mut self) -> Option<Save> {
        self.finished = true;
        self.end_since = None;
        self.waits_for_the_end_to_leave = false;
        self.keep(ReadingPlace::FINISHED, false)
    }

    /// Whether a place may be answered now: the last one was a second ago or
    /// more. A clock that went back is not a reason to wait.
    fn due(&self) -> bool {
        let now = self.now();
        self.last_sent
            .is_none_or(|sent| now < sent || now.saturating_sub(sent) >= SAVE_EVERY)
    }

    /// Takes `reading` as what the library will hold, and says whether it is
    /// news: what is held already is not sent again. `limited` places wait
    /// their turn when they come too soon; the end and "Mark as unread" are
    /// acts, and do not.
    fn keep(&mut self, reading: ReadingPlace, limited: bool) -> Option<Save> {
        if self.kept == Some(reading) {
            self.held = None;
            return None;
        }
        if limited && !self.due() {
            self.held = Some(reading);
            return None;
        }
        Some(self.send(reading))
    }

    /// The place that waited its turn, answered.
    fn release(&mut self) -> Option<Save> {
        let reading = self.held.take()?;
        Some(self.send(reading))
    }

    fn send(&mut self, reading: ReadingPlace) -> Save {
        self.kept = Some(reading);
        self.held = None;
        self.last_sent = Some(self.now());
        self.unanswered = self.unanswered.saturating_add(1);
        let save = if reading == ReadingPlace::FINISHED {
            Save::Finished
        } else {
            Save::Place(reading)
        };
        self.wanted = Some(save);
        save
    }
}

/// The minutes left to read an article of `words` when `seen` of it is seen:
/// the words that are left at 238 a minute, rounded, and one at least; `None`
/// when nothing is left, or there is no text. The same sum as the list's row,
/// which says "Finished" then (`facade/row.rs`, DEC-059). A number out of 0 to 1
/// is the nearest end, and `NaN` is the start.
pub fn minutes_left(seen: f64, words: u32) -> Option<NonZeroU32> {
    let seen = if seen.is_nan() {
        0.0
    } else {
        seen.clamp(0.0, 1.0)
    };
    // The ceiling of a number from 0 to the words of the text: it fits.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the words left are the ceiling of a number from 0 to the words of the text"
    )]
    let left = (f64::from(words) * (1.0 - seen)).ceil() as u32;
    reading_minutes(left)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    /// A clock that the test moves, as the window's would.
    #[derive(Clone)]
    struct Time(Rc<Cell<Duration>>);

    impl Time {
        fn new() -> Self {
            Self(Rc::new(Cell::new(Duration::from_secs(100))))
        }

        fn set(&self, seconds: f64) {
            self.0.set(Duration::from_secs_f64(seconds));
        }

        fn advance(&self, seconds: f64) {
            self.0.set(self.0.get() + Duration::from_secs_f64(seconds));
        }

        fn session(&self, stored: Option<ReadingPlace>) -> ReadingSession<impl Clock> {
            let clock = Rc::clone(&self.0);
            ReadingSession::open(move || clock.get(), stored)
        }
    }

    fn place(place: f64, seen: f64) -> ReadingPlace {
        ReadingPlace::new(place, seen).expect("a place")
    }

    /// What the session says when a place is to be saved.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "the session answers an Option, and the tests compare with one"
    )]
    fn saves(at: f64, seen: f64) -> Option<Save> {
        Some(Save::Place(place(at, seen)))
    }

    const FINISHES: Option<Save> = Some(Save::Finished);

    /// The core answers every save that is out.
    fn answer_all<C: Clock>(session: &mut ReadingSession<C>) {
        while session.unanswered > 0 {
            session.answered();
        }
    }

    fn view(place: f64, seen: f64, end: bool) -> View {
        View::new(place, seen, end).expect("a view")
    }

    /// A view in the middle of the text, with the end far away.
    fn middle(place: f64, seen: f64) -> View {
        view(place, seen, false)
    }

    /// A view with the end of the article in it.
    fn at_the_end(place: f64) -> View {
        view(place, 1.0, true)
    }

    // --- The type, and what is sent ------------------------------------------

    #[test]
    fn a_finished_article_sends_a_place_of_1_and_another_sends_its_place() {
        assert_eq!(place(0.3, 0.35).sent(), 0.3);
        assert_eq!(place(0.0, 0.0).sent(), 0.0);
        assert_eq!(place(0.99, 0.99).sent(), 0.99);
        // Whatever the place was, what was seen ends it.
        assert_eq!(place(0.3, 1.0).sent(), 1.0);
        assert_eq!(place(1.0, 1.0).sent(), 1.0);
    }

    #[test]
    fn finished_and_unread_are_the_two_ends() {
        assert!(ReadingPlace::FINISHED.finished());
        assert_eq!(ReadingPlace::FINISHED, place(1.0, 1.0));
        assert!(!ReadingPlace::UNREAD.finished());
        assert_eq!(ReadingPlace::UNREAD, place(0.0, 0.0));
    }

    #[test]
    fn a_view_is_a_view_of_numbers_from_0_to_1_and_what_was_seen_is_not_behind_the_place() {
        assert!(View::new(0.0, 0.0, false).is_some());
        assert!(View::new(0.2, 0.2, true).is_some());
        assert!(View::new(1.0, 1.0, true).is_some());
        for (place, seen) in [
            (0.4, 0.3),
            (-0.1, 0.5),
            (0.5, 1.1),
            (f64::NAN, 0.5),
            (0.5, f64::NAN),
            (f64::INFINITY, f64::INFINITY),
        ] {
            assert!(View::new(place, seen, false).is_none(), "{place} {seen}");
        }
    }

    // --- What a save leaves: the core never finishes by itself -------------------

    #[test]
    fn a_place_that_has_not_got_to_the_end_is_saved_as_it_is() {
        for stored in [None, Some(place(0.2, 0.3)), Some(ReadingPlace::FINISHED)] {
            for saved in [
                place(0.0, 0.0),
                place(0.3, 0.35),
                place(0.9, 0.98),
                place(0.97, 0.9899),
            ] {
                assert_eq!(saved.as_saved(stored), saved, "{saved:?} over {stored:?}");
            }
        }
    }

    #[test]
    fn a_place_at_the_end_stops_at_99_percent_when_the_article_is_not_finished() {
        for stored in [None, Some(place(0.2, 0.3)), Some(place(0.99, 0.99))] {
            assert_eq!(
                place(0.9, 1.0).as_saved(stored),
                place(0.9, SEEN_CAP),
                "{stored:?}"
            );
            assert_eq!(
                place(0.9, SEEN_CAP).as_saved(stored),
                place(0.9, SEEN_CAP),
                "{stored:?}"
            );
        }
        // Not even a place of 1 with all of it seen finishes: only the end does.
        assert_eq!(
            ReadingPlace::FINISHED.as_saved(None),
            place(SEEN_CAP, SEEN_CAP)
        );
        // The place is held under what was seen, as the library has it.
        assert_eq!(place(0.995, 1.0).as_saved(None), place(SEEN_CAP, SEEN_CAP));
    }

    #[test]
    fn an_article_that_is_finished_stays_so_while_the_place_is_at_its_end() {
        let finished = Some(ReadingPlace::FINISHED);
        assert_eq!(
            place(0.9, SEEN_CAP).as_saved(finished),
            ReadingPlace::FINISHED
        );
        assert_eq!(place(0.92, 1.0).as_saved(finished), ReadingPlace::FINISHED);
        assert_eq!(
            ReadingPlace::FINISHED.as_saved(finished),
            ReadingPlace::FINISHED
        );
        // A finished article that the phone left with a place behind its end.
        assert_eq!(
            place(0.9, SEEN_CAP).as_saved(Some(place(0.4, 1.0))),
            ReadingPlace::FINISHED
        );
    }

    // --- Opening ---------------------------------------------------------------

    #[test]
    fn an_article_that_was_never_opened_resumes_at_the_start_and_is_not_finished() {
        let time = Time::new();
        let session = time.session(None);
        assert_eq!(session.resume_at(), 0.0);
        assert_eq!(session.kept(), None);
        assert!(!session.finished());
        assert_eq!(session.deadline(), None);
    }

    #[test]
    fn an_article_resumes_at_its_place_and_not_at_what_was_seen() {
        let time = Time::new();
        let session = time.session(Some(place(0.3, 0.45)));
        assert_eq!(session.resume_at(), 0.3);
        assert_eq!(session.kept(), Some(place(0.3, 0.45)));
        assert!(!session.finished());
    }

    #[test]
    fn a_finished_article_opens_finished_and_counts_no_five_seconds() {
        let time = Time::new();
        let mut session = time.session(Some(place(1.0, 1.0)));
        assert!(session.finished());
        assert_eq!(session.resume_at(), 1.0);
        assert_eq!(session.shown(at_the_end(1.0)), None);
        assert_eq!(session.deadline(), None);
        time.advance(60.0);
        assert_eq!(session.tick(), None);
        // What was finished on the phone with a seen of 1 and a place behind
        // it is finished too, and resumes at the place.
        let session = time.session(Some(place(0.4, 1.0)));
        assert!(session.finished());
        assert_eq!(session.resume_at(), 0.4);
    }

    // --- What a gesture saves ----------------------------------------------------

    #[test]
    fn nothing_is_saved_until_the_reader_moves() {
        let time = Time::new();
        let mut session = time.session(None);
        // The restore, a new layout and an image that came late are no gesture.
        assert_eq!(session.shown(middle(0.0, 0.1)), None);
        assert_eq!(session.shown(middle(0.0, 0.2)), None);
        assert_eq!(session.kept(), None);
        assert_eq!(session.moved(middle(0.05, 0.12)), saves(0.05, 0.12));
        assert_eq!(session.kept(), Some(place(0.05, 0.12)));
    }

    #[test]
    fn what_was_seen_follows_the_view_down_and_up() {
        let time = Time::new();
        let mut session = time.session(None);
        assert_eq!(session.moved(middle(0.1, 0.2)), saves(0.1, 0.2));
        time.advance(1.0);
        assert_eq!(session.moved(middle(0.4, 0.5)), saves(0.4, 0.5));
        time.advance(1.0);
        // Back in the text: the place goes back and so does what was seen.
        assert_eq!(session.moved(middle(0.2, 0.3)), saves(0.2, 0.3));
        assert_eq!(session.kept(), Some(place(0.2, 0.3)));
    }

    #[test]
    fn what_the_library_holds_already_is_not_saved_again() {
        let time = Time::new();
        let mut session = time.session(Some(place(0.3, 0.4)));
        assert_eq!(session.moved(middle(0.3, 0.4)), None);
        time.advance(1.0);
        assert_eq!(session.moved(middle(0.3, 0.41)), saves(0.3, 0.41));
        time.advance(1.0);
        assert_eq!(session.moved(middle(0.3, 0.41)), None);
        // Another place with the same seen is news.
        assert_eq!(session.moved(middle(0.31, 0.41)), saves(0.31, 0.41));
    }

    #[test]
    fn what_was_seen_stops_at_99_percent_until_the_article_is_finished() {
        let time = Time::new();
        let mut session = time.session(None);
        // The end is in view, and a second is not five.
        assert_eq!(session.moved(at_the_end(0.9)), saves(0.9, SEEN_CAP));
        time.advance(1.0);
        assert_eq!(session.moved(at_the_end(0.92)), saves(0.92, SEEN_CAP));
        // Nor does it go over the cap when the page says all was seen and
        // the end is not in view.
        time.advance(1.0);
        assert_eq!(session.moved(view(0.5, 1.0, false)), saves(0.5, SEEN_CAP));
        assert!(!session.finished());
    }

    #[test]
    fn the_place_is_held_behind_the_cap_too_so_that_it_is_never_ahead_of_what_was_seen() {
        let time = Time::new();
        let mut session = time.session(None);
        // The first visible line is the very last one.
        assert_eq!(
            session.moved(view(0.995, 1.0, true)),
            saves(SEEN_CAP, SEEN_CAP)
        );
    }

    #[test]
    fn a_view_under_the_cap_is_kept_as_the_page_measured_it() {
        let time = Time::new();
        let mut session = time.session(None);
        assert_eq!(session.moved(middle(0.7, 0.98)), saves(0.7, 0.98));
    }

    // --- The end of the article -------------------------------------------------

    #[test]
    fn five_seconds_with_the_end_in_view_finish_and_four_point_nine_do_not() {
        let time = Time::new();
        let mut session = time.session(None);
        assert_eq!(session.moved(at_the_end(0.9)), saves(0.9, SEEN_CAP));
        assert_eq!(
            session.deadline(),
            Some(time.0.get() + Duration::from_secs(5))
        );
        time.advance(4.9);
        assert_eq!(session.tick(), None);
        assert!(!session.finished());
        time.advance(0.1);
        assert_eq!(session.tick(), FINISHES);
        assert!(session.finished());
        assert_eq!(session.kept(), Some(ReadingPlace::FINISHED));
        assert_eq!(session.deadline(), None);
        // It was said once.
        time.advance(10.0);
        assert_eq!(session.tick(), None);
    }

    #[test]
    fn the_five_seconds_begin_when_the_end_comes_in_view_and_not_again_with_each_move() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        let deadline = session.deadline();
        time.advance(2.0);
        session.moved(at_the_end(0.91));
        assert_eq!(session.deadline(), deadline);
        time.advance(3.0);
        assert_eq!(session.moved(at_the_end(0.91)), FINISHES);
    }

    #[test]
    fn the_five_seconds_start_again_when_the_end_leaves_the_view() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        time.advance(3.0);
        // The reader goes up a page, and the end is out of view.
        session.moved(middle(0.5, 0.6));
        assert_eq!(session.deadline(), None);
        time.advance(1.0);
        session.moved(at_the_end(0.9));
        time.advance(4.9);
        assert_eq!(
            session.tick(),
            None,
            "the three seconds before do not count"
        );
        time.advance(0.1);
        assert_eq!(session.tick(), FINISHES);
    }

    #[test]
    fn a_move_after_the_five_seconds_finishes_with_no_tick_between() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        time.advance(6.0);
        assert_eq!(session.moved(at_the_end(0.91)), FINISHES);
        assert!(session.finished());
    }

    #[test]
    fn an_article_that_fits_in_one_screen_counts_from_the_opening_and_saves_nothing_before() {
        let time = Time::new();
        let mut session = time.session(None);
        // Nobody moved: the whole article is there, place 0, all of it seen.
        assert_eq!(session.shown(view(0.0, 1.0, true)), None);
        assert_eq!(session.kept(), None);
        assert!(session.deadline().is_some());
        time.advance(4.9);
        assert_eq!(session.tick(), None);
        time.advance(0.1);
        assert_eq!(session.tick(), FINISHES);
    }

    #[test]
    fn a_restore_that_lands_with_the_end_in_view_counts_too_but_writes_no_place() {
        let time = Time::new();
        let mut session = time.session(Some(place(0.95, 0.99)));
        assert_eq!(session.shown(at_the_end(0.95)), None);
        assert_eq!(session.kept(), Some(place(0.95, 0.99)));
        time.advance(5.0);
        assert_eq!(session.shown(at_the_end(0.95)), FINISHES);
    }

    #[test]
    fn space_or_the_key_of_the_next_page_at_the_end_finishes_at_once_and_is_spent() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        assert_eq!(session.key_at_end(false), KeyAtEnd::Swallowed(FINISHES));
        assert!(session.finished());
        assert_eq!(session.deadline(), None);
        // Once finished, it does nothing more there, and saves nothing.
        assert_eq!(session.key_at_end(false), KeyAtEnd::Swallowed(None));
        time.advance(60.0);
        assert_eq!(session.tick(), None);
    }

    #[test]
    fn the_key_is_the_pages_when_the_end_is_not_in_view_or_nothing_was_shown() {
        let time = Time::new();
        let mut session = time.session(None);
        assert_eq!(session.key_at_end(false), KeyAtEnd::Passes);
        session.moved(middle(0.4, 0.5));
        assert_eq!(session.key_at_end(false), KeyAtEnd::Passes);
        assert!(!session.finished());
        time.advance(1.0);
        session.moved(at_the_end(0.9));
        time.advance(1.0);
        session.moved(middle(0.8, 0.9));
        assert_eq!(session.key_at_end(false), KeyAtEnd::Passes);
        assert_eq!(session.kept(), Some(place(0.8, 0.9)));
    }

    #[test]
    fn a_finished_article_stays_finished_while_the_end_is_in_view_and_saves_nothing_more() {
        let time = Time::new();
        let mut session = time.session(Some(place(1.0, 1.0)));
        assert_eq!(session.moved(at_the_end(0.97)), None);
        assert!(session.finished());
        assert_eq!(session.kept(), Some(ReadingPlace::FINISHED));
    }

    #[test]
    fn going_back_into_the_text_lowers_what_was_seen_and_the_article_is_not_finished() {
        let time = Time::new();
        let mut session = time.session(Some(place(1.0, 1.0)));
        assert_eq!(session.moved(middle(0.6, 0.7)), saves(0.6, 0.7));
        assert!(!session.finished());
        time.advance(1.0);
        // The end comes back, and its five seconds count as for any article.
        assert_eq!(session.moved(at_the_end(0.9)), saves(0.9, SEEN_CAP));
        time.advance(5.0);
        assert_eq!(session.tick(), FINISHES);
    }

    #[test]
    fn going_back_from_a_finish_that_just_happened_lowers_it_too() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        time.advance(5.0);
        assert_eq!(session.tick(), FINISHES);
        time.advance(1.0);
        assert_eq!(session.moved(middle(0.3, 0.4)), saves(0.3, 0.4));
        assert!(!session.finished());
    }

    // --- A clock that goes back ---------------------------------------------------

    #[test]
    fn a_clock_that_goes_back_starts_the_five_seconds_again_and_never_finishes_early() {
        let time = Time::new();
        time.set(50.0);
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        time.set(10.0);
        assert_eq!(session.tick(), None);
        assert_eq!(session.deadline(), Some(Duration::from_secs(15)));
        time.set(14.9);
        assert_eq!(session.tick(), None);
        time.set(15.0);
        assert_eq!(session.tick(), FINISHES);
    }

    #[test]
    fn a_clock_that_goes_back_is_no_time_for_a_view_either() {
        let time = Time::new();
        time.set(50.0);
        let mut session = time.session(None);
        session.shown(at_the_end(0.9));
        time.set(10.0);
        assert_eq!(session.shown(at_the_end(0.9)), None);
        assert_eq!(session.moved(at_the_end(0.9)), saves(0.9, SEEN_CAP));
        assert!(!session.finished());
        time.set(15.0);
        assert_eq!(session.moved(at_the_end(0.9)), FINISHES);
    }

    #[test]
    fn a_clock_that_stands_still_never_finishes() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        for _ in 0..3 {
            assert_eq!(session.tick(), None);
        }
        assert!(!session.finished());
    }

    // --- What comes from the phone ------------------------------------------------

    #[test]
    fn a_place_that_comes_from_the_phone_is_taken_and_not_sent_back() {
        let time = Time::new();
        let mut session = time.session(Some(place(0.3, 0.4)));
        assert_eq!(
            session.adopt(Some(place(0.8, 0.8))),
            Some(place(0.8, 0.8)),
            "it is news, and the screen says what to do with it"
        );
        assert_eq!(session.kept(), Some(place(0.8, 0.8)));
        assert_eq!(session.resume_at(), 0.8);
        // The view says what the library holds: nothing is news.
        assert_eq!(session.moved(middle(0.8, 0.8)), None);
        // A move of the reader here is news, and it is theirs.
        assert_eq!(session.moved(middle(0.31, 0.41)), saves(0.31, 0.41));
    }

    #[test]
    fn what_is_adopted_and_was_kept_changes_nothing_and_leaves_the_five_seconds_alone() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        let deadline = session.deadline();
        time.advance(2.0);
        answer_all(&mut session);
        // Our own save, told back by the library.
        assert_eq!(session.adopt(Some(place(0.9, SEEN_CAP))), None);
        assert_eq!(session.deadline(), deadline);
        time.advance(3.0);
        assert_eq!(session.tick(), FINISHES);
    }

    #[test]
    fn an_article_finished_here_and_begun_again_on_the_phone_is_not_finished_again_under_the_reader(
    ) {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        time.advance(5.0);
        assert_eq!(session.tick(), FINISHES);
        answer_all(&mut session);
        // The phone begins it again. The end is still in view here.
        assert_eq!(session.adopt(Some(place(0.1, 0.1))), Some(place(0.1, 0.1)));
        assert!(!session.finished());
        assert_eq!(session.deadline(), None);
        time.advance(60.0);
        assert_eq!(session.tick(), None);
        assert_eq!(session.shown(at_the_end(0.1)), None);
        time.advance(60.0);
        assert_eq!(session.tick(), None);
        assert_eq!(session.kept(), Some(place(0.1, 0.1)));
        // The key is the reader's: that finishes it, now.
        assert_eq!(session.key_at_end(false), KeyAtEnd::Swallowed(FINISHES));
    }

    #[test]
    fn what_was_held_back_by_the_phone_counts_again_once_the_end_has_left_the_view() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        answer_all(&mut session);
        session.adopt(Some(place(0.1, 0.1)));
        time.advance(60.0);
        assert_eq!(session.tick(), None);
        session.moved(middle(0.5, 0.6));
        time.advance(1.0);
        session.moved(at_the_end(0.9));
        time.advance(5.0);
        assert_eq!(session.tick(), FINISHES);
    }

    #[test]
    fn a_phone_that_finishes_it_finishes_it_here() {
        let time = Time::new();
        let mut session = time.session(Some(place(0.3, 0.4)));
        assert_eq!(session.adopt(Some(place(1.0, 1.0))), Some(place(1.0, 1.0)));
        assert!(session.finished());
        assert_eq!(session.resume_at(), 1.0);
        assert_eq!(session.moved(at_the_end(0.97)), None);
        // And the reader going back is theirs.
        assert_eq!(session.moved(middle(0.5, 0.6)), saves(0.5, 0.6));
        assert!(!session.finished());
    }

    #[test]
    fn what_was_never_there_and_comes_from_the_phone_as_nothing_is_nothing() {
        let time = Time::new();
        let mut session = time.session(None);
        assert_eq!(session.adopt(None), None);
        assert_eq!(session.kept(), None);
        assert_eq!(session.adopt(Some(place(0.5, 0.5))), Some(place(0.5, 0.5)));
        assert_eq!(session.adopt(None), None, "no place to go to");
        assert_eq!(session.kept(), None);
        assert_eq!(session.resume_at(), 0.0);
    }

    // --- At most one place a second ------------------------------------------------

    #[test]
    fn a_place_that_comes_less_than_a_second_after_the_last_waits_its_turn_and_the_last_is_saved() {
        let time = Time::new();
        let mut session = time.session(None);
        assert_eq!(session.moved(middle(0.1, 0.2)), saves(0.1, 0.2));
        let sent = time.0.get();
        time.advance(0.3);
        assert_eq!(session.moved(middle(0.2, 0.3)), None);
        time.advance(0.3);
        assert_eq!(session.moved(middle(0.3, 0.4)), None);
        assert_eq!(
            session.kept(),
            Some(place(0.1, 0.2)),
            "the library has the first"
        );
        assert_eq!(session.deadline(), Some(sent + SAVE_EVERY));
        time.advance(0.3);
        assert_eq!(session.tick(), None, "0.9 of a second is not a second");
        time.advance(0.1);
        assert_eq!(
            session.tick(),
            saves(0.3, 0.4),
            "the last, and not the one before"
        );
        assert_eq!(session.kept(), Some(place(0.3, 0.4)));
        assert_eq!(session.deadline(), None);
        assert_eq!(session.tick(), None);
    }

    #[test]
    fn a_minute_of_leafing_saves_a_place_a_second_at_the_most_and_ends_on_the_last() {
        let time = Time::new();
        let mut session = time.session(None);
        let mut saved = Vec::new();
        for step in 0..600_u32 {
            let at = f64::from(step) / 1000.0;
            if let Some(Save::Place(place)) = session.moved(middle(at, at + 0.05)) {
                saved.push((time.0.get(), place));
            }
            time.advance(0.1);
            if let Some(Save::Place(place)) = session.tick() {
                saved.push((time.0.get(), place));
            }
        }
        assert!((50..=61).contains(&saved.len()), "{} saves", saved.len());
        for pair in saved.windows(2) {
            let apart = pair[1].0.saturating_sub(pair[0].0);
            assert!(apart.as_secs_f64() >= 0.9, "{pair:?}");
        }
        session.flush();
        let kept = session.kept().expect("a place");
        assert!((kept.place() - 0.599).abs() < 1e-9, "{kept:?}");
    }

    #[test]
    fn a_place_that_waits_is_forgotten_when_the_reader_comes_back_to_what_the_library_holds() {
        let time = Time::new();
        let mut session = time.session(None);
        assert_eq!(session.moved(middle(0.1, 0.2)), saves(0.1, 0.2));
        time.advance(0.3);
        assert_eq!(session.moved(middle(0.4, 0.5)), None);
        time.advance(0.1);
        assert_eq!(session.moved(middle(0.1, 0.2)), None);
        assert_eq!(session.deadline(), None, "nothing waits");
        time.advance(5.0);
        assert_eq!(session.tick(), None);
    }

    #[test]
    fn leaving_saves_the_place_that_waits_now_and_once() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(middle(0.1, 0.2));
        time.advance(0.2);
        assert_eq!(session.moved(middle(0.2, 0.3)), None);
        assert_eq!(session.flush(), saves(0.2, 0.3));
        assert_eq!(session.flush(), None);
        assert_eq!(session.tick(), None);
    }

    #[test]
    fn leaving_with_the_end_due_finishes_and_the_place_that_waited_is_not_saved_after_it() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        time.advance(0.5);
        assert_eq!(session.moved(at_the_end(0.91)), None);
        time.advance(5.0);
        assert_eq!(session.flush(), FINISHES);
        assert_eq!(session.flush(), None);
        assert_eq!(session.kept(), Some(ReadingPlace::FINISHED));
    }

    #[test]
    fn the_end_wins_over_a_place_that_waits_and_is_older() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        time.advance(0.4);
        assert_eq!(session.moved(at_the_end(0.91)), None);
        assert_eq!(session.key_at_end(false), KeyAtEnd::Swallowed(FINISHES));
        time.advance(5.0);
        assert_eq!(session.tick(), None, "the place that waited is gone");
        assert_eq!(session.kept(), Some(ReadingPlace::FINISHED));
    }

    #[test]
    fn the_end_and_marking_as_unread_do_not_wait_for_their_turn() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        time.advance(0.1);
        assert_eq!(session.key_at_end(false), KeyAtEnd::Swallowed(FINISHES));
        time.advance(0.1);
        assert_eq!(session.mark_unread(), saves(0.0, 0.0));
    }

    // --- Our own saves, told back --------------------------------------------------

    #[test]
    fn a_save_of_this_screen_told_back_while_the_next_is_out_does_not_stop_the_five_seconds() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        let deadline = session.deadline();
        time.advance(2.0);
        session.moved(at_the_end(0.92));
        // The first is told back: the library holds it, and it is not the kept.
        assert_eq!(session.adopt(Some(place(0.9, SEEN_CAP))), None);
        assert!(!session.answered(), "one more is out");
        assert!(
            session.answered(),
            "none is out, and the library changed: read it"
        );
        assert_eq!(session.adopt(Some(place(0.92, SEEN_CAP))), None);
        assert_eq!(session.deadline(), deadline);
        time.advance(3.0);
        assert_eq!(
            session.tick(),
            FINISHES,
            "the end finishes at the five seconds"
        );
    }

    #[test]
    fn a_change_of_the_library_with_a_place_waiting_is_not_taken_for_the_phones() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        answer_all(&mut session);
        time.advance(0.5);
        assert_eq!(session.moved(at_the_end(0.92)), None);
        // A star changed, and the library says the first place.
        assert_eq!(session.adopt(Some(place(0.9, SEEN_CAP))), None);
        time.advance(0.5);
        assert_eq!(session.tick(), saves(0.92, SEEN_CAP));
        assert!(session.answered(), "read the library again");
        assert_eq!(session.adopt(Some(place(0.92, SEEN_CAP))), None);
        time.advance(4.0);
        assert_eq!(session.tick(), FINISHES, "the five seconds went on");
    }

    #[test]
    fn the_phone_that_moves_while_nothing_is_out_is_news_even_after_saves() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(middle(0.1, 0.2));
        assert!(!session.answered(), "nothing changed meanwhile");
        assert_eq!(session.adopt(Some(place(0.8, 0.8))), Some(place(0.8, 0.8)));
    }

    #[test]
    fn answers_that_are_too_many_are_no_trouble() {
        let time = Time::new();
        let mut session = time.session(None);
        assert!(!session.answered());
        session.failed(None);
        session.moved(middle(0.1, 0.2));
        assert!(!session.answered());
        assert!(!session.answered());
        assert_eq!(session.adopt(Some(place(0.8, 0.8))), Some(place(0.8, 0.8)));
    }

    // --- A save that fails ---------------------------------------------------------

    #[test]
    fn an_end_that_fails_to_save_is_not_finished_and_counts_its_five_seconds_again() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.92));
        time.advance(5.0);
        assert_eq!(session.tick(), FINISHES);
        // The core fails it: the library holds the place of before.
        session.failed(Some(place(0.92, SEEN_CAP)));
        assert!(!session.finished());
        assert_eq!(session.kept(), Some(place(0.92, SEEN_CAP)));
        assert_eq!(session.deadline(), Some(time.0.get() + FINISH_AFTER));
        time.advance(4.9);
        assert_eq!(session.tick(), None);
        time.advance(0.1);
        assert_eq!(session.tick(), FINISHES, "and it asks again");
    }

    #[test]
    fn a_failed_end_does_not_hold_back_the_five_seconds_as_the_phone_does() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.92));
        time.advance(5.0);
        session.tick();
        session.failed(Some(place(0.92, SEEN_CAP)));
        time.advance(5.0);
        assert_eq!(session.shown(at_the_end(0.92)), FINISHES);
    }

    #[test]
    fn a_place_that_fails_to_save_waits_its_turn_and_is_asked_again() {
        let time = Time::new();
        let mut session = time.session(None);
        assert_eq!(session.moved(middle(0.3, 0.4)), saves(0.3, 0.4));
        let sent = time.0.get();
        session.failed(None);
        assert_eq!(session.kept(), None);
        assert_eq!(session.deadline(), Some(sent + SAVE_EVERY));
        time.advance(1.0);
        assert_eq!(session.tick(), saves(0.3, 0.4));
    }

    #[test]
    fn a_failed_place_that_the_library_holds_anyway_is_not_asked_again() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(middle(0.3, 0.4));
        session.failed(Some(place(0.3, 0.4)));
        assert_eq!(session.deadline(), None);
    }

    // --- A key that repeats --------------------------------------------------------

    #[test]
    fn a_key_that_repeats_at_the_end_is_spent_and_does_not_finish() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        assert_eq!(session.key_at_end(true), KeyAtEnd::Swallowed(None));
        assert!(!session.finished());
        assert_eq!(session.key_at_end(true), KeyAtEnd::Swallowed(None));
        assert_eq!(session.key_at_end(false), KeyAtEnd::Swallowed(FINISHES));
        // Away from the end it is the page's, held or not.
        let mut session = time.session(None);
        session.moved(middle(0.4, 0.5));
        assert_eq!(session.key_at_end(true), KeyAtEnd::Passes);
    }

    // --- The window that is not in use ---------------------------------------------

    #[test]
    fn the_five_seconds_do_not_run_while_the_window_is_not_the_one_in_use() {
        let time = Time::new();
        let mut session = time.session(None);
        // A short article, all in view from the opening.
        assert_eq!(session.shown(view(0.0, 1.0, true)), None);
        time.advance(3.0);
        assert_eq!(session.pause(), None);
        assert_eq!(session.deadline(), None);
        time.advance(3_600.0);
        assert_eq!(session.tick(), None);
        assert!(!session.finished());
        session.resume();
        assert_eq!(
            session.deadline(),
            Some(time.0.get() + Duration::from_secs(2))
        );
        time.advance(1.9);
        assert_eq!(
            session.tick(),
            None,
            "three seconds were before, two are left"
        );
        time.advance(0.1);
        assert_eq!(session.tick(), FINISHES);
    }

    #[test]
    fn a_window_that_opens_in_the_background_counts_from_the_moment_it_is_used() {
        let time = Time::new();
        let mut session = time.session(None);
        assert_eq!(session.pause(), None);
        assert_eq!(session.shown(view(0.0, 1.0, true)), None);
        time.advance(600.0);
        assert_eq!(session.tick(), None);
        session.resume();
        time.advance(4.9);
        assert_eq!(session.tick(), None);
        time.advance(0.1);
        assert_eq!(session.tick(), FINISHES);
    }

    #[test]
    fn a_window_that_stops_being_used_saves_what_is_due_and_what_waits() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(middle(0.1, 0.2));
        time.advance(0.2);
        session.moved(middle(0.2, 0.3));
        assert_eq!(session.pause(), saves(0.2, 0.3));
        assert_eq!(session.pause(), None, "it is stopped already");
        // The end that was due when the window went away is not lost either.
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        time.advance(6.0);
        assert_eq!(session.pause(), FINISHES);
    }

    #[test]
    fn resuming_a_window_that_was_not_paused_changes_nothing() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        let deadline = session.deadline();
        time.advance(2.0);
        session.resume();
        assert_eq!(session.deadline(), deadline);
    }

    #[test]
    fn a_clock_that_goes_back_does_not_hold_the_places_back() {
        let time = Time::new();
        time.set(50.0);
        let mut session = time.session(None);
        session.moved(middle(0.1, 0.2));
        time.set(10.0);
        assert_eq!(session.moved(middle(0.2, 0.3)), saves(0.2, 0.3));
    }

    // --- Mark as unread -----------------------------------------------------------

    #[test]
    fn marking_as_unread_saves_a_start_with_nothing_seen_and_ends_finished() {
        let time = Time::new();
        let mut session = time.session(Some(place(1.0, 1.0)));
        assert_eq!(session.mark_unread(), saves(0.0, 0.0));
        assert!(!session.finished());
        assert_eq!(session.kept(), Some(ReadingPlace::UNREAD));
        assert_eq!(session.resume_at(), 0.0);
        assert_eq!(session.mark_unread(), None, "it is so already");
    }

    #[test]
    fn marking_as_unread_with_the_end_in_view_does_not_finish_it_again_by_itself() {
        let time = Time::new();
        let mut session = time.session(None);
        session.moved(at_the_end(0.9));
        assert_eq!(session.mark_unread(), saves(0.0, 0.0));
        assert_eq!(session.deadline(), None);
        time.advance(60.0);
        assert_eq!(session.tick(), None);
        assert!(!session.finished());
    }

    // --- The minutes -------------------------------------------------------------

    fn minutes(seen: f64, words: u32) -> Option<u32> {
        minutes_left(seen, words).map(NonZeroU32::get)
    }

    #[test]
    fn the_minutes_left_are_the_words_not_seen_at_238_a_minute_rounded_and_one_at_least() {
        // At the start, the whole article: "5 min read".
        assert_eq!(minutes(0.0, 1190), Some(5));
        // On the way: 714 words are left, three minutes.
        assert_eq!(minutes(0.4, 1190), Some(3));
        // 595 words are left: two and a half minutes round up.
        assert_eq!(minutes(0.5, 1190), Some(3));
        assert_eq!(minutes(0.9, 1190), Some(1));
        // One word left is a minute, and so is a part of one.
        assert_eq!(minutes(0.99, 100), Some(1));
        assert_eq!(minutes(0.0, 10), Some(1));
        assert_eq!(minutes(0.0, 1), Some(1));
    }

    #[test]
    fn nothing_is_left_when_all_was_seen_or_there_are_no_words() {
        assert_eq!(minutes(1.0, 1190), None);
        assert_eq!(minutes(0.0, 0), None);
        assert_eq!(minutes(0.5, 0), None);
    }

    #[test]
    fn the_minutes_left_are_the_ceiling_of_the_words_left_as_the_row_of_the_list_has_them() {
        // 1,000 words and 0.0004 seen: 999.6 words left, and 1,000 are counted.
        assert_eq!(minutes(0.0004, 1000), minutes(0.0, 1000));
        // 100 words and 0.995 seen: half a word is a word.
        assert_eq!(minutes(0.995, 100), Some(1));
        // The most there is: no overflow.
        assert!(minutes(0.0, u32::MAX).is_some());
    }

    #[test]
    fn a_number_that_is_not_a_share_is_the_nearest_end_and_nan_is_the_start() {
        assert_eq!(minutes(-0.5, 1190), minutes(0.0, 1190));
        assert_eq!(minutes(1.5, 1190), None);
        assert_eq!(minutes(f64::NAN, 1190), minutes(0.0, 1190));
        assert_eq!(minutes(f64::INFINITY, 1190), None);
        assert_eq!(minutes(f64::NEG_INFINITY, 1190), minutes(0.0, 1190));
    }

    // --- The clock of the program --------------------------------------------------

    #[test]
    fn the_clock_of_the_program_goes_on_and_does_not_go_back() {
        let clock = MonotonicClock::new();
        let first = clock.now();
        let mut last = first;
        // It goes on: it has a resolution of nanoseconds, so a state that
        // comes without waiting for a time of ours.
        for _ in 0..100_000_000_u32 {
            let now = clock.now();
            assert!(now >= last);
            last = now;
            if now > first {
                return;
            }
            std::hint::spin_loop();
        }
        panic!("the clock did not move");
    }
}
