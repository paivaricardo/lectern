// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `save_url`, `upload` and `answer_unsynced`: the commands that make new
//! articles.
//!
//! They are made as every command of the library side is (see
//! [`items`](super::items)). What is particular here:
//!
//! - The residence of a new article is the library's to say, in the same
//!   transaction (`account::is_syncing`, which `outbox::save` reads): with an
//!   account and the switch on it lives on Instapaper, and what it asks goes in
//!   the outbox; otherwise it lives only here, and no call is ever made. "Save
//!   Only in Lectern" marks it `stays_local` in the same transaction.
//! - A save is not sent before [`HOLD_BACK`](super::undo::HOLD_BACK), so that
//!   its undo can come first and leave no trace there.
//! - Saving always wakes the scheduler (`queued`): an article that lives only
//!   here has its page downloaded by the next cycle.
//! - An upload keeps its text here at once, since there is no address to
//!   download it from: the same text goes to Instapaper in the outbox.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::Path;

use jiff::Timestamp;
use pulldown_cmark::{Event as Markdown, Parser, Tag};
use rusqlite::Transaction;

use super::account::Unsynced;
use super::answer::Saved;
use super::app::Core;
use super::events::{Articles, Event};
use super::input::{Address, Destination, Document, SaveTo};
use super::items::hold_back;
use super::row::Placed;
use super::task::Task;
use super::undo::{Step, UndoKind};
use crate::content::markdown;
use crate::content::metrics::measure;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::items::{NewItem, Place};
use crate::library::types::{Content, ContentSource, ItemId, Origin, Residence};
use crate::library::{content, folders, items, LibraryError};
use crate::secrets::SecretStore;
use crate::sync::outbox::{self, File, Unsave};

/// A line that nests this deep (quotes, lists, indents) is a file that nobody
/// wrote to be read: the parser takes the depth times the lines under it, so a
/// file of 250 kB can take it ten seconds.
const MOST_NESTING: usize = 200;

/// What a save made, in the transaction, for what comes after it.
enum Made {
    New {
        item: ItemId,
        undo: Unsave,
        residence: Residence,
    },
    Already {
        item: ItemId,
        place: Placed,
    },
}

impl Made {
    fn of(
        transaction: &Transaction<'_>,
        saved: outbox::Saved,
        only_here: bool,
    ) -> Result<Self, LibraryError> {
        Ok(match saved {
            outbox::Saved::New { item, undo } => {
                if only_here {
                    items::set_stays_local(transaction, item, true)?;
                }
                Self::New {
                    item,
                    undo,
                    residence: items::get(transaction, item)?.residence,
                }
            }
            outbox::Saved::Already { item, place } => Self::Already {
                item,
                place: place_of(transaction, place)?,
            },
        })
    }
}

/// A place of the library, with the title of its folder.
fn place_of(transaction: &Transaction<'_>, place: Place) -> Result<Placed, LibraryError> {
    let folder = match place.folder_id {
        Some(folder) => Some(folders::get(transaction, folder)?.title),
        None => None,
    };
    Ok(Placed {
        destination: Destination::of(place),
        folder,
    })
}

/// Whether a marker of a list item ends here: a space, or the end of the line.
fn opens_item(after: &str) -> bool {
    after.is_empty() || after.starts_with([' ', '\t'])
}

/// How deep a line nests: the quotes and the items of a list that it opens,
/// and the indent in front of them, two columns for a level. A line of dashes
/// is a rule, not a list that is a hundred deep.
fn nesting(line: &str) -> usize {
    let mut depth = 0;
    let mut rest = line;
    loop {
        let blank = rest.trim_start_matches([' ', '\t']);
        let columns: usize = rest[..rest.len() - blank.len()]
            .chars()
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        depth += columns / 2;
        rest = blank;
        let marker = match rest.chars().next() {
            Some('>') => 1,
            Some('-' | '+' | '*') if opens_item(&rest[1..]) => 1,
            Some(digit) if digit.is_ascii_digit() => {
                let digits = rest.chars().take_while(char::is_ascii_digit).count();
                match rest[digits..].chars().next() {
                    Some('.' | ')') if opens_item(&rest[digits + 1..]) => digits + 1,
                    _ => break,
                }
            }
            _ => break,
        };
        depth += 1;
        rest = &rest[marker..];
    }
    depth
}

/// Whether the text has a line that goes too deep for Markdown (see
/// [`MOST_NESTING`]).
fn too_deep(text: &str) -> bool {
    text.lines().any(|line| nesting(line) > MOST_NESTING)
}

