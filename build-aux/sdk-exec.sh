#!/bin/sh
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Entry point for every command `make` runs inside the GNOME SDK sandbox.
#
# sccache starts a server on first use, and that server outlives the command:
# it would keep the sandbox alive, and the caller's stdout open, until its idle
# timeout (ten minutes). So start it detached from our stdio, run the command,
# then stop it, keeping the command's exit status.

"$RUSTC_WRAPPER" --start-server </dev/null >/dev/null 2>&1 || true
status=0
"$@" || status=$?
"$RUSTC_WRAPPER" --stop-server </dev/null >/dev/null 2>&1 || true
exit "$status"
