// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! To Read: the local library of everything the user set aside, in SQLite,
//! with FTS5 and the text in Markdown (DEC-020 and DEC-021).
//!
//! One thread owns the connection (`connection.rs`, TAR-038), and the rest
//! of the core reaches it through a channel, without blocking the async
//! runtime. Each module writes the SQL of its own tables through it: items
//! (TAR-050), tags (TAR-051), folders (TAR-052), settings (TAR-053),
//! content (TAR-054) and the search (TAR-055). The schema is in
//! `schema.rs`, the shared values in `types.rs`.

pub mod connection;
pub mod content;
pub mod folders;
pub mod images;
pub mod items;
pub mod place;
pub mod schema;
pub mod search;
pub mod settings;
pub mod tags;
#[cfg(test)]
pub(crate) mod testing;
pub mod types;

/// Why the library failed. No variant holds a value of the database (a URL,
/// a title) or a path.
///
/// The connection (TAR-038) turns a `rusqlite` error into one of these, as
/// `From<rusqlite::Error>`; its message can quote the database's values, so
/// only the kind is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LibraryError {
    /// SQLite failed: the file could not be opened, is damaged or read-only,
    /// the disk is full. `code` is SQLite's extended result code.
    #[error("the library's database failed (SQLite code {code})")]
    Sqlite { code: i32 },
    /// The database could not be brought to the latest schema, or it is
    /// newer than this version of Lectern.
    #[error("the library's database could not be brought to the current schema")]
    Migration,
    /// No such item, folder, tag or row.
    #[error("not in the library")]
    NotFound,
    /// The value is already taken: a folder's title, a tag's name, or an id
    /// of Instapaper that another item, folder or tag has.
    #[error("already in the library")]
    Duplicate,
    /// An item on Instapaper cannot go into a folder that lives only in
    /// Lectern (DEC-052).
    #[error("an item on Instapaper cannot go into a folder only in Lectern")]
    LocalFolder,
    /// A folder on Instapaper cannot be renamed from Lectern: the API has no
    /// call for it (DEC-052).
    #[error("a folder on Instapaper cannot be renamed")]
    RemoteFolder,
    /// A stored value could not be read as its type, such as an unknown
    /// code.
    #[error("a value in the library's database could not be read")]
    InvalidData,
    /// A statement does not fit the schema or its parameters: a bug.
    #[error("a statement of the library is wrong")]
    Statement,
    /// The database's thread has stopped, or did not answer.
    #[error("the library's database is closed")]
    Closed,
}
