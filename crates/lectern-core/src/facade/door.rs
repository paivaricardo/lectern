// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! [`Door`]: every command and query of the core, with what each promises.
//! [`AppCore`](super::AppCore) is a `Deref` to it, so a screen calls them as
//! methods of the core and never imports the trait.
//!
//! The trait is object safe and stays: `AppCore` holds an `Arc<dyn Door>`, so
//! no generic type reaches an interface, and a test of a screen may give it a
//! door of its own. [`Core`](super::Core) implements it; `open` is not here
//! (it builds the real parts, which a trait cannot name): it is
//! `AppCore::open`.
//!
//! A method that part B has not written yet answers
//! [`FacadeError::Unwritten`](super::FacadeError::Unwritten); the signature
//! and what it promises are final.
//!
//! # What every method promises
//!
//! - **It does not wait.** It returns a [`Task`] or an [`Attempt`] whose work
//!   is already running on the runtime that the core was given, or a value it
//!   had at hand. The thread of GTK calls it from a handler and hands the
//!   answer to `spawn_local`, or to `oneshot_command`; see `plans/TAR-060.md`
//!   for the example.
//! - **It never has a sentence.** The answer is a typed value or a
//!   [`FacadeError`](super::FacadeError); the screen words it.
//! - **A command is a [`Task`].** It runs to its end even if its answer is
//!   dropped. A query, and an account attempt whose dialog may close, is an
//!   [`Attempt`]: dropping it stops it.
//! - **A command says what changed by an event**, once it is done: the screen
//!   changes its list on the event, and uses the answer for what it alone
//!   needs (the [`UndoId`] of its toast, the id of the new article).
//!
//! # With no network, with the switch off, with no account
//!
//! The library is the app. A command on an article of the library always
//! works: with the switch off, with no account, or offline, it is written to
//! the library and, if the article lives on Instapaper, queued for the day it
//! can go (DEC-056). Nothing leaves the machine unless an account is
//! connected, the switch is on and the network is there. What does need them
//! answers with [`FacadeError::Offline`](super::FacadeError::Offline),
//! [`NotConnected`](super::FacadeError::NotConnected) or
//! [`SyncOff`](super::FacadeError::SyncOff), without trying. `Offline` comes
//! before a refused token: with no network the token is not asked about.
//!
//! # The order of the commands
//!
//! **Commands reach the library in the order they were called**, from one
//! thread, with nobody waiting for anybody: `set_liked(item, true)` followed by
//! `set_liked(item, false)` ends not liked, always. The core takes the place of
//! a command in a queue inside the method, before the work is spawned, and the
//! work waits for its turn (see [`order`](super::order)). A command whose
//! answer is dropped keeps its place, and one that panics gives it up. The
//! commands of the account (`connect`, `replace_account`, `disconnect`,
//! `finish_disconnect`, `set_sync`, the undo of a disconnect) are in a queue of
//! their own, in the order asked, each after the one before has ended, and wait
//! for the cycle that is running to stop. `undo` and `undo_last` take their
//! place in both, since they do not know what they undo until their turn.
//! Queries are not in a queue: they read the library as it is when they run. A
//! `search` that is still running is stopped by the next one.

use super::account::{Connection, Disconnected, Question, Unsynced};
use super::answer::{Saved, Search};
use super::events::Events;
use super::input::{Address, Destination, Document, Fraction, Name, SaveTo};
use super::row::{ArticleText, FolderEntry, MoveChoices, Page, Row, Sidebar};
use super::state::{Network, Settings, Status};
use super::task::{Attempt, Task};
use super::undo::{UndoId, UndoKind, Undone};
use crate::content::images::CachedImage;
use crate::library::items::Cursor;
use crate::library::search::Scope;
use crate::library::settings::SyncInterval;
use crate::library::tags::TagCount;
use crate::library::types::{Folder, FolderId, Item, ItemId, Tag, TagId, View};
use crate::secrets::Secret;

/// Every command and query of the core. See the [module](self).
///
/// `Send + Sync`, so that `AppCore` holds it in an `Arc` and every thread
/// calls it.
pub trait Door: Send + Sync {
    // --- Closing ------------------------------------------------------------

    /// Closes the core, in order: new calls answer
    /// [`FacadeError::Closed`](super::FacadeError::Closed); what writes the
    /// library or the keyring ends; the queries and the downloads stop; a
    /// disconnect that can still be undone has its token deleted; the library
    /// closes and its file is free; the streams of events end. The answer
    /// comes after all that. The interface calls it when the last window
    /// closes, and only then stops the runtime.
    fn close(&self) -> Task<()>;

