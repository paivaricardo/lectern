// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Random histories: the user acts and undoes, pushes and pulls come and go,
//! and the requests fail in every way. In the end the queue is empty and the
//! library is what Instapaper has; and, when no other app was there, nothing
//! that the user did is lost.

use tokio::task::LocalSet;

use super::*;
use crate::facade::input::Destination as Wanted;
use crate::facade::steps::{queue_like, queue_move, queue_tag, queue_untag, undo_outcome};
use crate::facade::undo::{Step as Undoing, UndoOutcome};
use crate::instapaper::fake::Step;
use crate::instapaper::types::{MoveTarget, SaveRequest, TagName, TagRef, TagsRequest};
use crate::instapaper::{ApiError, FoldersApi};
use crate::net::RequestFailure;

/// Numbers that look random, the same for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).unwrap() % sides
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> Option<&'a T> {
        (!from.is_empty()).then(|| &from[self.roll(from.len())])
    }
}

enum Undo {
    Save(Unsave),
    /// A command on the place, the like or a tag, as the facade makes it, with
    /// the rows of the queue before it and right after it.
    Step {
        item: ItemId,
        step: Undoing,
        before: Vec<String>,
        after: Vec<String>,
    },
    Delete(Box<Deleted>),
    Folder(Box<DeletedFolder>),
}

const TAGS: [&str; 3] = ["Rust", "GTK", "Letters"];
const FOLDERS: [&str; 3] = ["Work", "Home", "Later"];

struct History {
    app: App,
    /// A push is on its way: the undo that comes now may meet a row that is.
    flight: bool,
    dice: Dice,
    undo: Vec<Undo>,
    log: Vec<String>,
    mode: Mode,
    names: usize,
}

/// What a history has besides what the user does.
#[derive(Debug, Clone, Copy, Default)]
struct Mode {
    /// Other apps change the account.
    others: bool,
    /// Instapaper cleans some of the addresses that are saved (`?utm=1`).
    unclean: bool,
    /// The user acts and undoes during a request, and pulls and pushes are
    /// cut short, renamed tags and the switch go off and on.
    flight: bool,
}

const ALONE: Mode = Mode {
    others: false,
    unclean: false,
    flight: false,
};
const OTHERS: Mode = Mode {
    others: true,
    ..ALONE
};
const CLEANED: Mode = Mode {
    unclean: true,
    ..ALONE
};
const OTHERS_CLEANED: Mode = Mode {
    others: true,
    unclean: true,
    flight: false,
};
const IN_FLIGHT: Mode = Mode {
    flight: true,
    ..ALONE
};
const OTHERS_IN_FLIGHT: Mode = Mode {
    others: true,
    flight: true,
    unclean: false,
};

/// The page of an address, clean or not.
fn page(url: &str) -> String {
    url.split('?').next().unwrap_or_default().to_owned()
}

const ENDPOINTS: [Endpoint; 12] = [
    Endpoint::SaveBookmark,
    Endpoint::SaveBookmark,
    Endpoint::MoveBookmark,
    Endpoint::LikeBookmark,
    Endpoint::UpdateBookmark,
    Endpoint::TagBookmark,
    Endpoint::DeleteBookmark,
    Endpoint::CreateTag,
    Endpoint::ListTags,
    Endpoint::CreateFolder,
    Endpoint::ListFolders,
    Endpoint::DeleteFolder,
];

