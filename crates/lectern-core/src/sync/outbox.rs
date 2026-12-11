// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The outbox: each action done in Para ler changes the library first and
//! waits in the queue, then reaches Instapaper in order, merged, retried
//! and dropped by the rules of the errors. Written by TAR-058.
