// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The image cache, in a folder the caller gives: download an image once,
//! named by the hash of its URL and written atomically, find it, delete a
//! list of them and measure the whole. Written by TAR-042.