/// What a plain text says, as Markdown that says no more: nothing in it is
/// Markdown. A line is cleaned of its indent (which would make it code) and
/// every character that Markdown reads is escaped; the paragraphs stay.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for line in text.lines() {
        let line = line.trim();
        let digits = line.chars().take_while(char::is_ascii_digit).count();
        for (at, c) in line.char_indices() {
            let marker = match c {
                '-' | '+' | '=' => at == 0,
                '.' | ')' => digits > 0 && at == digits,
                _ => false,
            };
            if marker || "\\`*_[]<>&|~$#".contains(c) {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('\n');
    }
    out
}

/// The addresses of the images that the Markdown cites, in order, each once.
fn images_of(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for event in Parser::new_ext(text, markdown::options()) {
        if let Markdown::Start(Tag::Image { dest_url, .. }) = event {
            let address = dest_url.to_string();
            let web = address.starts_with("https://") || address.starts_with("http://");
            if web && seen.insert(address.clone()) {
                found.push(address);
            }
        }
    }
    found
}

/// The text of a document, ready to store: the Markdown, and what the library
/// keeps with it. A `.txt` is read as text, and so is a file that nests too
/// deep to be parsed in a sane time.
fn content_of(document: &Document, now: Timestamp) -> Content {
    let is_markdown = Path::new(document.name())
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown")
        });
    let text = if is_markdown && !too_deep(document.text()) {
        document.text().to_owned()
    } else {
        escaped(document.text())
    };
    let metrics = measure(&text);
    Content {
        images: images_of(&text),
        markdown: text,
        plain_text: metrics.plain_text,
        words: Some(metrics.words),
        paywalled: false,
        direction: metrics.direction,
        language: metrics.language.map(str::to_owned),
        source: ContentSource::Local,
        fetched_at: now,
    }
}

/// What the name of a file calls the article: the name without its folders and
/// its extension.
fn title_of(name: &str) -> String {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    Path::new(file)
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or(file)
        .to_owned()
}

