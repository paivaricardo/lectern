// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A fake Instapaper for the tests: implements every API trait on an account
//! held in memory, follows the reference's rules, fails on command and
//! records each call; and its [`ApiConnector`](super::ApiConnector), whose
//! clients share that account and record the token each one got, so a test
//! of the facade can connect, disconnect and reconnect. Its clients
//! implement all five traits, so they meet the facade's
//! `C::Api: InstapaperApi` bound. Compiled for the tests only. Written by
//! TAR-044.
