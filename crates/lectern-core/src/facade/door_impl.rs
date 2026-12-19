// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `Core` as a [`Door`]: every method delegates to the method of the same name
//! that is written in the file of its area, so that no file is edited by two
//! executors. This file is final: part B changes the bodies in the area files,
//! never this one.

use super::account::{Connection, Disconnected, Question, Unsynced};
use super::answer::{Saved, Search};
use super::app::Core;
use super::door::Door;
use super::events::Events;
use super::input::{Address, Destination, Document, Fraction, Name, SaveTo};
use super::row::{ArticleText, FolderEntry, MoveChoices, Page, Row, Sidebar};
use super::state::{Network, Settings, Status};
use super::task::{Attempt, Task};
use super::undo::{UndoId, UndoKind, Undone};
use crate::content::images::CachedImage;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::items::Cursor;
use crate::library::search::Scope;
use crate::library::settings::SyncInterval;
use crate::library::tags::TagCount;
use crate::library::types::{Folder, FolderId, Item, ItemId, Tag, TagId, View};
use crate::secrets::{Secret, SecretStore};

impl<C, S> Door for Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    fn close(&self) -> Task<()> {
        Core::close(self)
    }

    fn set_network(&self, network: Network) {
        Core::set_network(self, network);
    }

    fn subscribe(&self) -> Events {
        Core::subscribe(self)
    }

    fn status(&self) -> Status {
        Core::status(self)
    }

    fn last_undo(&self) -> Option<UndoKind> {
        Core::last_undo(self)
    }

    fn can_undo(&self, id: UndoId) -> bool {
        Core::can_undo(self, id)
    }

    fn sidebar(&self, top_tags: usize, open_tag: Option<TagId>) -> Attempt<Sidebar> {
        Core::sidebar(self, top_tags, open_tag)
    }

    fn folders(&self) -> Attempt<Vec<Folder>> {
        Core::folders(self)
    }

    fn folder_entries(&self) -> Attempt<Vec<FolderEntry>> {
        Core::folder_entries(self)
    }

    fn tags(&self, prefix: String, limit: usize) -> Attempt<Vec<TagCount>> {
        Core::tags(self, prefix, limit)
    }

    fn move_choices(&self, item: ItemId) -> Attempt<MoveChoices> {
        Core::move_choices(self, item)
    }

    fn item_for_address(&self, address: &Address) -> Attempt<Option<Item>> {
        Core::item_for_address(self, address)
    }

    fn settings(&self) -> Attempt<Settings> {
        Core::settings(self)
    }

    fn connect(&self, token: Secret) -> Attempt<Connection> {
        Core::connect(self, token)
    }

    fn replace_account(&self, question: Question) -> Attempt<Connection> {
        Core::replace_account(self, question)
    }

    fn disconnect(&self) -> Task<Disconnected> {
        Core::disconnect(self)
    }

    fn finish_disconnect(&self, undo: UndoId) -> Task<()> {
        Core::finish_disconnect(self, undo)
    }

    fn set_sync(&self, on: bool) -> Task<Option<Unsynced>> {
        Core::set_sync(self, on)
    }

    fn set_sync_interval(&self, interval: SyncInterval) -> Task<()> {
        Core::set_sync_interval(self, interval)
    }

    fn sync_now(&self) -> Task<()> {
        Core::sync_now(self)
    }

    fn save_url(&self, address: Address, to: SaveTo) -> Task<Saved> {
        Core::save_url(self, address, to)
    }

    fn upload(&self, document: Document) -> Task<Saved> {
        Core::upload(self, document)
    }

    fn answer_unsynced(&self, unsynced: Unsynced, send: bool) -> Task<()> {
        Core::answer_unsynced(self, unsynced, send)
    }

    fn move_to(&self, item: ItemId, to: Destination) -> Task<Option<UndoId>> {
        Core::move_to(self, item, to)
    }

    fn set_liked(&self, item: ItemId, liked: bool) -> Task<Option<UndoId>> {
        Core::set_liked(self, item, liked)
    }

    fn add_tag(&self, item: ItemId, name: Name) -> Task<Option<UndoId>> {
        Core::add_tag(self, item, name)
    }

    fn remove_tag(&self, item: ItemId, tag: TagId) -> Task<Option<UndoId>> {
        Core::remove_tag(self, item, tag)
    }

    fn delete(&self, item: ItemId) -> Task<UndoId> {
        Core::delete(self, item)
    }

    fn record_progress(&self, item: ItemId, place: Fraction, seen: Fraction) -> Task<()> {
        Core::record_progress(self, item, place, seen)
    }

    fn create_folder(&self, name: Name) -> Task<Folder> {
        Core::create_folder(self, name)
    }

    fn rename_folder(&self, folder: FolderId, name: Name) -> Task<UndoId> {
        Core::rename_folder(self, folder, name)
    }

    fn delete_folder(&self, folder: FolderId) -> Task<UndoId> {
        Core::delete_folder(self, folder)
    }

    fn reorder_folders(&self, order: Vec<FolderId>) -> Task<UndoId> {
        Core::reorder_folders(self, order)
    }

    fn create_tag(&self, name: Name) -> Task<Tag> {
        Core::create_tag(self, name)
    }

    fn rename_tag(&self, tag: TagId, name: Name) -> Task<Option<UndoId>> {
        Core::rename_tag(self, tag, name)
    }

    fn undo(&self, id: UndoId) -> Task<Undone> {
        Core::undo(self, id)
    }

    fn undo_last(&self) -> Task<Option<Undone>> {
        Core::undo_last(self)
    }

    fn list(&self, view: View, after: Option<Cursor>, limit: u32) -> Attempt<Page> {
        Core::list(self, view, after, limit)
    }

    fn rows(&self, items: Vec<ItemId>) -> Attempt<Vec<Row>> {
        Core::rows(self, items)
    }

    fn item(&self, item: ItemId) -> Attempt<Row> {
        Core::item(self, item)
    }

    fn search(&self, scope: Scope, typed: String) -> Attempt<Option<Search>> {
        Core::search(self, scope, typed)
    }

    fn search_page(&self, search: Search, start: usize, limit: usize) -> Attempt<Vec<Row>> {
        Core::search_page(self, search, start, limit)
    }

    fn text(&self, item: ItemId) -> Attempt<ArticleText> {
        Core::text(self, item)
    }

    fn image(&self, address: String) -> Attempt<Option<CachedImage>> {
        Core::image(self, address)
    }

    fn download_again(&self, item: ItemId) -> Task<()> {
        Core::download_again(self, item)
    }
}