    // --- What the interface tells the core ----------------------------------

    /// Whether the machine has the network, as the interface knows it
    /// (`NetworkManager`, the portal). Does not wait. Going offline stops the
    /// cycle that runs; coming back starts one. The first value is
    /// [`Network::Online`].
    fn set_network(&self, network: Network);

    // --- What the interface follows (none of these waits) -------------------

    /// A subscription to the events. Its first event is always
    /// [`Event::Reload`](super::Event::Reload); read [`events`](super::events)
    /// for the protocol.
    fn subscribe(&self) -> Events;

    /// How the sync stands now: the last [`Event::Status`](super::Event::Status),
    /// or what the core read when it opened.
    fn status(&self) -> Status;

    /// What Ctrl+Z would undo now, `None` when there is nothing.
    fn last_undo(&self) -> Option<UndoKind>;

    /// Whether `undo(id)` has something to undo: the entry is in the list. A
    /// toast asks it before it shows its button again, and a menu before it is
    /// sensitive.
    fn can_undo(&self, id: UndoId) -> bool;

    // --- Queries that only read the library (never touch the network) -------

    /// The counts of the lists, the folders in order and the `top_tags` tags
    /// that are used most, only the ones that have articles. `open_tag` is the
    /// tag whose list the screen shows: its count comes in
    /// [`Sidebar::open_tag`](super::row::Sidebar::open_tag) even when it is not
    /// among the first, or has no article any more.
    fn sidebar(&self, top_tags: usize, open_tag: Option<TagId>) -> Attempt<Sidebar>;

    /// The folders, in order, as "Move to Folder…" lists them.
    fn folders(&self) -> Attempt<Vec<Folder>>;

    /// The folders with how many articles each has.
    fn folder_entries(&self) -> Attempt<Vec<FolderEntry>>;

    /// The tags whose names start with `prefix` (the case ignored in every
    /// alphabet), at most `limit`, the most used first: for the field that adds
    /// a tag. With an empty prefix, the most used. Tags with no article are
    /// here: the field may use them.
    fn tags(&self, prefix: String, limit: usize) -> Attempt<Vec<TagCount>>;

    /// Where the article may go, and where it is.
    /// [`LibraryError::NotFound`](crate::library::LibraryError::NotFound) if
    /// there is no such article.
    fn move_choices(&self, item: ItemId) -> Attempt<MoveChoices>;

    /// The article saved from this address, if there is one: "already in your
    /// library". Looks the address up the way a save writes it.
    fn item_for_address(&self, address: &Address) -> Attempt<Option<Item>>;

    /// The settings of the core.
    fn settings(&self) -> Attempt<Settings>;

    // --- Lists --------------------------------------------------------------

    /// A page of `view`, newest first, with at most `limit` rows, from the
    /// start or after `after` (the `next` of the page before). Never touches
    /// the network. Offline or not, the same.
    ///
    /// The order is [`Position`](super::list::Position)'s, and what a screen
    /// has loaded is a [`Stretch`](super::list::Stretch): to reload it, ask for
    /// as many rows as it holds, **and at least one page**, not for the first
    /// page: a list that was empty holds none, and a `limit` of 0 would answer
    /// no row for ever, so it would never fill again.
    fn list(&self, view: View, after: Option<Cursor>, limit: u32) -> Attempt<Page>;

    /// These articles as rows, in the order asked; the ones that are no longer
    /// in the library are left out. What a screen asks after
    /// [`Articles::Changed`](super::events::Articles).
    fn rows(&self, items: Vec<ItemId>) -> Attempt<Vec<Row>>;

    /// One article as a row. [`LibraryError::NotFound`] if it is gone.
    ///
    /// [`LibraryError::NotFound`]: crate::library::LibraryError::NotFound
    fn item(&self, item: ItemId) -> Attempt<Row>;

    /// Searches `scope` for what the user typed: `None` when it has no word to
    /// search for (the screen shows no results, not an empty list). One
    /// search runs at a time; asking for another stops the one before. Never
    /// touches the network.
    ///
    /// A search that the next one replaced, while it waited for its turn,
    /// answers `Ok(None)` too, without having searched: it is no answer to
    /// show. A screen that asks at each keystroke drops the old [`Attempt`],
    /// which stops it, and never sees that answer; one that keeps it compares
    /// with the last text it asked for and drops what is not for it.
    fn search(&self, scope: Scope, typed: String) -> Attempt<Option<Search>>;

