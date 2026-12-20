// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What changed, in the order it changed: the stream that every screen
//! subscribes to, so that a list reloads only what it must.
//!
//! # The protocol
//!
//! 1. A screen calls `Core::subscribe()`, which does not wait, and gets an
//!    [`Events`].
//! 2. The first event it reads is always [`Event::Reload`]: read everything
//!    you show, as of now. Whatever changed before the subscription is in what
//!    is read; whatever changes after it is in the events that follow.
//! 3. The screen goes on reading [`Events::next`]. Each event says what
//!    changed, not what to show.
//! 4. A screen that does not read for a while, and so lags behind the
//!    stream, finds [`Event::Reload`] where the missed events were, and
//!    **nothing older after it**: the subscription jumps to the end of the
//!    stream, so what it reads next happened after the `Reload`, and the
//!    reload it makes reads at least that. The stream never loses an event
//!    without saying so.
//! 5. `None` is the end: the core is closed.
//!
//! Events are about the library and the state of the core, never about a
//! screen. A command answers its caller, and the events tell everyone else
//! (including the caller's other windows) what it did: a screen does not
//! change its own list from the answer of its command, but from the event.

use std::sync::{Mutex, PoisonError};

use tokio::sync::broadcast;

use super::notice::Notice;
use super::state::{Problem, Status, SyncSummary};
use super::undo::{UndoId, UndoKind};
use crate::library::types::ItemId;

/// How many events a screen may leave unread before it is told to reload.
const CAPACITY: usize = 256;

/// What changed among the articles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Articles {
    /// These articles changed (in any field: place, favorite, tags, title,
    /// progress, text) or came new: ask for them again by `Core::rows`, and
    /// show them in the lists they belong to ([`Row::belongs_to`](super::row::Row)).
    Changed { items: Vec<ItemId> },
    /// These articles are gone from the library (deleted here or on
    /// Instapaper, or merged into another one).
    Removed { items: Vec<ItemId> },
    /// Some articles changed, and nobody listed them: a pull is bringing many.
    /// Ask for the page of the list again; do not reload the sidebar's counts
    /// more than once a second.
    Unknown,
}

/// What the cycle that syncs with Instapaper is doing, as an event.
///
/// **Every `Started` has exactly one `Ended` or `Failed` after it**, whatever
/// happens to the cycle: one that is stopped (the network went away, an
/// account command, closing) ends with `Ended` and [`SyncSummary::interrupted`],
/// and one whose task panics ends with `Failed`. A screen that shows a spinner
/// between the two never shows it for ever.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncEvent {
    /// A cycle began, asked for or periodic.
    Started,
    /// A cycle ended; what it did, and what stopped it, if anything did.
    Ended(SyncSummary),
    /// A cycle that panicked, or that could not say what it did.
    Failed(Problem),
}

/// What came of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Came {
    /// The text of the article, which was not in the library: the row has
    /// words now (its footer changes), and `Core::text` answers it without
    /// the network. The title and the author of an article of the user's own
    /// may change with it, for they are taken from the page that was read: a
    /// screen that shows them reads the row again, not only the footer.
    Text,
    /// Images of the text, which were not in the cache: the reader asks
    /// `Core::image` again for the ones that were missing. It does not ask for
    /// the text again, which has not changed.
    Images,
}

impl From<crate::sync::prefetch::Arrival> for Came {
    fn from(arrival: crate::sync::prefetch::Arrival) -> Self {
        match arrival {
            crate::sync::prefetch::Arrival::Text => Self::Text,
            crate::sync::prefetch::Arrival::Images => Self::Images,
        }
    }
}

/// What changed in the core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Read everything again. The first event of every subscription, and the
    /// one that stands for the events a slow reader missed.
    Reload,
    Articles(Articles),
    /// The list of folders, or one of them (title, order, residence), changed.
    Folders,
    /// The list of tags, or one of them, changed.
    Tags,
    /// Something of this article came that was not in the library: its text,
    /// or images of it. Sent only when something new did, so a download that
    /// finds everything there says nothing, and no screen that answers it with
    /// a read of the same article goes round in a circle.
    Downloaded {
        item: ItemId,
        came: Came,
    },
    /// The state of the sync changed: account, network, activity or problem.
    Status(Status),
    Sync(SyncEvent),
    /// Something the user should know, found by a cycle.
    Notice(Notice),
    /// What Ctrl+Z would undo now; `None` when there is nothing.
    Undo(Option<UndoKind>),
    /// The entry can no longer be undone, which a toast offering it hides.
    UndoGone(UndoId),
    /// The settings changed (the interval of the periodic sync).
    Settings,
    /// The reading settings changed (`ReaderDoor::change_reader_settings`), or
    /// the list of fonts did (a font added, imported, removed or brought
    /// back): the reader makes its sheet again.
    ReaderSettingsChanged,
    /// A place of reading was saved (`ReaderDoor::save_reading_place`), after
    /// the `Articles::Changed` of the same article.
    ReadingPlaceSaved {
        item: ItemId,
    },
}

/// The sender of the events, held by the core.
#[derive(Debug)]
pub struct Hub {
    sender: Mutex<Option<broadcast::Sender<Event>>>,
}

impl Hub {
    pub fn new() -> Self {
        Self {
            sender: Mutex::new(Some(broadcast::channel(CAPACITY).0)),
        }
    }

