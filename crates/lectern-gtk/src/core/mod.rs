// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The link between the screens and the core's facade (TAR-060), and what
//! every list and every search shares so that no screen writes it again.
//!
//! - [`backend`]: the runtime of the core and the [`AppCore`] it opens; the
//!   app starts it once, before the first window.
//! - [`words`]: the one place where a [`FacadeError`] becomes a sentence the
//!   person reads. A screen never writes its own.
//! - [`latest`]: "only the last answer counts", for a search and for anything
//!   else that asks again before the answer comes.
//! - [`listing`]: a list that keeps itself true, which is [`rows`], [`latest`]
//!   and the rules of the four fixes of the review of the facade, together.
//! - [`rows`]: what a list holds ([`rows::Held`]) and how it asks for the rows
//!   that changed ([`rows::Refresh`]): one question at a time, with no old
//!   answer put over a newer one.
//!
//! How a screen asks and listens, in one place: `src/example/mod.rs`. Nothing
//! here may name a widget: the screens turn these values into widgets, and the
//! tests of this folder run without a display.

pub mod backend;
pub mod latest;
pub mod listing;
pub mod rows;
pub mod words;

pub use lectern_core::facade::{AppCore, FacadeError};

use std::future::Future;

use lectern_core::facade::Event;
use relm4::gtk::glib;
use relm4::{Component, ComponentSender};

/// Hands every event of the core to the screen as one of its own inputs, for as
/// long as the screen lives. The first event of a subscription is `Reload`:
/// the screen loads what it shows by the same code that handles every later
/// reload. It does not wait.
pub fn listen<C: Component>(
    core: &AppCore,
    sender: &ComponentSender<C>,
    wrap: impl Fn(Event) -> C::Input + 'static,
) {
    let mut events = core.subscribe();
    let input = sender.input_sender().clone();
    relm4::spawn_local(async move {
        while let Some(event) = events.next().await {
            if input.send(wrap(event)).is_err() {
                // The screen is gone.
                break;
            }
        }
    });
}

/// Waits for the answer of the core, on the GTK thread, and hands it to the
/// screen as an input. The work of the core is already running on its own
/// runtime when the method returns: the future only awaits, and the thread of
/// GTK never blocks.
///
/// The answer is waited for to the end, also after the screen is gone, when
/// nobody hears it. For a question that must stop when the person gives it up
/// (a connection, when the dialog closes), use [`ask_while_wanted`].
pub fn ask<C: Component>(
    sender: &ComponentSender<C>,
    answer: impl Future<Output = C::Input> + 'static,
) {
    let input = sender.input_sender().clone();
    relm4::spawn_local(async move {
        let _ = input.send(answer.await);
    });
}

/// The same as [`ask`], for as long as the [`Wanted`] that it returns is held:
/// the screen keeps it in its model, and dropping it (the dialog closed, a new
/// question took its place, the screen is gone) gives the answer up. With an
/// `Attempt` of the core in `answer`, the work itself stops there.
pub fn ask_while_wanted<C: Component>(
    sender: &ComponentSender<C>,
    answer: impl Future<Output = C::Input> + 'static,
) -> Wanted {
    let input = sender.input_sender().clone();
    Wanted::new(async move {
        let _ = input.send(answer.await);
    })
}

/// An answer that somebody still wants (see [`ask_while_wanted`]).
#[derive(Debug)]
#[must_use = "dropping it gives the answer up"]
pub struct Wanted(glib::JoinHandle<()>);

impl Wanted {
    fn new(waiting: impl Future<Output = ()> + 'static) -> Self {
        Self(relm4::spawn_local(waiting))
    }
}

impl Drop for Wanted {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    /// Says when it is dropped, as the `Attempt` of the core stops its work.
    struct Work(Rc<Cell<bool>>);

    impl Drop for Work {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }

    #[test]
    fn an_answer_that_nobody_wants_any_more_stops_the_work_at_once() {
        let context = glib::MainContext::new();
        context
            .with_thread_default(|| {
                let stopped = Rc::new(Cell::new(false));
                let heard = Rc::new(Cell::new(false));
                let (work, told) = (Work(Rc::clone(&stopped)), Rc::clone(&heard));
                let wanted = Wanted::new(async move {
                    let _work = work;
                    glib::timeout_future(std::time::Duration::from_millis(20)).await;
                    told.set(true);
                });
                context.iteration(false);
                assert!(!stopped.get(), "it waits while it is wanted");

                drop(wanted);

                assert!(stopped.get());
                context.block_on(glib::timeout_future(std::time::Duration::from_millis(40)));
                assert!(!heard.get(), "and nobody is told");
            })
            .expect("a context of this thread");
    }
}
