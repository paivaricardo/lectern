// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tour over libraries of a thousand and of twenty thousand articles: how
//! long the whole window, with the real core and the fake Instapaper, holds
//! the main loop in each thing a person does.
//!
//! The measure is the longest time the loop went without running a timer that
//! asks to run every 2 ms. It is printed, in a line that begins with
//! `TAR-077 sizes`, and not asserted: the number is the machine's as much as the
//! app's, and `plans/TAR-077-b.md` keeps the table of one run.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use super::*;
use crate::testing::display::{hold, run_for, settle_at_most, type_char};

/// Watches the GTK thread: the longest time the loop went without running a
/// timer of 2 ms is the longest time something held it.
struct Stalls {
    worst: Rc<Cell<Duration>>,
    source: Option<glib::SourceId>,
}

impl Stalls {
    fn watch() -> Self {
        let last = Rc::new(Cell::new(Instant::now()));
        let worst = Rc::new(Cell::new(Duration::ZERO));
        let source = glib::timeout_add_local(Duration::from_millis(2), {
            let (last, worst) = (last.clone(), worst.clone());
            move || {
                worst.set(worst.get().max(last.get().elapsed()));
                last.set(Instant::now());
                glib::ControlFlow::Continue
            }
        });
        Self {
            worst,
            source: Some(source),
        }
    }

    /// The longest stall since the last call, and the watch starts again.
    fn take(&self) -> Duration {
        self.worst.replace(Duration::ZERO)
    }
}

impl Drop for Stalls {
    fn drop(&mut self) {
        if let Some(source) = self.source.take() {
            source.remove();
        }
    }
}

/// What a run measured: the longest stall in each thing, and how long the
/// whole thing took.
#[derive(Default)]
struct Measures {
    lines: Vec<(&'static str, Duration, Duration)>,
}

impl Measures {
    fn note(&mut self, what: &'static str, stall: Duration, took: Duration) {
        self.lines.push((what, stall, took));
    }