    /// A page of the rows of a search: from the place `start`, at most `limit`.
    fn search_page(&self, search: Search, start: usize, limit: usize) -> Attempt<Vec<Row>>;

    // --- Reading ------------------------------------------------------------

    /// The text of an article, to read.
    ///
    /// - A text in the library is [`ArticleText::Ready`], at once, with or
    ///   without the network.
    /// - **With no stored text and the network there, it is fetched now, from
    ///   wherever the article is** (the parse of Instapaper for an article that
    ///   lives there while the account works, the page by its URL otherwise: an
    ///   article that lives on Instapaper with the switch off is fetched from
    ///   its page too), and the answer is `Ready`. If it cannot be fetched,
    ///   the `Err` says why: the network, a refusal, a page with no article in
    ///   it. An article with no source at all (a bookmark that Instapaper holds
    ///   privately, with no URL) is [`ArticleText::Unavailable`].
    /// - **Offline** with no stored text it is [`ArticleText::NotDownloaded`],
    ///   not an error (DEC-055): "Not Downloaded Yet".
    /// - A stored text that cannot be read is [`ArticleText::Damaged`].
    ///
    /// After a `Ready`, the images that the cache lacks are fetched in the
    /// background, and [`Event::Downloaded`](super::Event::Downloaded) with
    /// [`Came::Images`](super::events::Came::Images) says when some came: then
    /// the reader asks [`image`](Self::image) again for the ones that were
    /// missing, and **never `text` again**. A text that was fetched by this
    /// call sends [`Came::Text`](super::events::Came::Text) for the lists.
    fn text(&self, item: ItemId) -> Attempt<ArticleText>;

    /// The image the text cites at this address, if the cache has it. The
    /// file is only to be read.
    fn image(&self, address: String) -> Attempt<Option<CachedImage>>;

    /// Throws the stored text away and fetches it again: the answer to a
    /// [`ArticleText::Damaged`]. Offline it answers
    /// [`FacadeError::Offline`](super::FacadeError::Offline) and changes
    /// nothing; an article with no source to fetch from changes nothing
    /// either, since the text is thrown away only when there is a place to get
    /// it again.
    fn download_again(&self, item: ItemId) -> Task<()>;

    // --- Saving -------------------------------------------------------------

    /// Saves the page at `address` in To Read. With an account and the switch
    /// on (and `to` not [`SaveTo::LecternOnly`]) the article lives on
    /// Instapaper and the save is queued, and goes when the network is there
    /// and the hold-back of Undo has passed; otherwise it lives only in
    /// Lectern, its text is extracted here, and no call to Instapaper is made.
    /// `SaveTo::LecternOnly` also marks the article as one the user chose to
    /// keep in Lectern, so that turning the sync on later does not ask about
    /// it. An address that is already in the library is not saved twice
    /// ([`Saved::Already`], with where it is and the title of its folder).
    /// Offline, the article is in the list at once and has no text until the
    /// next cycle.
    fn save_url(&self, address: Address, to: SaveTo) -> Task<Saved>;

    /// Saves a plain text or Markdown file as an article. With an account and
    /// the switch on the file also goes to Instapaper, which takes it only
    /// for a Premium account (else a [`Notice`](super::notice::Notice) says
    /// that the article is only in Lectern); otherwise it stays in Lectern.
    /// There is no "only in Lectern" choice for a file: the screen offers
    /// none.
    fn upload(&self, document: Document) -> Task<Saved>;

    // --- Changing an article ------------------------------------------------

    /// Puts the article in the Inbox, the Archive or a folder. A folder only
    /// in Lectern does not take an article that lives on Instapaper
    /// ([`LibraryError::LocalFolder`]; `move_choices` says so beforehand); one
    /// that lives only in Lectern may go there, and then it is no longer one
    /// that the question of turning the sync on asks about (the folder is a
    /// choice too). The same place is not an error: nothing changes and the
    /// entry of Undo is not made, so the answer is `None`.
    ///
    /// [`LibraryError::LocalFolder`]: crate::library::LibraryError::LocalFolder
    fn move_to(&self, item: ItemId, to: Destination) -> Task<Option<UndoId>>;

    /// Puts the article in Favorites, or takes it out.
    fn set_liked(&self, item: ItemId, liked: bool) -> Task<Option<UndoId>>;

    /// Puts a tag on the article, making the tag if there is none of that
    /// name (the case of ASCII letters ignored). `None` when it already had it.
    fn add_tag(&self, item: ItemId, name: Name) -> Task<Option<UndoId>>;

    /// Takes a tag off the article. `None` when it did not have it.
    fn remove_tag(&self, item: ItemId, tag: TagId) -> Task<Option<UndoId>>;

