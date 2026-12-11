// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The door of the library: `Library`, cheap to clone, opens a database
//! (a file, or one in memory), brings it to the latest migration and runs
//! closures with the `Connection` on a thread of its own, reached through a
//! channel; and `From<rusqlite::Error>` for
//! [`LibraryError`](super::LibraryError). Written by TAR-038.
