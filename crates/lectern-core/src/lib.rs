// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The core of Lectern: everything that is not a screen.
//!
//! Rules for this crate:
//!
//! - no dependency on GTK, GLib, GIO, relm4 or WebKit, and none of their
//!   types in the public API, so that another interface can reuse the core;
//! - no text for the user: the core returns typed values and typed errors,
//!   and the interface turns them into translated words.
//!
//! The modules: `facade`, the one door the interfaces use; `library`, To Read
//! in SQLite; `instapaper`, the API v2 behind traits; `sync`, the two
//! together; `content`, the text and images of an article; `secrets`, the
//! keyring behind a trait; `net`, what the HTTP clients share; `reader`, what
//! the reading screen needs; and `date`.

pub mod content;
pub mod date;
pub mod facade;
pub mod instapaper;
pub mod library;
pub mod net;
pub mod reader;
pub mod secrets;
pub mod sync;
#[cfg(test)]
mod testing;
