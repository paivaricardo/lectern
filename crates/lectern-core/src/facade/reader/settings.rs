// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The reading settings and the hint of Zen mode, in the core. Written by
//! TAR-093 (`reader/store.rs` reads and writes the keys of
//! `reader/settings.rs`; this file runs them on the library). The promises
//! are in [`ReaderDoor`](super::ReaderDoor).
//!
//! The command is made as every one of the library side is: `Core::command`
//! of `items.rs` takes its place in the queue of the articles and publishes
//! [`Event::ReaderSettingsChanged`](crate::facade::Event::ReaderSettingsChanged)
//! once the transaction is committed.

use crate::facade::app::Core;
use crate::facade::task::{Attempt, Task};
use crate::facade::Event;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::reader::settings::ReaderSettings;
use crate::reader::store;
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn reader_settings(&self) -> Attempt<ReaderSettings> {
        self.read(store::read)
    }

    /// Reads the settings, lets `change` change them and writes what it left,
    /// in one transaction of the queue of the library, and says
    /// [`Event::ReaderSettingsChanged`] once it is committed, only if a key
    /// changed. The answer is what is stored now.
    pub(super) fn change_reader_settings(
        &self,
        change: Box<dyn FnOnce(&mut ReaderSettings) + Send>,
    ) -> Task<ReaderSettings> {
        self.command(
            move |transaction, _| store::change(transaction, change),
            |core, (stored, changed)| {
                if !changed.is_empty() {
                    core.publish(Event::ReaderSettingsChanged);
                }
                stored
            },
        )
    }

    pub(super) fn zen_hint_seen(&self) -> Attempt<bool> {
        self.read(store::zen_hint_seen)
    }

    pub(super) fn mark_zen_hint_seen(&self) -> Task<()> {
        self.command(
            |transaction, _| store::mark_zen_hint_seen(transaction),
            |_, ()| (),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::time::Duration;

    use tokio::time::timeout;

    use crate::facade::testing::test_core;
    use crate::facade::Events;
    use crate::library::settings::SyncInterval;
    use crate::reader::settings::{Background, Layout, ReaderSettings, TextSize};

    use super::*;

    type TestResult = Result<(), Box<dyn Error>>;

    /// The next event, in time.
    async fn next(events: &mut Events) -> Option<Event> {
        timeout(Duration::from_secs(10), events.next())
            .await
            .expect("an event")
    }

    #[tokio::test]
    async fn the_first_answer_is_the_defaults() -> TestResult {
        let (core, _fake) = test_core().await;
        assert_eq!(core.reader_settings().await?, ReaderSettings::default());
        assert!(!core.zen_hint_seen().await?);
        Ok(())
    }

    #[tokio::test]
    async fn what_is_set_is_what_is_read_and_it_says_so_once() -> TestResult {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(next(&mut events).await, Some(Event::Reload));

        let settings = ReaderSettings {
            background: Background::Black,
            layout: Layout::Paged,
            ..ReaderSettings::default()
        };
        let wanted = settings.clone();
        core.change_reader_settings(Box::new(move |stored| *stored = wanted))
            .await?;
        assert_eq!(core.reader_settings().await?, settings);
        assert_eq!(next(&mut events).await, Some(Event::ReaderSettingsChanged));

        // The same again is no change: no event. The next one in the stream is
        // the one of a command that follows (events keep their order).
        let wanted = settings.clone();
        core.change_reader_settings(Box::new(move |stored| *stored = wanted))
            .await?;
        core.set_sync_interval(SyncInterval::Day).await?;
        assert_eq!(next(&mut events).await, Some(Event::Settings));
        Ok(())
    }

    #[tokio::test]
    async fn two_quick_presses_make_two_steps() -> TestResult {
        let (core, _fake) = test_core().await;
        // Two presses of Ctrl+=, the second asked before the first is stored:
        // each is made on what the one before left, not on what a screen read.
        let first = core.change_reader_settings(Box::new(|settings| {
            settings.size = settings.size.up().expect("a size above");
        }));
        let second = core.change_reader_settings(Box::new(|settings| {
            settings.size = settings.size.up().expect("a size above");
        }));
        let (first, second) = (first.await?, second.await?);
        assert_eq!(first.size.percent(), 110);
        assert_eq!(second.size.percent(), 120);
        assert_eq!(core.reader_settings().await?.size.percent(), 120);
        Ok(())
    }

    #[tokio::test]
    async fn two_screens_that_change_two_settings_keep_both() -> TestResult {
        let (core, _fake) = test_core().await;
        // The popover and the page of Preferences, each with an old reading of
        // the settings in its hand, change one setting each, asked together:
        // neither gives the other's back as it was.
        let old = core.reader_settings().await?;
        let popover = core.change_reader_settings(Box::new(|settings| {
            settings.background = Background::Sepia;
        }));
        let preferences = core.change_reader_settings(Box::new(|settings| {
            settings.size = TextSize::new(150).expect("a size");
        }));
        let (popover, preferences) = (popover.await?, preferences.await?);
        assert_eq!(old, ReaderSettings::default());
        assert_eq!(popover.background, Background::Sepia);
        assert_eq!(popover.size.percent(), 100);
        assert_eq!(preferences.background, Background::Sepia);
        assert_eq!(preferences.size.percent(), 150);
        let stored = core.reader_settings().await?;
        assert_eq!(stored, preferences);
        Ok(())
    }

    #[tokio::test]
    async fn a_change_that_changes_nothing_says_nothing() -> TestResult {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(next(&mut events).await, Some(Event::Reload));
        core.change_reader_settings(Box::new(|settings| {
            settings.size = TextSize::new(100).expect("a size");
        }))
        .await?;
        core.set_sync_interval(SyncInterval::Day).await?;
        assert_eq!(next(&mut events).await, Some(Event::Settings));
        Ok(())
    }

    #[tokio::test]
    async fn the_hint_of_zen_mode_is_for_good_and_says_nothing() -> TestResult {
        let (core, _fake) = test_core().await;
        let mut events = core.subscribe();
        assert_eq!(next(&mut events).await, Some(Event::Reload));

        core.mark_zen_hint_seen().await?;
        assert!(core.zen_hint_seen().await?);
        core.mark_zen_hint_seen().await?;
        assert!(core.zen_hint_seen().await?);
        assert_eq!(core.reader_settings().await?, ReaderSettings::default());

        // No event for it: the next in the stream is the one that follows.
        core.set_sync_interval(SyncInterval::Day).await?;
        assert_eq!(next(&mut events).await, Some(Event::Settings));
        Ok(())
    }
}