    /// Deletes the article, with its text and tags. Brought back by the undo
    /// the answer names, for as long as the app is open, with the choice to
    /// keep it in Lectern that it had.
    fn delete(&self, item: ItemId) -> Task<UndoId>;

    /// Records how far the reader has got, with the two numbers of
    /// `design/spec/reader.md` ("Progress"): the **place**, the first visible
    /// line, which is where to resume and what goes to Instapaper (a finished
    /// article sends 1); and what was **seen**, the last visible line, which
    /// the row, the thin line and the minutes show (it never goes to
    /// Instapaper, and it is 1 when the article is finished).
    ///
    /// What was seen is never behind the place: a `seen` below `place` is
    /// raised to it. Going back in the text lowers `seen`; a place that comes
    /// from Instapaper and is further on takes `seen` along, and one that is
    /// behind leaves it where it is. The time of the place is the clock's, or
    /// one second after the stored one if the clock is not later, so that a
    /// position is never older than the one it replaces. Has no entry of Undo
    /// and no event beyond the article's own change.
    fn record_progress(&self, item: ItemId, place: Fraction, seen: Fraction) -> Task<()>;

    // --- Folders and tags ---------------------------------------------------

    /// Creates a folder, at the end of the list. It lives on Instapaper when
    /// an account is connected and the switch is on, and only in Lectern
    /// otherwise. [`LibraryError::Duplicate`] when the name is taken.
    ///
    /// [`LibraryError::Duplicate`]: crate::library::LibraryError::Duplicate
    fn create_folder(&self, name: Name) -> Task<Folder>;

    /// Renames a folder that lives only in Lectern
    /// ([`LibraryError::RemoteFolder`] for one on Instapaper, whose API has no
    /// call for it).
    ///
    /// [`LibraryError::RemoteFolder`]: crate::library::LibraryError::RemoteFolder
    fn rename_folder(&self, folder: FolderId, name: Name) -> Task<UndoId>;

    /// Deletes a folder; its articles go back to the Inbox. Undo brings both
    /// back.
    fn delete_folder(&self, folder: FolderId) -> Task<UndoId>;

    /// Puts the folders in this order. Tolerant, as the library is: a folder
    /// that is gone is skipped, one named twice counts once (the first), and
    /// one left out keeps its place after the others, so that a reorder made
    /// from an older list is fine. Undo puts the order back as it was.
    fn reorder_folders(&self, order: Vec<FolderId>) -> Task<UndoId>;

    /// Creates a tag with no article. [`LibraryError::Duplicate`] when the
    /// name is taken.
    ///
    /// [`LibraryError::Duplicate`]: crate::library::LibraryError::Duplicate
    fn create_tag(&self, name: Name) -> Task<Tag>;

    /// Renames a tag. `None` when it already had the name. Another tag with
    /// the name is [`LibraryError::Duplicate`].
    ///
    /// [`LibraryError::Duplicate`]: crate::library::LibraryError::Duplicate
    fn rename_tag(&self, tag: TagId, name: Name) -> Task<Option<UndoId>>;

    // --- Undo ---------------------------------------------------------------

    /// Undoes the entry the toast was shown for. The entry leaves the list
    /// when this starts, and comes back to its place if the undo fails.
    /// [`LibraryError::NotFound`] when there is no such entry (it was undone,
    /// or it was dropped: the toast should have been hidden by
    /// [`Event::UndoGone`](super::Event::UndoGone); [`can_undo`](Self::can_undo)
    /// says). The answer says where the article is now, with its folder's
    /// title. The undo of a delete puts back the choice to keep the article in
    /// Lectern; the undo of a disconnect asks nothing about the articles.
    ///
    /// [`LibraryError::NotFound`]: crate::library::LibraryError::NotFound
    fn undo(&self, id: UndoId) -> Task<Undone>;

    /// Undoes the last entry (Ctrl+Z); `None` when the list is empty.
    ///
    /// The last entry is the one that is last when this runs, in the order of
    /// the calls. A disconnect that is still running has no entry yet (it
    /// makes it when it ends), so a Ctrl+Z called right after
    /// [`disconnect`](Self::disconnect) undoes the change before it, not the
    /// disconnect; the toast of the disconnect is what undoes it, by
    /// [`undo`](Self::undo).
    fn undo_last(&self) -> Task<Option<Undone>>;

    // --- The account --------------------------------------------------------

