#!/bin/sh
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Entry point for every command `make` runs inside the GNOME SDK sandbox.
#
# Two Flatpak facts shape it:
# - every sandbox of the same app (here org.gnome.Sdk) shares one /tmp and one
#   XDG_RUNTIME_DIR, so whatever goes there needs a name unique to this run;
# - sccache starts a server on first use, and that server outlives the command,
#   keeping the sandbox alive and the caller's stdout open until its idle
#   timeout (ten minutes).
# So each run gets its own sccache server, on a socket in a fresh directory,
# started detached from our stdio and stopped when the command ends. The disk
# cache (SCCACHE_DIR) stays shared between runs and worktrees.

sccache="$RUSTC_WRAPPER"
sock_dir=$(mktemp -d /tmp/sccache.XXXXXX) || exit 1
export SCCACHE_SERVER_UDS="$sock_dir/server.sock"

cleanup() {
    "$sccache" --stop-server </dev/null >/dev/null 2>&1 || true
    rm -rf "$sock_dir"
}
trap cleanup EXIT

if ! "$sccache" --start-server </dev/null >/dev/null 2>&1; then
    echo "sdk-exec: could not start the sccache server; building without the cache" >&2
    unset RUSTC_WRAPPER
fi

status=0
"$@" || status=$?
exit "$status"