impl History {
    /// A push during which the user acts, or one that is dropped.
    async fn eventful_push(&mut self) -> Result<(), String> {
        let text = |error: Box<dyn Error>| error.to_string();
        let endpoint = ENDPOINTS[self.dice.roll(ENDPOINTS.len())];
        let cut = self.dice.roll(2) == 0;
        let mut before = self.kept().await.map_err(text)?;
        let other = App {
            library: self.app.library.clone(),
            server: self.app.server.clone(),
            notices: Mutex::default(),
        };
        self.log.push(format!("push cut {cut} at {endpoint:?}"));
        let mut held = self.app.server.hold_next(endpoint);
        {
            let push = other.push();
            tokio::pin!(push);
            let arrived = tokio::select! {
                biased;
                () = held.arrived() => true,
                pushed = &mut push => { pushed.map_err(text)?; false }
            };
            if arrived && !cut {
                self.flight = true;
                for _ in 0..=self.dice.roll(3) {
                    if self.dice.roll(3) == 0 {
                        self.take_back().await.map_err(text)?;
                    } else {
                        self.user().await.map_err(text)?;
                    }
                    let seconds = [0, 1, 20][self.dice.roll(3)];
                    self.app.advance(seconds);
                }
                self.flight = false;
                before = self.kept().await.map_err(text)?;
                held.release();
                let pushed = push.await.map_err(text)?;
                self.log.push(format!("{pushed:?}"));
            } else if !arrived {
                // The hold is still there: it lets the next one pass.
                held.release();
            }
        }
        self.check("the eventful push", &before).await
    }

    async fn rename(&mut self) -> TestResult {
        // A tag that Instapaper has: one that went by its name alone, whose
        // answer was lost, may be on a bookmark by that name, and a rename after
        // that leaves the old name there. A known limit (see the docs of `push`).
        let tags = self.app.act(|t, _| tags::list(t)).await?;
        let tags: Vec<_> = tags
            .into_iter()
            .filter(|count| count.tag.remote_id.is_some())
            .collect();
        if let Some(tag) = self.dice.pick(&tags).map(|count| count.tag.id) {
            self.names += 1;
            let name = format!("{}{}", TAGS[self.dice.roll(3)], self.names);
            self.log.push(format!("rename {tag:?} {name}"));
            self.app
                .act(move |t, now| rename_tag(t, tag, &name, now))
                .await?;
        }
        Ok(())
    }

    async fn switch(&mut self) -> TestResult {
        let on = self.app.act(|t, _| account::is_syncing(t)).await?;
        self.log.push(format!("switch {}", !on));
        Ok(account::set_sync(&self.app.library, !on).await?)
    }

    /// What a push or a pull must not change.
    async fn kept(&self) -> TestResult<BTreeMap<String, String>> {
        if self.mode.unclean {
            let mut pages = BTreeMap::new();
            for id in self.app.ids().await? {
                let url = self.app.item(id).await?.url.unwrap_or_default();
                pages.insert(page(&url), String::new());
            }
            return Ok(pages);
        }
        self.seen().await
    }

    async fn check(&self, what: &str, before: &BTreeMap<String, String>) -> Result<(), String> {
        let others = self.mode.others;
        let after = self.kept().await.map_err(|error| error.to_string())?;
        let there: BTreeSet<String> = self
            .app
            .server
            .bookmarks()
            .into_iter()
            .filter_map(|b| b.url)
            .map(|url| page(&url))
            .collect();
        for (url, state) in before {
            match after.get(url) {
                None if others && !there.contains(&page(url)) => {}
                None => return Err(format!("{what} lost {url}")),
                Some(now) if !others && now != state => {
                    return Err(format!("{what} changed {url}: {state} -> {now}"));
                }
                Some(_) => {}
            }
        }
        // A page that the user deleted comes back when its save had arrived with
        // no answer and Instapaper knows it by another address: a known limit.
        if !others && !self.mode.unclean {
            for url in after.keys() {
                if !before.contains_key(url) {
                    return Err(format!("{what} brought {url}"));
                }
            }
        }
        Ok(())
    }

    async fn folders(&self) -> TestResult<Vec<FolderId>> {
        let folders = self.app.act(|t, _| folders::list(t)).await?;
        Ok(folders.iter().map(|folder| folder.id).collect())
    }

