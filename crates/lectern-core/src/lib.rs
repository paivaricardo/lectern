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

pub mod date;
