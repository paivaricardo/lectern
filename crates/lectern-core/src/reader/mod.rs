// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The reader's side of the core: what the reading screen needs and no
//! screen should know. The contract of Stage 4, written by TAR-088; five
//! tasks write the bodies at once, each in its own files, and none of them
//! edits this one.
//!
//! No GTK, GLib, GIO, relm4 or WebKit here (rule 8 of the project), and no
//! text for the user: typed values and [`ReaderError`]. The interface reaches
//! all of it through [`ReaderDoor`](crate::facade::ReaderDoor), which has the
//! same files, one by one, in `facade/reader/`.
//!
//! | File | Owner | What it is |
//! | --- | --- | --- |
//! | `error.rs`, `settings.rs` | TAR-088 | the error, and the reading settings with their ranges, keys and CSS names |
//! | `protocol.rs` | TAR-089 | the messages between the page and the app |
//! | `scheme.rs`, `assets.rs`, `csp.rs` | TAR-091 | the `lectern://` scheme: routes, answers, the files of the reader, the headers |
//! | `page.rs`, `highlight.rs`, `math.rs` | TAR-092 | an article made into the page; code; formulas |
//! | `style.rs`, `store.rs`, `fonts.rs` | TAR-093 | the sheet of the settings; their keys in SQLite; the fonts imported |
//! | `progress.rs` | TAR-094 | the place, what was seen, finished |
//! | `lookup.rs`, `quote.rs`, `engine.rs` | TAR-095 | Look Up, Copy Quote, the search engine |
//!
//! Until its owner writes a function, it answers [`ReaderError::NotBuilt`] and
//! nothing panics. `contract_tests.rs` uses every type and every signature, so
//! a change of one breaks a test and not a task in the middle of its work.

pub mod assets;
pub mod csp;
pub mod engine;
mod error;
pub mod fonts;
pub mod highlight;
pub mod lookup;
pub mod math;
pub mod page;
pub mod progress;
pub mod protocol;
pub mod quote;
pub mod scheme;
pub mod settings;
pub mod store;
pub mod style;

#[cfg(test)]
mod contract_bodies_tests;
#[cfg(test)]
mod contract_tests;

pub use error::ReaderError;