    /// Tells every subscriber. Nobody listening is not an error.
    pub fn publish(&self, event: Event) {
        let sender = self.sender.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(sender) = sender.as_ref() {
            // `Err` is no receiver at all.
            let _ = sender.send(event);
        }
    }

    /// A new subscription, whose first event is [`Event::Reload`]. After
    /// [`close`](Self::close) it ends at once.
    pub fn subscribe(&self) -> Events {
        let sender = self.sender.lock().unwrap_or_else(PoisonError::into_inner);
        Events {
            receiver: sender.as_ref().map(broadcast::Sender::subscribe),
            first: true,
        }
    }

    /// Ends every stream, after the events already sent.
    pub fn close(&self) {
        let mut sender = self.sender.lock().unwrap_or_else(PoisonError::into_inner);
        sender.take();
    }
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

/// A subscription: what changed since [`Core::subscribe`](super::door::Door::subscribe).
#[derive(Debug)]
pub struct Events {
    /// `None` when the core was already closed at the subscription.
    receiver: Option<broadcast::Receiver<Event>>,
    first: bool,
}

impl Events {
    /// The next event, waiting for it; `None` when the core is closed and
    /// every event was read.
    ///
    /// Safe to drop while it waits (a screen that closes), and to call from
    /// any executor, the one of GLib included.
    pub async fn next(&mut self) -> Option<Event> {
        if self.first {
            self.first = false;
            return Some(Event::Reload);
        }
        let receiver = self.receiver.as_mut()?;
        match receiver.recv().await {
            Ok(event) => Some(event),
            // The missed events are the reason to reload, and the ones that
            // are still in the stream are older than the reload: the
            // subscription goes to the end, and what it reads next is newer.
            Err(broadcast::error::RecvError::Lagged(_)) => {
                *receiver = receiver.resubscribe();
                Some(Event::Reload)
            }
            Err(broadcast::error::RecvError::Closed) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::*;

    async fn next(events: &mut Events) -> Option<Event> {
        timeout(Duration::from_secs(5), events.next())
            .await
            .expect("an event or the end, in time")
    }

    #[tokio::test]
    async fn the_first_event_of_a_subscription_is_a_reload() {
        let hub = Hub::new();
        hub.publish(Event::Folders);
        let mut events = hub.subscribe();
        assert_eq!(next(&mut events).await, Some(Event::Reload));
        hub.publish(Event::Tags);
        assert_eq!(next(&mut events).await, Some(Event::Tags));
    }

    #[tokio::test]
    async fn what_is_published_after_the_subscription_arrives_in_order() {
        let hub = Hub::new();
        let mut first = hub.subscribe();
        let mut second = hub.subscribe();
        let sent = [
            Event::Folders,
            Event::Downloaded {
                item: ItemId(3),
                came: Came::Text,
            },
            Event::Articles(Articles::Unknown),
        ];
        for event in sent.clone() {
            hub.publish(event);
        }
        for events in [&mut first, &mut second] {
            assert_eq!(next(events).await, Some(Event::Reload));
            for event in &sent {
                assert_eq!(next(events).await.as_ref(), Some(event));
            }
        }
    }

    #[tokio::test]
    async fn a_reader_that_lagged_is_told_to_reload_and_goes_on() {
        let hub = Hub::new();
        let mut events = hub.subscribe();
        assert_eq!(next(&mut events).await, Some(Event::Reload));
        for n in 0..i64::try_from(CAPACITY).expect("a small number") + 10 {
            hub.publish(Event::Downloaded {
                item: ItemId(n),
                came: Came::Images,
            });
        }
        hub.publish(Event::Tags);
        assert_eq!(next(&mut events).await, Some(Event::Reload));
        // Nothing older comes after the reload: the subscription went to the
        // end of the stream.
        assert!(
            timeout(Duration::from_millis(50), events.next())
                .await
                .is_err(),
            "an event older than the reload came after it"
        );
        hub.publish(Event::Folders);
        assert_eq!(next(&mut events).await, Some(Event::Folders));
    }

    #[tokio::test]
    async fn closing_ends_the_streams_after_what_was_sent() {
        let hub = Hub::new();
        let mut events = hub.subscribe();
        assert_eq!(next(&mut events).await, Some(Event::Reload));
        hub.publish(Event::Folders);
        hub.close();
        assert_eq!(next(&mut events).await, Some(Event::Folders));
        assert_eq!(next(&mut events).await, None);
        assert_eq!(next(&mut events).await, None);
        // Publishing after the end is harmless.
        hub.publish(Event::Tags);
    }

    #[tokio::test]
    async fn a_subscription_to_a_closed_core_says_reload_and_ends() {
        let hub = Hub::new();
        hub.close();
        let mut events = hub.subscribe();
        assert_eq!(next(&mut events).await, Some(Event::Reload));
        assert_eq!(next(&mut events).await, None);
    }

    #[tokio::test]
    async fn publishing_with_nobody_listening_is_harmless() {
        let hub = Hub::new();
        hub.publish(Event::Folders);
        let mut events = hub.subscribe();
        drop(hub);
        assert_eq!(next(&mut events).await, Some(Event::Reload));
        assert_eq!(next(&mut events).await, None);
    }

    #[test]
    fn events_cross_threads() {
        fn is_send_and_sync<T: Send + Sync + 'static>() {}
        is_send_and_sync::<Event>();
        is_send_and_sync::<Events>();
        is_send_and_sync::<Hub>();
    }
}