    fn print(&self, articles: usize) {
        for (what, stall, took) in &self.lines {
            eprintln!(
                "TAR-077 sizes | {articles} | {what} | longest hold {} ms | took {} ms",
                stall.as_millis(),
                took.as_millis()
            );
        }
    }
}

/// A made-up library: `count` articles saved on the server, one a minute, the
/// newest called "Article {count}".
fn made_up(fake: &FakeInstapaper, count: usize) {
    let start = fake.now();
    for number in 1..=count {
        let at = start - Duration::from_secs(60 * (u64::try_from(count - number).unwrap() + 1));
        fake.add_bookmark(
            NewBookmark::url(format!("https://example.org/article-{number}"))
                .title(format!("Article {number}"))
                .saved_at(at),
        );
    }
}

/// The list of the window, and the scroller around its rows.
fn scroller_of(tour: &Tour) -> gtk::ScrolledWindow {
    find_descendant_by_type::<gtk::ScrolledWindow>(&tour.list()).expect("the scroller of the list")
}

/// Runs `what`, and says the longest time it held the loop and how long it
/// took. The watch lives only as long as `what`: its timer leaves the loop
/// never quiet, which is what `settle` waits for.
fn watched<T>(what: impl FnOnce() -> T) -> (T, Duration, Duration) {
    run_for(Duration::from_millis(50));
    let stalls = Stalls::watch();
    let started = Instant::now();
    let result = what();
    (result, stalls.take(), started.elapsed())
}

fn measure(count: usize) {
    let mut measures = Measures::default();
    let world = World::new();
    made_up(&world.fake, count);
    let tour = Tour::on(
        world,
        super::super::restore::tests::settings_in_memory(),
        Network::Online,
    );
    tour.network(true);

    // The first sync brings everything in: the person connected at the
    // start, and it is the biggest pull there is.
    let ((), stall, took) = watched(|| {
        tour.connect(FakeInstapaper::TOKEN);
        tour.wait("the first sync", |it| it.synced() && it.idle());
    });
    measures.note("the first sync", stall, took);
    tour.close_preferences();
    settle_at_most(Duration::from_secs(3));

    // Close and open: the first frame of a library of this size.
    let (tour, stall, took) = watched(|| {
        let tour = tour.close_and_open();
        tour.wait("the first rows", |it| !it.titles().is_empty());
        tour
    });
    tour.network(true);
    measures.note("the first frame after the open", stall, took);
    assert_eq!(
        tour.titles()[0],
        format!("Article {count}"),
        "the newest first"
    );

    // The scroll: down by a screen at a time, 60 screens or the end.
    tour.shell.model().list.emit(list::Input::Focus);
    let adjustment = scroller_of(&tour).vadjustment();
    let ((), stall, took) = watched(|| {
        for _ in 0..60 {
            let value = adjustment.value() + adjustment.page_size();
            adjustment.set_value(value.min(adjustment.upper()));
            run_for(Duration::from_millis(20));
        }
    });
    measures.note("the scroll, 60 screens", stall, took);
    adjustment.set_value(0.0);
    run_for(Duration::from_millis(300));

    // J held down: the selection goes down a row for each repeat of the key.
    let ((), stall, took) = watched(|| hold(Key::j, ModifierType::empty(), 60));
    measures.note("J held down, 60 repeats", stall, took);
    eprintln!("J: open {:?} of {count}", tour.open());

    // The search: Ctrl+F, and the number of an article, a key at a time.
    let wanted = format!("{}", count / 2);
    let ((), stall, took) = watched(|| {
        press(Key::f, ModifierType::CONTROL_MASK);
        for character in wanted.chars() {
            type_char(character);
            run_for(Duration::from_millis(50));
        }
        tour.wait("the result", |it| {
            let titles = it.titles();
            !titles.is_empty() && titles.iter().all(|title| title.contains(&wanted))
        });
    });
    measures.note("the search", stall, took);
    eprintln!(
        "search {wanted:?}: {} results on screen: {:?}",
        tour.titles().len(),
        tour.titles().first()
    );
    press(Key::Escape, ModifierType::empty());
    press(Key::Escape, ModifierType::empty());
    run_for(Duration::from_millis(300));

    // End: the last article, with every page of the list held after it.
    tour.shell.model().list.emit(list::Input::Focus);
    let ((), stall, took) = watched(|| {
        press(Key::End, ModifierType::empty());
        tour.wait("the last article", |it| {
            it.titles().iter().any(|title| title == "Article 1")
        });
    });
    measures.note("End, to the oldest article", stall, took);

    // A sync that brings 200, with every page held: the phone saved 200
    // articles, and the list reloads what it holds.
    for number in 1..=200 {
        tour.world.fake.add_bookmark(
            NewBookmark::url(format!("https://example.org/phone-{number}"))
                .title(format!("Phone {number}")),
        );
    }
    let before = tour.pulls();
    let ((), stall, took) = watched(|| {
        press(Key::r, ModifierType::CONTROL_MASK);
        tour.wait("the pull", |it| it.pulls() > before && it.idle());
        tour.wait("the cycle to end", Tour::idle);
        run_for(Duration::from_millis(500));
    });
    measures.note("a sync that brings 200", stall, took);
    let after = (count + 200).to_string();
    tour.wait("the count of the sidebar", |it| {
        it.counts_on_screen()
            .get(1)
            .is_some_and(|shown| shown.replace([',', '.'], "") == after)
    });

    measures.print(count);
}

#[gtk::test]
fn a_thousand_articles() {
    measure(1_000);
}

/// Twenty thousand take 36 s: 20,000 bookmarks on the fake server and the pull
/// that brings them in are most of it. Run it by hand:
/// `make test TEST_ARGS='-p lectern-gtk window::tour_tests::sizes -- --ignored'`.
#[gtk::test]
#[ignore = "36 s: the 20,000 articles of the fake server and their pull; run by hand"]
fn twenty_thousand_articles() {
    measure(20_000);
}