    /// Connects the account of this token, and turns the switch on.
    ///
    /// Dropping the answer while the account's call is under way **does not
    /// leave the core as it was**: a `connect` dropped too late ends connected
    /// (the account's own call has gone through, and the library says so). The
    /// core repairs what the drop leaves (the next account command finds a
    /// consistent state, and `Reload` is sent if the account changed), so a
    /// dialog that closes is safe, but it may close on an account that is
    /// connected.
    ///
    /// Offline: [`FacadeError::Offline`](super::FacadeError::Offline), without
    /// trying. The token is refused:
    /// [`FacadeError::InvalidToken`](super::FacadeError::InvalidToken). A
    /// token of another account than the one whose articles are in the library
    /// is [`Connection::OtherAccount`], with a [`Question`] that the user
    /// answers with [`replace_account`](Self::replace_account) or by dropping
    /// it. Connected, the answer carries the question of the articles that live
    /// only in Lectern ([`Unsynced`]).
    fn connect(&self, token: Secret) -> Attempt<Connection>;

    /// Replaces the account: the articles of the old one, and the changes not
    /// sent, leave the library; the list of Undo is cleared. Only after the
    /// user answered a [`Question`]. If the library changed since the question
    /// was asked, nothing is replaced and the answer is
    /// [`Connection::OtherAccount`] again, with a new [`Question`] that says
    /// how it stands now; otherwise it is [`Connection::Connected`].
    fn replace_account(&self, question: Question) -> Attempt<Connection>;

    /// Disconnects the account. It stops the cycle, sends what waits if the
    /// network is there and the switch is on (what does not go up waits for
    /// the same account), and disconnects even if not all went. The articles
    /// stay as local copies. The answer holds the [`UndoId`] of the toast.
    fn disconnect(&self) -> Task<Disconnected>;

    /// The toast of the disconnect `undo` closed without an Undo: the token
    /// leaves the keyring. After an Undo of the disconnect, or when that entry
    /// is gone for any reason (the app was closed and opened again, or another
    /// connection began), it does nothing: it never takes a token that was
    /// given back. A late close of an old toast does not delete the token of a
    /// second disconnect either: it acts only if `undo` is the entry that
    /// undoes the account's present disconnect.
    fn finish_disconnect(&self, undo: UndoId) -> Task<()>;

    /// The switch "Sync with Instapaper". Turning it on with an account
    /// connected starts a cycle, and answers the question of the articles that
    /// live only in Lectern ([`Unsynced`]; `None` when there is none to ask
    /// about, and always `None` when turning it off); turning it off stops the
    /// cycle that runs and keeps what waits. With no account:
    /// [`FacadeError::NotConnected`].
    ///
    /// The cycle does not wait for the answer to the question: it sends what
    /// the user had already chosen to send, and the articles of the question
    /// stay where they are until [`answer_unsynced`](Self::answer_unsynced).
    ///
    /// [`FacadeError::NotConnected`]: super::FacadeError::NotConnected
    fn set_sync(&self, on: bool) -> Task<Option<Unsynced>>;

    /// The answer to the question of turning the sync on: `send` is "Send
    /// them", and each article is queued to go to Instapaper as a new save
    /// (the ones that cannot go any more, because they were deleted or moved
    /// to a folder only in Lectern since, are left); not `send` is "Keep in
    /// Lectern", and each article is marked as one the user chose to keep
    /// there, for good: nothing asks about it again. "Once" is per article, and
    /// nothing else remembers the answer.
    fn answer_unsynced(&self, unsynced: Unsynced, send: bool) -> Task<()>;

    /// "Check for New Items".
    fn set_sync_interval(&self, interval: SyncInterval) -> Task<()>;

    /// Asks for a cycle now (Sync Now, Ctrl+R): send, receive, download. The
    /// answer is that it was asked for; its course and end are events.
    /// Offline, [`FacadeError::Offline`](super::FacadeError::Offline); with no
    /// account, [`FacadeError::NotConnected`](super::FacadeError::NotConnected);
    /// with the switch off, [`FacadeError::SyncOff`](super::FacadeError::SyncOff).
    /// While a cycle runs, it asks for nothing more and answers `Ok`.
    ///
    /// What the token says, in this order: **offline answers `Offline` before
    /// anything else**, a refused token answers
    /// [`FacadeError::InvalidToken`](super::FacadeError::InvalidToken) without
    /// trying (the user gives a new one in Preferences), and a token that the
    /// keyring could not read ([`Token::Unreadable`](super::state::Token)) is
    /// read again first: if it comes, the cycle runs; if it does not, the
    /// answer is the keyring's error.
    fn sync_now(&self) -> Task<()>;
}