    /// The user does one thing.
    async fn user(&mut self) -> TestResult {
        let items = self.app.ids().await?;
        let item = self.dice.pick(&items).copied();
        let folders = self.folders().await?;
        let folder = self.dice.pick(&folders).copied();
        let name = TAGS[self.dice.roll(TAGS.len())];
        let what = self.dice.roll(13);
        match (what, item) {
            (0..=2, _) => self.save().await,
            (3..=9, Some(item)) => self.edit(what, item, folder, name).await,
            (10, _) => self.create_folder().await,
            (11, _) => self.delete_folder(folder).await,
            (12, _) => self.reorder(folders).await,
            _ => Ok(()),
        }
    }

    async fn save(&mut self) -> TestResult {
        let mut url = format!("https://example.org/{}", self.dice.roll(6));
        if self.mode.unclean && self.dice.roll(2) == 0 {
            url.push_str("?utm=1");
        }
        let held = (self.dice.roll(3) == 0).then_some(10);
        if let Ok((item, undo)) = self.app.save_held(&url, held).await {
            self.log.push(format!("save {url} as {item:?}"));
            self.undo.push(Undo::Save(undo));
        }
        Ok(())
    }

    /// One thing done to an article.
    async fn edit(
        &mut self,
        what: usize,
        item: ItemId,
        folder: Option<FolderId>,
        name: &'static str,
    ) -> TestResult {
        match what {
            3 | 4 => {
                let to = match (self.dice.roll(3), folder) {
                    (0, _) => Wanted::Inbox,
                    (1, Some(folder)) => Wanted::Folder(folder),
                    _ => Wanted::Archive,
                };
                self.log.push(format!("move {item:?} to {to:?}"));
                self.command(item, move |t, now| queue_move(t, item, to, now))
                    .await?;
            }
            5 => {
                let liked = !self.app.item(item).await?.liked;
                self.log.push(format!("like {item:?} {liked}"));
                self.command(item, move |t, now| queue_like(t, item, liked, now))
                    .await?;
            }
            6 => {
                let percentage = f64::from(u8::try_from(1 + self.dice.roll(9))?) / 10.0;
                self.log.push(format!("progress {item:?} {percentage}"));
                let act = move |t: &mut Transaction<'_>, now| {
                    let progress = Progress {
                        percentage,
                        timestamp: now,
                    };
                    record_progress(t, item, progress, now)
                };
                self.app.act(act).await?;
            }
            7 => {
                self.log.push(format!("tag {item:?} {name}"));
                // The tag is made first, with the row that makes it, as it is
                // when it is there already: a tag that goes by its name alone
                // in a request whose answer is lost is a known limit (see
                // `push`), which a pull meets before the undo takes it off.
                let tag = self
                    .app
                    .act(move |t, now| match tags::find_by_name(t, name)? {
                        Some(tag) => Ok(tag.id),
                        None => create_tag(t, name, now),
                    })
                    .await?;
                self.command(item, move |t, now| {
                    if tags::of_item(t, item)?.iter().any(|own| own.id == tag) {
                        return Ok(None);
                    }
                    Ok(Some(queue_tag(t, item, tag, false, now)?))
                })
                .await?;
            }
            8 => {
                let tags = self.app.act(move |t, _| tags::of_item(t, item)).await?;
                if let Some(tag) = self.dice.pick(&tags).map(|tag| tag.id) {
                    self.log.push(format!("untag {item:?} {tag:?}"));
                    self.command(item, move |t, now| {
                        Ok(Some(queue_untag(t, item, tag, now)?))
                    })
                    .await?;
                }
            }
            _ => {
                self.log.push(format!("delete {item:?}"));
                let held = self.hold();
                let act = move |t: &mut Transaction<'_>, now| delete(t, item, now, held);
                let deleted = self.app.act(act).await?;
                self.undo.push(Undo::Delete(Box::new(deleted)));
            }
        }
        Ok(())
    }

    /// A command of the facade's: the step that undoes it, if it did anything,
    /// and the rows of the queue before it and after it, read in its own
    /// transaction, so that nothing else is in them.
    async fn command<F>(&mut self, item: ItemId, make: F) -> TestResult
    where
        F: FnOnce(&mut Transaction<'_>, Timestamp) -> Result<Option<Undoing>, LibraryError>
            + Send
            + 'static,
    {
        let act = move |t: &mut Transaction<'_>, now| {
            let before = outbox_rows(t)?;
            let step = make(t, now)?;
            Ok((step, before, outbox_rows(t)?))
        };
        match self.app.act(act).await {
            Ok((Some(step), before, after)) => self.undo.push(Undo::Step {
                item,
                step,
                before,
                after,
            }),
            Ok((None, ..)) | Err(LibraryError::LocalFolder) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    async fn create_folder(&mut self) -> TestResult {
        let title = FOLDERS[self.dice.roll(FOLDERS.len())];
        match self
            .app
            .act(move |t, now| create_folder(t, title, now))
            .await
        {
            Ok(folder) => self.log.push(format!("folder {title} as {:?}", folder.id)),
            Err(LibraryError::Duplicate) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    async fn delete_folder(&mut self, folder: Option<FolderId>) -> TestResult {
        if let Some(folder) = folder {
            self.log.push(format!("delete {folder:?}"));
            let held = self.hold();
            let act = move |t: &mut Transaction<'_>, now| delete_folder(t, folder, now, held);
            let deleted = self.app.act(act).await?;
            self.undo.push(Undo::Folder(Box::new(deleted)));
        }
        Ok(())
    }

    async fn reorder(&mut self, mut order: Vec<FolderId>) -> TestResult {
        order.reverse();
        self.log.push(format!("order {order:?}"));
        self.app
            .act(move |t, now| reorder_folders(t, &order, now))
            .await?;
        Ok(())
    }

    fn hold(&mut self) -> Option<Timestamp> {
        let seconds = self.app.now().as_second() + 10;
        (self.dice.roll(2) == 0).then(|| at(seconds))
    }

    /// Ctrl+Z.
    async fn take_back(&mut self) -> TestResult {
        let Some(undo) = self.undo.pop() else {
            return Ok(());
        };
        let (app, flight) = (&self.app, self.flight);
        match undo {
            Undo::Save(undo) => {
                self.log.push(format!("undo {undo:?}"));
                app.act(move |t, now| undo_save(t, &undo, now)).await?;
            }
            Undo::Step {
                item,
                step,
                before,
                after,
            } => {
                self.log.push(format!("undo {step:?}"));
                let act = move |t: &mut Transaction<'_>, now| {
                    let rows = outbox_rows(t)?;
                    let carried = save_may_carry(t, item)?;
                    let gone = matches!(&step, Undoing::RemovedTag { tag, .. } if tags::get(t, *tag).is_err());
                    let outcome = undo_outcome(t, &step, now)?;
                    Ok((rows, carried || gone || flight, outcome, outbox_rows(t)?))
                };
                let (rows, carried, outcome, done) = match app.act(act).await {
                    Ok(done) => done,
                    // What the undo is about is gone since (another app deleted
                    // the folder), or the facade would take the entry out of
                    // the list: nothing changed.
                    Err(
                        LibraryError::NotFound
                        | LibraryError::LocalFolder
                        | LibraryError::RemoteFolder
                        | LibraryError::Duplicate,
                    ) => return Ok(()),
                    Err(error) => return Err(error.into()),
                };
                self.log.push(format!("{outcome:?}"));
                // The rows are as the command left them, so that its row never
                // left (and the save of the article did not leave with it): the
                // undo takes it out, and what it took the place of comes back,
                // and no row says how the article was. Nothing is there for
                // another device's change to be undone by.
                if rows == after && !carried {
                    let expected = match outcome {
                        UndoOutcome::Reverted => before,
                        _ => rows,
                    };
                    if done != expected {
                        return Err(format!(
                            "the undo left the queue\n{done:#?}\ninstead of\n{expected:#?}"
                        )
                        .into());
                    }
                }
            }
            Undo::Delete(deleted) => {
                let id = deleted_item(&deleted);
                let act = move |t: &mut Transaction<'_>, now| undo_delete(t, &deleted, now);
                let restored = app.act(act).await?;
                self.log
                    .push(format!("undo the delete of {id:?}: {restored:?}"));
            }
            Undo::Folder(deleted) => {
                let act = move |t: &mut Transaction<'_>, now| undo_delete_folder(t, &deleted, now);
                let restored = app.act(act).await?;
                self.log
                    .push(format!("undo the delete of a folder: {restored:?}"));
            }
        }
        Ok(())
    }

    /// Another app does one thing in the account.
    async fn other_app(&mut self) -> TestResult {
        let api = self.app.server.other_app();
        let bookmarks = self.app.server.bookmarks();
        let bookmark = self.dice.pick(&bookmarks).map(|bookmark| bookmark.id);
        let folders = self.app.server.folders();
        let folder = self.dice.pick(&folders).map(|folder| folder.id);
        let tag = TAGS[self.dice.roll(TAGS.len())];
        let what = self.dice.roll(8);
        self.log.push(format!("other app {what} on {bookmark:?}"));
        match (what, bookmark) {
            (0, _) => {
                let url = format!("https://example.org/{}", self.dice.roll(6));
                let request = SaveRequest {
                    url: Some(url),
                    tags: vec![TagName {
                        name: tag.to_owned(),
                    }],
                    ..SaveRequest::default()
                };
                api.save_bookmark(&request).await?;
            }
            (1, Some(id)) => {
                let to = folder.map_or(MoveTarget::Archive, MoveTarget::Folder);
                api.move_bookmark(id, to).await?;
            }
            (2, Some(id)) => {
                api.move_bookmark(id, MoveTarget::Home).await?;
            }
            (3, Some(id)) => {
                api.like_bookmark(id).await?;
            }
            (4, Some(id)) => api.delete_bookmark(id).await?,
            (5, Some(id)) => {
                let request = TagsRequest {
                    add_tags: vec![TagRef::Name(tag.to_owned())],
                    ..TagsRequest::default()
                };
                api.tag_bookmark(id, &request).await?;
            }
            (6, _) => {
                let title = FOLDERS[self.dice.roll(FOLDERS.len())];
                // It may be there.
                let _ = api.create_folder(title).await;
            }
            (7, _) => {
                let tags = self.app.server.tags();
                if let Some(tag) = self.dice.pick(&tags) {
                    self.app.server.remove_tag(tag.id)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The next requests fail, or their answers are lost.
    fn trouble(&mut self) {
        let mut steps = Vec::new();
        for _ in 0..=self.dice.roll(4) {
            let error = match self.dice.roll(5) {
                0 => ApiError::RateLimited { retry_after: None },
                1 => ApiError::Network(RequestFailure::Dns),
                2 => ApiError::Network(RequestFailure::Timeout),
                3 => ApiError::InvalidResponse,
                _ => ApiError::Server {
                    status: 503,
                    retry_after: None,
                },
            };
            let arrives = !matches!(
                error,
                ApiError::RateLimited { .. } | ApiError::Network(RequestFailure::Dns)
            );
            steps.push(match self.dice.roll(3) {
                0 => Step::Answer,
                1 if arrives => Step::LoseAnswer(error),
                // Only a 2xx can be unreadable.
                _ if error == ApiError::InvalidResponse => Step::LoseAnswer(error),
                _ => Step::Fail(error),
            });
        }
        self.log.push(format!("trouble {steps:?}"));
        self.app.server.script(steps);
    }

    /// What the user sees of each page.
    async fn seen(&self) -> TestResult<BTreeMap<String, String>> {
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        let mut residences = BTreeMap::new();
        for id in self.app.ids().await? {
            let item = self.app.item(id).await?;
            let folder = match item.folder_id {
                Some(folder) => Some(
                    self.app
                        .act(move |t, _| folders::get(t, folder))
                        .await?
                        .title,
                ),
                None => None,
            };
            let state = format!(
                "archived {} folder {folder:?} liked {} progress {:?} tags {:?}",
                item.archived,
                item.liked,
                item.progress.map(|progress| progress.percentage),
                self.app.tags_of(id).await?
            );
            let url = item.url.unwrap_or_default();
            // The page that the user saved with the switch off, and one that a
            // pull brought, are two articles, one only here: that is as it is.
            if residences.insert(url.clone(), item.residence) == Some(item.residence) {
                return Err(format!("{url} is there twice, {:?}", item.residence).into());
            }
            seen.entry(url).or_default().push_str(&state);
        }
        Ok(seen)
    }
}

fn deleted_item(deleted: &Deleted) -> String {
    format!("{deleted:?}").chars().take(140).collect()
}

/// The rows of the queue, each as a line, whole.
fn outbox_rows(connection: &Connection) -> Result<Vec<String>, LibraryError> {
    Ok(connection
        .prepare(
            "SELECT json_array(id, item_id, remote_id, action, data, created_at, attempts,
                               not_before, sent_at)
             FROM outbox ORDER BY id",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// One history; answers its log when something went wrong.
async fn run(seed: u64, mode: Mode) -> Result<(), String> {
    let mut history = History {
        app: App::new().await.map_err(|error| error.to_string())?,
        flight: false,
        dice: Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
        undo: Vec::new(),
        log: Vec::new(),
        mode,
        names: 0,
    };
    if mode.unclean {
        for n in 0..6 {
            let clean = format!("https://example.org/{n}");
            history
                .app
                .server
                .redirect(&format!("{clean}?utm=1"), &clean);
        }
    }
    let result = live(&mut history).await;
    result.map_err(|error| format!("seed {seed}: {error}\n{}", history.log.join("\n")))
}

async fn live(history: &mut History) -> Result<(), String> {
    let (others, flight) = (history.mode.others, history.mode.flight);
    let text = |error: Box<dyn Error>| error.to_string();
    for _ in 0..30 {
        let what = history.dice.roll(12);
        let rare = what == 5 && flight && history.dice.roll(3) == 0;
        match what {
            5 if rare => match history.dice.roll(3) {
                0 => history.switch().await.map_err(text)?,
                _ => history.rename().await.map_err(text)?,
            },
            0..=5 => history.user().await.map_err(text)?,
            6 => history.take_back().await.map_err(text)?,
            9 | 10 if flight && history.dice.roll(3) > 0 => {
                history.eventful_push().await?;
            }
            7 if others => history.other_app().await.map_err(text)?,
            8 => history.trouble(),
            9 | 10 => {
                let before = history.kept().await.map_err(text)?;
                let pushed = history.app.push().await.map_err(text)?;
                history.log.push(format!("{pushed:?}"));
                history.check("the push", &before).await?;
            }
            11 => {
                let before = history.kept().await.map_err(text)?;
                history.app.pull().await.map_err(text)?;
                history.log.push("pull".to_owned());
                history.check("the pull", &before).await?;
            }
            _ => {}
        }
        let seconds = [1, 1, 20, 300, 30_000][history.dice.roll(5)];
        history.app.advance(seconds);
    }
    let before = history.kept().await.map_err(text)?;
    history.app.server.clear_failures();
    account::set_sync(&history.app.library, true)
        .await
        .map_err(|error| error.to_string())?;
    history.log.push("the end".to_owned());
    history.app.sync().await.map_err(text)?;
    if !others {
        let after = history.kept().await.map_err(text)?;
        // With addresses that Instapaper cleans, a page may be more than the
        // user had (see `check`), but never less.
        let lost = before.keys().any(|page| !after.contains_key(page));
        if lost || (after != before && !history.mode.unclean) {
            return Err(format!(
                "the user had\n{before:#?}\nand now has\n{after:#?}"
            ));
        }
    }
    Ok(())
}

async fn run_all(seeds: std::ops::Range<u64>, mode: Mode) -> TestResult {
    let mut failed = Vec::new();
    let total = seeds.end - seeds.start;
    for seed in seeds {
        // An assertion of the harness is a failure of its history too.
        let thread = LocalSet::new();
        let history = thread.spawn_local(run(seed, mode));
        let history = thread.run_until(history).await;
        match history {
            Ok(Ok(())) => {}
            Ok(Err(error)) => failed.push((seed, error)),
            Err(error) => failed.push((seed, format!("seed {seed}: {error}"))),
        }
    }
    let shortest = failed.iter().min_by_key(|(_, error)| error.len());
    match shortest {
        None => Ok(()),
        Some((_, error)) => {
            let seeds: Vec<u64> = failed.iter().map(|(seed, _)| *seed).collect();
            let all = format!("{} of {total} failed, seeds {seeds:?}", failed.len());
            Err(format!("{all}; the shortest:\n{error}").into())
        }
    }
}

#[tokio::test]
async fn nothing_the_user_did_is_lost() -> TestResult {
    run_all(0..40, ALONE).await
}

#[tokio::test]
async fn with_other_apps_the_library_ends_like_instapaper() -> TestResult {
    run_all(0..40, OTHERS).await
}

/// Instapaper cleans an address, so the same page is two articles for a while.
#[tokio::test]
async fn with_addresses_that_instapaper_cleans_nothing_the_user_has_is_lost() -> TestResult {
    run_all(0..40, CLEANED).await?;
    run_all(0..40, OTHERS_CLEANED).await
}

/// The user acts, undoes and renames while a request is on its way, and the
/// push is cut short, so that every state of a push meets every action.
#[tokio::test]
async fn with_actions_during_a_request_nothing_the_user_has_is_lost() -> TestResult {
    run_all(0..40, IN_FLIGHT).await?;
    run_all(0..40, OTHERS_IN_FLIGHT).await
}

/// Histories that failed once, each of a story that has a test of its own.
///
/// - 3,376 and 4,767: the pull knew nothing of the folder that the user deleted
///   while its creation was on its way, and brought it back under another id;
///   the user put an article in it, and the delete, which looks for the folder
///   by its title, took it away again
///   (`a_folder_deleted_with_its_creation_unknown_does_not_come_back`).
/// - The others, of a review: a delete of a bookmark that went out after the
///   save had made it again, and two tags that a pull joined (`losses.rs`).
#[tokio::test]
async fn the_histories_that_found_a_loss_come_back_end_well() -> TestResult {
    run_all(3_376..3_377, ALONE).await?;
    run_all(4_767..4_768, ALONE).await?;
    for seed in [61_496, 62_083] {
        run_all(seed..seed + 1, IN_FLIGHT).await?;
    }
    for seed in [70_631, 71_473, 72_059] {
        run_all(seed..seed + 1, OTHERS_IN_FLIGHT).await?;
    }
    Ok(())
}

/// 2,000 histories of each kind, to run now and then:
/// `make test TEST_ARGS='-p lectern-core --lib histories::many_histories -- --ignored'`.
/// Each is a test of its own, so that they run together, and one that finds a
/// failure does not hide the others.
mod many {
    use super::*;

    const HOW_MANY: u64 = 2_000;

    macro_rules! many {
        ($name:ident, $mode:expr, $first:expr) => {
            #[tokio::test]
            #[ignore = "takes minutes"]
            async fn $name() -> TestResult {
                run_all($first..$first + HOW_MANY, $mode).await
            }
        };
    }

    many!(many_histories_alone, ALONE, 100);
    many!(many_histories_with_other_apps, OTHERS, 10_100);
    many!(many_histories_with_cleaned_addresses, CLEANED, 20_100);
    many!(
        many_histories_with_other_apps_and_cleaned_addresses,
        OTHERS_CLEANED,
        30_100
    );
    many!(many_histories_in_flight, IN_FLIGHT, 40_100);
    many!(
        many_histories_with_other_apps_in_flight,
        OTHERS_IN_FLIGHT,
        50_100
    );
}
