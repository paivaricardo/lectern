// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The search over `items_fts`: the user's query made safe for FTS5, ranked
//! by `bm25` with the title first, filtered by view, a page at a time.
//! Written by TAR-055.