/// Runs `attempt` so that what cannot be done leaves nothing of what was done:
/// `None` for an article that cannot go.
fn tried<T>(
    transaction: &Transaction<'_>,
    attempt: impl FnOnce() -> Result<T, LibraryError>,
) -> Result<Option<T>, LibraryError> {
    transaction.execute_batch("SAVEPOINT attempt")?;
    match attempt() {
        Ok(done) => {
            transaction.execute_batch("RELEASE attempt")?;
            Ok(Some(done))
        }
        Err(LibraryError::LocalFolder | LibraryError::NotFound | LibraryError::Statement) => {
            transaction.execute_batch("ROLLBACK TO attempt; RELEASE attempt")?;
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// The name of the file that an article with no address is sent as.
fn file_name(title: Option<&str>) -> String {
    let title = title.map(str::trim).filter(|title| !title.is_empty());
    let clean: String = title
        .unwrap_or("Document")
        .chars()
        .map(|c| if matches!(c, '/' | '\\') { '-' } else { c })
        .collect();
    format!("{clean}.md")
}

/// Sends one article that lives only here, with the file of its text when it
/// has no address. Whether it goes.
fn send_one(
    transaction: &Transaction<'_>,
    item: ItemId,
    now: Timestamp,
) -> Result<bool, LibraryError> {
    let stored = items::get(transaction, item)?;
    if stored.url.is_some() {
        return outbox::send(transaction, item, None, now);
    }
    let content::Text::Ready(text) = content::get(transaction, item)? else {
        return Ok(false);
    };
    let name = file_name(stored.title.as_deref());
    let file = File {
        name: &name,
        bytes: text.markdown.as_bytes(),
    };
    outbox::send(transaction, item, Some(file), now)
}

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn save_url(&self, address: Address, to: SaveTo) -> Task<Saved> {
        let only_here = to == SaveTo::LecternOnly;
        self.command(
            move |transaction, now| {
                let mut new = NewItem::new(Origin::Url, Residence::Local, now);
                new.url = Some(address.as_str().to_owned());
                let saved = outbox::save(transaction, &new, only_here, now, hold_back(now))?;
                Made::of(transaction, saved, only_here)
            },
            Self::saved,
        )
    }

    pub(super) fn upload(&self, document: Document) -> Task<Saved> {
        // Reading the text of a file of 5 MB takes a second, and the thread of
        // the library is every other call's: it is read before, on a thread
        // of its own, and the transaction only writes.
        self.command_prepared(
            move |now| {
                let content = content_of(&document, now);
                (document, content)
            },
            move |transaction, now, (document, content)| {
                let mut new = NewItem::new(Origin::Document, Residence::Local, now);
                new.title = Some(title_of(document.name()));
                let file = File {
                    name: document.name(),
                    bytes: document.text().as_bytes(),
                };
                let saved = outbox::upload(transaction, &new, file, now, hold_back(now))?;
                let made = Made::of(transaction, saved, false)?;
                if let Made::New { item, .. } = &made {
                    content::store(transaction, *item, &content)?;
                }
                Ok(made)
            },
            Self::saved,
        )
    }

    /// The entry of Undo, the events and the answer of a save, once it is done.
    fn saved(&self, made: Made) -> Saved {
        match made {
            Made::New {
                item,
                undo,
                residence,
            } => {
                let undo = self.push_undo(UndoKind::Save, Step::Unsave { item, unsave: undo });
                self.publish_changed(vec![item]);
                self.queued();
                Saved::New {
                    item,
                    undo,
                    residence,
                }
            }
            Made::Already { item, place } => Saved::Already { item, place },
        }
    }

    pub(super) fn answer_unsynced(&self, unsynced: Unsynced, send: bool) -> Task<()> {
        self.command(
            move |transaction, now| {
                let mut changed = Vec::new();
                for item in unsynced.items() {
                    let item = *item;
                    // What changed since the question is not the question's.
                    let Ok(stored) = items::get(transaction, item) else {
                        continue;
                    };
                    if stored.residence != Residence::Local
                        || items::stays_local(transaction, item)?
                    {
                        continue;
                    }
                    let went = tried(transaction, || {
                        if send {
                            send_one(transaction, item, now)
                        } else {
                            items::set_stays_local(transaction, item, true).map(|()| false)
                        }
                    })?;
                    if went == Some(true) {
                        changed.push(item);
                    }
                }
                Ok(changed)
            },
            |core, changed| {
                if !changed.is_empty() {
                    core.publish(Event::Articles(Articles::Changed { items: changed }));
                }
                core.queued();
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::super::events::{Articles, Event};
    use super::super::input::Destination;
    use super::super::items::support::{drained, text, World};
    use super::super::row::Placed;
    use super::super::undo::{UndoKind, UndoOutcome};
    use super::super::FacadeError;
    use super::*;
    use crate::library::types::ItemId;
    use crate::library::types::{ContentSource, Origin, Residence};
    use crate::library::{content, items, LibraryError};

    fn address(typed: &str) -> Address {
        Address::parse(typed).expect("an address")
    }

    fn document(name: &str, text: &str) -> Document {
        Document::new(name, text.as_bytes()).expect("a document")
    }

    async fn outbox_rows(world: &World) -> Vec<String> {
        world
            .sql(|c| {
                Ok(c.prepare("SELECT action FROM outbox ORDER BY id")?
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await
    }

    async fn only_item(world: &World) -> crate::library::types::Item {
        world
            .sql(|c| {
                let id: ItemId = c.query_row("SELECT id FROM items", [], |row| row.get(0))?;
                items::get(c, id)
            })
            .await
    }

    // --- save_url ------------------------------------------------------------------

    #[tokio::test]
    async fn a_url_saved_with_the_switch_off_lives_only_here_and_nothing_leaves() {
        let world = World::connected().await;
        world.switch(false).await;
        let mut events = world.events().await;
        let saved = world
            .core
            .save_url(address("https://example.org/a#top"), SaveTo::Synced)
            .await
            .expect("saved");
        let Saved::New {
            item,
            undo,
            residence,
        } = saved
        else {
            panic!("a new article: {saved:?}");
        };
        assert_eq!(residence, Residence::Local);
        let stored = only_item(&world).await;
        assert_eq!(stored.id, item);
        assert_eq!(stored.origin, Origin::Url);
        assert_eq!(stored.url.as_deref(), Some("https://example.org/a"));
        assert_eq!(stored.residence, Residence::Local);
        assert!(!world.sql(move |c| items::stays_local(c, item)).await);
        assert!(world.core.can_undo(undo));
        assert_eq!(world.core.last_undo(), Some(UndoKind::Save));
        assert_eq!(outbox_rows(&world).await, Vec::<String>::new());
        assert_eq!(world.fake.calls(), []);
        assert_eq!(
            drained(&mut events).await,
            [
                Event::Undo(Some(UndoKind::Save)),
                Event::Articles(Articles::Changed { items: vec![item] })
            ]
        );
    }

    #[tokio::test]
    async fn a_url_saved_with_no_account_lives_only_here() {
        let world = World::new().await;
        let saved = world
            .core
            .save_url(address("https://example.org/a"), SaveTo::Synced)
            .await
            .expect("saved");
        assert!(matches!(
            saved,
            Saved::New {
                residence: Residence::Local,
                ..
            }
        ));
        assert_eq!(world.fake.calls(), []);
    }

    #[tokio::test]
    async fn a_url_saved_with_the_switch_on_lives_on_instapaper_and_goes_after_the_hold_back() {
        let world = World::connected().await;
        let now = world.now();
        let saved = world
            .core
            .save_url(address("https://example.org/a"), SaveTo::Synced)
            .await
            .expect("saved");
        assert!(matches!(
            saved,
            Saved::New {
                residence: Residence::Instapaper,
                ..
            }
        ));
        assert_eq!(only_item(&world).await.residence, Residence::Instapaper);
        assert_eq!(outbox_rows(&world).await, ["save"]);
        let held = world
            .sql(|c| {
                Ok(c.query_row("SELECT not_before FROM outbox", [], |row| {
                    row.get::<_, i64>(0)
                })?)
            })
            .await;
        assert_eq!(held, now + 10);
        assert_eq!(world.fake.calls(), [], "nothing before a cycle");
    }

    #[tokio::test]
    async fn save_only_in_lectern_stays_here_with_the_switch_on_and_calls_nothing() {
        let world = World::connected().await;
        let saved = world
            .core
            .save_url(address("https://example.org/a"), SaveTo::LecternOnly)
            .await
            .expect("saved");
        let Saved::New {
            item, residence, ..
        } = saved
        else {
            panic!("a new article");
        };
        assert_eq!(residence, Residence::Local);
        assert!(world.sql(move |c| items::stays_local(c, item)).await);
        assert_eq!(outbox_rows(&world).await, Vec::<String>::new());
        assert_eq!(world.fake.calls(), []);
    }

    #[tokio::test]
    async fn a_url_saved_twice_in_two_spellings_is_already_there_with_the_folder_it_is_in() {
        let world = World::new().await;
        let Saved::New { item, .. } = world
            .core
            .save_url(address("https://Example.org/a#one"), SaveTo::Synced)
            .await
            .expect("saved")
        else {
            panic!("a new article");
        };
        let work = world.folder("Work", Residence::Local).await;
        world
            .core
            .move_to(item, super::super::input::Destination::Folder(work))
            .await
            .expect("moved");
        let mut events = world.events().await;
        let again = world
            .core
            .save_url(address("example.org/a#two"), SaveTo::Synced)
            .await
            .expect("saved");
        assert_eq!(
            again,
            Saved::Already {
                item,
                place: Placed {
                    destination: super::super::input::Destination::Folder(work),
                    folder: Some("Work".to_owned())
                }
            }
        );
        assert_eq!(drained(&mut events).await, []);
        let count: i64 = world
            .sql(|c| Ok(c.query_row("SELECT count(*) FROM items", [], |row| row.get(0))?))
            .await;
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn the_undo_of_a_save_takes_the_article_out_and_leaves_no_trace_in_the_outbox() {
        let world = World::connected().await;
        let Saved::New { item, undo, .. } = world
            .core
            .save_url(address("https://example.org/a"), SaveTo::Synced)
            .await
            .expect("saved")
        else {
            panic!("a new article");
        };
        let mut events = world.events().await;
        let undone = world.core.undo(undo).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert_eq!(undone.kind, UndoKind::Save);
        assert_eq!(
            (undone.item, undone.place),
            (None, None),
            "nothing to select"
        );
        assert_eq!(
            world
                .core
                .library()
                .expect("a library")
                .call(move |c| items::get(c, item))
                .await
                .expect_err("gone"),
            LibraryError::NotFound
        );
        assert_eq!(outbox_rows(&world).await, Vec::<String>::new());
        let seen = drained(&mut events).await;
        assert!(
            seen.contains(&Event::Articles(Articles::Removed { items: vec![item] })),
            "the article that left is the one named: {seen:?}"
        );
        assert!(
            !seen.contains(&Event::Articles(Articles::Unknown)),
            "{seen:?}"
        );
        assert!(
            seen.contains(&Event::Tags),
            "its tags are counted: {seen:?}"
        );
    }

    #[tokio::test]
    async fn the_undo_of_a_save_that_may_have_reached_instapaper_keeps_the_article() {
        let world = World::connected().await;
        let Saved::New { item, undo, .. } = world
            .core
            .save_url(address("https://example.org/a"), SaveTo::Synced)
            .await
            .expect("saved")
        else {
            panic!("a new article");
        };
        // The request left, and no whole pull has told what Instapaper held.
        world
            .sql(|c| {
                c.execute("UPDATE outbox SET sent_at = 1", [])?;
                Ok(())
            })
            .await;
        let undone = world.core.undo(undo).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Kept);
        assert_eq!(world.sql(move |c| items::get(c, item)).await.id, item);
        assert!(!world.core.can_undo(undo), "the entry is used all the same");
        // The article is there: it is given, with its place, to be selected.
        assert_eq!(undone.item, Some(item));
        assert_eq!(
            undone.place,
            Some(Placed {
                destination: Destination::Inbox,
                folder: None
            })
        );
    }

    #[tokio::test]
    async fn the_undo_of_a_save_of_an_article_that_was_deleted_since_is_gone_and_changes_nothing() {
        let world = World::connected().await;
        let Saved::New { item, undo, .. } = world
            .core
            .save_url(address("https://example.org/a"), SaveTo::Synced)
            .await
            .expect("saved")
        else {
            panic!("a new article");
        };
        world.core.delete(item).await.expect("deleted");
        let before = world.snapshot().await;
        let mut events = world.events().await;
        let undone = world.core.undo(undo).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Gone);
        assert_eq!((undone.item, undone.place), (None, None));
        assert_eq!(world.snapshot().await, before);
        // Nothing of the articles or the tags changed, and nothing is told of
        // them: only the list of the entries of Undo.
        let seen = drained(&mut events).await;
        assert!(
            seen.iter()
                .all(|event| !matches!(event, Event::Articles(_) | Event::Tags)),
            "{seen:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_saves_of_one_address_called_together_make_one_article_and_one_already() {
        for round in 0..50 {
            let world = World::new().await;
            let first = world
                .core
                .save_url(address("https://example.org/a"), SaveTo::Synced);
            let second = world
                .core
                .save_url(address("https://example.org/a"), SaveTo::Synced);
            let (first, second) = (first.await.expect("saved"), second.await.expect("saved"));
            assert!(matches!(first, Saved::New { .. }), "round {round}");
            assert!(matches!(second, Saved::Already { .. }), "round {round}");
        }
    }

    // --- upload -----------------------------------------------------------------------

    #[tokio::test]
    async fn an_uploaded_markdown_file_is_stored_as_it_is_and_waits_in_the_outbox() {
        let world = World::connected().await;
        let now = world.now();
        let saved = world
            .core
            .upload(document(
                "notes/My notes.md",
                "# Title\n\nSome *words* here.\n",
            ))
            .await
            .expect("uploaded");
        let Saved::New {
            item,
            residence,
            undo,
        } = saved
        else {
            panic!("a new article");
        };
        assert_eq!(residence, Residence::Instapaper);
        let stored = only_item(&world).await;
        assert_eq!(stored.origin, Origin::Document);
        assert_eq!(stored.title.as_deref(), Some("My notes"));
        assert_eq!(stored.url, None);
        let text = world.sql(move |c| content::get(c, item)).await;
        let content::Text::Ready(ready) = text else {
            panic!("a text to read: {text:?}");
        };
        assert_eq!(ready.markdown, "# Title\n\nSome *words* here.\n");
        assert_eq!(ready.words, Some(4));
        assert_eq!(ready.source, ContentSource::Local);
        assert_eq!(ready.fetched_at.as_second(), now);
        assert_eq!(outbox_rows(&world).await, ["upload"]);
        let held = world
            .sql(|c| {
                Ok(c.query_row("SELECT not_before FROM outbox", [], |row| {
                    row.get::<_, i64>(0)
                })?)
            })
            .await;
        assert_eq!(held, now + 10, "held back for the undo");
        assert_eq!(world.fake.calls(), []);
        assert_eq!(world.core.last_undo(), Some(UndoKind::Save));
        assert!(world.core.can_undo(undo));
    }

    #[tokio::test]
    async fn an_uploaded_file_with_a_nul_has_the_replacement_character_in_the_library_and_in_the_request(
    ) {
        let world = World::connected().await;
        let file = Document::new("bad.md", b"one\0two \xe7 three").expect("a document");
        let Saved::New { item, .. } = world.core.upload(file).await.expect("uploaded") else {
            panic!("a new article");
        };
        let content::Text::Ready(ready) = world.sql(move |c| content::get(c, item)).await else {
            panic!("a text to read");
        };
        // The NUL is the replacement character; the byte that is not UTF-8 is
        // a letter of Windows-1252.
        assert_eq!(ready.markdown, "one\u{FFFD}two \u{E7} three");
        let sent: Vec<u8> = world
            .sql(|c| Ok(c.query_row("SELECT attachment FROM outbox", [], |row| row.get(0))?))
            .await;
        assert_eq!(sent, "one\u{FFFD}two \u{E7} three".as_bytes());
        assert!(!sent.contains(&0));
    }

    #[tokio::test]
    async fn a_plain_text_file_is_read_as_text_and_not_as_markdown() {
        let world = World::new().await;
        let Saved::New { item, residence, .. } = world
            .core
            .upload(document(
                "plain.txt",
                "# not a title\n- not a list\n+ not a plus\n1. not either\n\nTitle\n=====\n\n    not code\n*stars* and _bars_ and <tags> & [links](x)\n",
            ))
            .await
            .expect("uploaded")
        else {
            panic!("a new article");
        };
        assert_eq!(residence, Residence::Local, "no account: only here");
        assert_eq!(outbox_rows(&world).await, Vec::<String>::new());
        let content::Text::Ready(ready) = world.sql(move |c| content::get(c, item)).await else {
            panic!("a text to read");
        };
        // What a person reads in it is what the file says.
        for line in [
            "# not a title",
            "- not a list",
            "+ not a plus",
            "1. not either",
            "Title",
            "=====",
            "not code",
            "*stars* and _bars_ and <tags> & [links](x)",
        ] {
            assert!(
                ready.plain_text.contains(line),
                "{line}: {:?}",
                ready.plain_text
            );
        }
        // The Markdown that is kept says it with backslashes, and its lines
        // have no blanks before them, which would make a code block of them.
        assert!(
            ready.markdown.contains("\\<tags\\>"),
            "{:?}",
            ready.markdown
        );
        assert!(
            !ready.markdown.contains("    not code"),
            "{:?}",
            ready.markdown
        );
        assert_eq!(world.fake.calls(), []);
    }

    #[test]
    fn a_line_of_dashes_is_not_nesting_and_quotes_lists_and_indents_are() {
        for rule in ["-", "*", "+", "=", "_", "---|---", "1.1.1.1.1.", "-.-.-.-"] {
            let line = format!("{}\n", rule.repeat(300));
            assert!(!too_deep(&line), "{rule}");
        }
        for (what, line) in [
            ("quotes", format!("{} x", ">".repeat(300))),
            ("quotes and spaces", format!("{}x", "> ".repeat(300))),
            ("bullets", format!("{}x", "- ".repeat(300))),
            ("numbers", format!("{}x", "1. ".repeat(300))),
            ("indents", format!("{}- x", " ".repeat(900))),
            ("tabs", format!("{}- x", "\t".repeat(300))),
        ] {
            assert!(too_deep(&line), "{what}");
        }
        // Few of them is a document, and so is the most that Markdown takes.
        assert!(!too_deep(
            "> a quote\n\n- one\n  - two\n    - three\n\n1. first\n"
        ));
        assert!(!too_deep(&format!("{}x", "> ".repeat(MOST_NESTING))));
        assert!(too_deep(&format!("{}x", "> ".repeat(MOST_NESTING + 1))));
        // The line that is deep is any of them, not the first.
        assert!(too_deep(&format!("# T\n\ntext\n\n{}x\n", "> ".repeat(300))));
    }

    #[test]
    fn a_markdown_file_with_a_line_of_dashes_stays_markdown() {
        let text = format!(
            "# T\n\n{}\n\nA text.\n\n{}\n",
            "-".repeat(300),
            "*".repeat(300)
        );
        let content = content_of(&document("a.md", &text), Timestamp::UNIX_EPOCH);
        assert_eq!(content.markdown, text);
    }

    #[test]
    fn the_addresses_of_the_images_are_found_in_a_time_that_grows_with_their_number() {
        let text = |count: usize| {
            (0..count).fold(String::new(), |mut text, n| {
                use std::fmt::Write as _;
                writeln!(text, "![](http://a.b/{n:07})").expect("a string takes text");
                text
            })
        };
        let took = |count: usize| {
            let text = text(count);
            let start = std::time::Instant::now();
            let found = images_of(&text);
            assert_eq!(found.len(), count);
            start.elapsed()
        };
        let few = took(10_000).max(Duration::from_millis(5));
        let many = took(40_000);
        // Four times as many: about four times as long, and not sixteen.
        assert!(many < few * 10, "{few:?} for 10,000, {many:?} for 40,000");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_upload_does_not_hold_the_library_while_it_reads_the_text() {
        let world = World::new().await;
        let prose =
            "Some words of a *long* text, with a [link](https://example.org/a).\n\n".repeat(73_000);
        let start = std::time::Instant::now();
        let upload = world.core.upload(document("big.md", &prose));
        tokio::time::sleep(Duration::from_millis(20)).await;
        let listed = std::time::Instant::now();
        world
            .core
            .list(crate::library::types::View::Inbox, None, 1)
            .await
            .expect("a list");
        let waited = listed.elapsed();
        upload.await.expect("uploaded");
        let total = start.elapsed();
        assert!(
            waited < total / 2 || waited < Duration::from_millis(50),
            "a list waited {waited:?} of the {total:?} of the upload"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_undo_called_right_after_an_upload_undoes_that_upload() {
        let world = World::connected().await;
        let before = world
            .core
            .save_url(address("https://example.org/a"), SaveTo::Synced)
            .await
            .expect("saved");
        assert!(matches!(before, Saved::New { .. }));
        // The text of the file is read before the transaction, and this undo is
        // called before that ends: it comes after the upload all the same.
        let prose = "Some words of a long text.\n\n".repeat(20_000);
        let upload = world.core.upload(document("big.md", &prose));
        let undo = world.core.undo_last();
        let Saved::New { item, .. } = upload.await.expect("uploaded") else {
            panic!("a new article");
        };
        let undone = undo.await.expect("undone").expect("an entry");
        assert_eq!(undone.kind, UndoKind::Save);
        assert_eq!(
            world
                .core
                .library()
                .expect("a library")
                .call(move |c| items::get(c, item))
                .await
                .expect_err("gone"),
            LibraryError::NotFound
        );
    }

    #[tokio::test]
    async fn a_file_that_nests_a_hundred_thousand_quotes_is_read_in_no_time() {
        let world = World::new().await;
        let deep = format!("{} deep\n", ">".repeat(100_000));
        let saved = timeout(
            Duration::from_secs(10),
            world.core.upload(document("deep.md", &deep)),
        )
        .await
        .expect("it does not take for ever")
        .expect("uploaded");
        let Saved::New { item, .. } = saved else {
            panic!("a new article");
        };
        let content::Text::Ready(ready) = world.sql(move |c| content::get(c, item)).await else {
            panic!("a text to read");
        };
        assert!(ready.plain_text.contains("deep"));
        // Too deep to be Markdown: it is kept as text.
        assert!(ready.markdown.starts_with("\\>"), "{:.20}", ready.markdown);
    }

    #[tokio::test]
    async fn the_undo_of_an_upload_takes_the_article_and_its_text_out() {
        let world = World::new().await;
        let Saved::New { item, undo, .. } = world
            .core
            .upload(document("a.md", "Some text"))
            .await
            .expect("uploaded")
        else {
            panic!("a new article");
        };
        let undone = world.core.undo(undo).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        let left: i64 = world
            .sql(|c| Ok(c.query_row("SELECT count(*) FROM content", [], |row| row.get(0))?))
            .await;
        assert_eq!(left, 0);
        assert_eq!(
            world.core.set_liked(item, true).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
    }

    // --- answer_unsynced ------------------------------------------------------------------

    async fn local_article(world: &World, saved: i64, url: bool) -> ItemId {
        world
            .sql(move |c| {
                let mut new = crate::library::items::NewItem::new(
                    Origin::Url,
                    Residence::Local,
                    jiff::Timestamp::from_second(saved).expect("a time"),
                );
                if url {
                    new.url = Some(format!("https://example.org/{saved}"));
                } else {
                    new.origin = Origin::Document;
                    new.title = Some("A note".to_owned());
                }
                Ok(items::upsert(c, &new)?.0)
            })
            .await
    }

    #[tokio::test]
    async fn the_answer_to_send_puts_the_articles_on_instapaper_and_queues_them() {
        let world = World::connected().await;
        world.switch(false).await;
        let by_url = local_article(&world, 100, true).await;
        let by_file = local_article(&world, 101, false).await;
        world
            .sql(move |c| content::store(c, by_file, &text("Some words of a note")))
            .await;
        world.switch(true).await;
        let unsynced = Unsynced::of(vec![by_url, by_file]).expect("a question");
        let mut events = world.events().await;
        world
            .core
            .answer_unsynced(unsynced, true)
            .await
            .expect("answered");
        for item in [by_url, by_file] {
            let stored = world.sql(move |c| items::get(c, item)).await;
            assert_eq!(stored.residence, Residence::Instapaper, "{item:?}");
        }
        assert_eq!(outbox_rows(&world).await, ["save", "upload"]);
        assert_eq!(world.fake.calls(), [], "nothing before a cycle");
        let seen = drained(&mut events).await;
        assert!(seen.contains(&Event::Articles(Articles::Changed {
            items: vec![by_url, by_file]
        })));
    }

    #[tokio::test]
    async fn the_answer_to_keep_marks_the_articles_and_asks_nothing_of_instapaper() {
        let world = World::connected().await;
        let one = local_article(&world, 100, true).await;
        let two = local_article(&world, 101, true).await;
        let unsynced = Unsynced::of(vec![one, two]).expect("a question");
        world
            .core
            .answer_unsynced(unsynced, false)
            .await
            .expect("answered");
        for item in [one, two] {
            assert!(world.sql(move |c| items::stays_local(c, item)).await);
            let stored = world.sql(move |c| items::get(c, item)).await;
            assert_eq!(stored.residence, Residence::Local);
        }
        assert_eq!(outbox_rows(&world).await, Vec::<String>::new());
        assert_eq!(world.fake.calls(), []);
    }

    #[tokio::test]
    async fn an_answer_skips_what_changed_since_the_question() {
        let world = World::connected().await;
        let gone = local_article(&world, 100, true).await;
        let moved_on = world.article(Residence::Instapaper, 101).await;
        let kept = local_article(&world, 102, true).await;
        world
            .sql(move |c| items::set_stays_local(c, kept, true))
            .await;
        let in_local_folder = local_article(&world, 103, true).await;
        let folder = world.folder("Private", Residence::Local).await;
        world
            .sql(move |c| {
                items::set_place(
                    c,
                    in_local_folder,
                    items::Place {
                        archived: false,
                        folder_id: Some(folder),
                    },
                )?;
                Ok(())
            })
            .await;
        let fine = local_article(&world, 104, true).await;
        // A note with no text has nothing to send.
        let empty = local_article(&world, 105, false).await;
        world.sql(move |c| items::delete(c, gone)).await;
        let unsynced = Unsynced::of(vec![gone, moved_on, kept, in_local_folder, fine, empty])
            .expect("a question");
        let mut events = world.events().await;
        world
            .core
            .answer_unsynced(unsynced, true)
            .await
            .expect("answered");
        assert_eq!(
            drained(&mut events)
                .await
                .into_iter()
                .filter(|event| matches!(event, Event::Articles(_)))
                .collect::<Vec<_>>(),
            [Event::Articles(Articles::Changed { items: vec![fine] })],
            "only what was sent is told"
        );
        let state = |item| world.sql(move |c| items::get(c, item));
        assert_eq!(state(moved_on).await.residence, Residence::Instapaper);
        assert_eq!(state(kept).await.residence, Residence::Local);
        assert_eq!(
            state(in_local_folder).await.residence,
            Residence::Local,
            "a folder only here is a choice too"
        );
        assert_eq!(state(fine).await.residence, Residence::Instapaper);
        assert_eq!(state(empty).await.residence, Residence::Local);
        // What was skipped changed nothing of it: only the one sent is queued.
        assert_eq!(outbox_rows(&world).await, ["save"]);
    }

    #[tokio::test]
    async fn with_the_switch_off_the_answer_to_send_changes_nothing() {
        let world = World::connected().await;
        world.switch(false).await;
        let item = local_article(&world, 100, true).await;
        let before = world.snapshot().await;
        world
            .core
            .answer_unsynced(Unsynced::of(vec![item]).expect("a question"), true)
            .await
            .expect("answered");
        assert_eq!(world.snapshot().await, before);
        assert_eq!(world.fake.calls(), []);
    }

    #[tokio::test]
    async fn an_uploaded_file_cites_only_the_images_that_are_on_the_web() {
        let world = World::new().await;
        let Saved::New { item, .. } = world
            .core
            .upload(document(
                "pictures.md",
                "![a](https://example.org/a.png) ![b](data:image/png;base64,AAAA) ![c](c.png) ![d](http://example.org/d.png) ![a again](https://example.org/a.png)\n",
            ))
            .await
            .expect("uploaded")
        else {
            panic!("a new article");
        };
        let content::Text::Ready(ready) = world.sql(move |c| content::get(c, item)).await else {
            panic!("a text to read");
        };
        assert_eq!(
            ready.images,
            ["https://example.org/a.png", "http://example.org/d.png"]
        );
    }

    #[tokio::test]
    async fn a_note_sent_as_a_file_has_a_name_with_no_slash_and_the_text_it_has() {
        let world = World::connected().await;
        world.switch(false).await;
        let note = local_article(&world, 100, false).await;
        world
            .sql(move |c| {
                c.execute(
                    "UPDATE items SET title = 'Trips/2026' WHERE id = ?1",
                    [note],
                )?;
                content::store(c, note, &text("Some words of a note"))
            })
            .await;
        world.switch(true).await;
        world
            .core
            .answer_unsynced(Unsynced::of(vec![note]).expect("a question"), true)
            .await
            .expect("answered");
        let (name, bytes): (String, Vec<u8>) = world
            .sql(|c| {
                Ok(c.query_row(
                    "SELECT json_extract(data, '$.file_name'), attachment FROM outbox",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?)
            })
            .await;
        assert_eq!(name, "Trips-2026.md");
        assert_eq!(bytes, b"Some words of a note");
    }

    #[tokio::test]
    async fn every_save_tells_how_many_changes_wait() {
        let world = World::connected().await;
        world
            .core
            .save_url(address("https://example.org/a"), SaveTo::Synced)
            .await
            .expect("saved");
        let (told, held) = world.waiting_told().await;
        assert_eq!((told, held), (1, 1));
        world
            .core
            .upload(document("b.md", "Some text"))
            .await
            .expect("uploaded");
        let (told, held) = world.waiting_told().await;
        assert_eq!((told, held), (2, 2));
        let unsynced_world = World::connected().await;
        unsynced_world.switch(false).await;
        let local = local_article(&unsynced_world, 100, true).await;
        unsynced_world.switch(true).await;
        unsynced_world
            .core
            .answer_unsynced(Unsynced::of(vec![local]).expect("a question"), true)
            .await
            .expect("answered");
        let (told, held) = unsynced_world.waiting_told().await;
        assert_eq!((told, held), (1, 1));
    }
}
