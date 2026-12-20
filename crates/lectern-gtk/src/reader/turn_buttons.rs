// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page-turn buttons (TAR-090: the skeleton, with no body yet):
//! two `.circular` `.flat` buttons over the margins of the page, in the paged
//! layouts of a wide pane, which leave the focus in the page
//! (`design/spec/reader.md`, "Structure and widgets" and "Layouts").

use super::Column;

/// Hangs the page-turn buttons on the article column. Empty for now.
pub fn attach(_column: &Column) {}
