// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page of the article: the portable reader, `WebKitGTK` with foliate-js,
//! shared by every UI (`design/spec/reader.md`, "`WebKitGTK`"). TAR-100 alone
//! writes it. Everything the screens need is [`view::ReaderView`] (a relm4
//! component), its [`view::ViewHandle`] (which lives in the state of the reader,
//! `reader/state.rs`) and the [`bridge::PageLink`] trait; no screen names a
//! `webkit6` type.
//!
//! | File | What it is |
//! | --- | --- |
//! | `scheme.rs` | the `lectern://` scheme, answered by the core |
//! | `bridge.rs` | the messages of `reader/PROTOCOL.md`, with a transport that WebKit fills |
//! | `layers.rs` | the session, the settings, the isolated world, the content filter |
//! | `guard.js` | the click guard, a user script of every frame |
//! | `view.rs` | the view, the policy of navigation, the fall of the web process |
//! | `external.rs` | the browser of the system, for the links that a person clicked |
//!
//! `plans/TAR-100.md` has the table of the layers and the test of each.

pub mod bridge;
pub mod external;
pub mod layers;
pub mod scheme;
pub mod view;

#[cfg(test)]
pub(crate) mod testing;
