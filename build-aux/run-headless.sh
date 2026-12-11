#!/bin/sh
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Run a command with a headless GTK display of its own (the Broadway backend).
#
# `make test` uses it inside the GNOME SDK, which ships no X server. Flatpak
# shares XDG_RUNTIME_DIR between all sandboxes of the SDK, and gtk4-broadwayd
# puts its socket there, so each run points XDG_RUNTIME_DIR at a fresh
# directory: parallel worktrees never share, or kill, each other's display.
# The test sandbox has no network, so Broadway's TCP port is private as well.

set -u

runtime_dir=$(mktemp -d /tmp/broadway.XXXXXX) || exit 1
export XDG_RUNTIME_DIR="$runtime_dir"
display_number=5
# gtk4-broadwayd serves display :N on the socket broadway(N+1).socket.
socket="$runtime_dir/broadway$((display_number + 1)).socket"

gtk4-broadwayd ":$display_number" >/dev/null 2>&1 &
broadwayd_pid=$!
trap 'kill "$broadwayd_pid" 2>/dev/null || true; rm -rf "$runtime_dir"' EXIT

tries=0
while [ ! -S "$socket" ]; do
    tries=$((tries + 1))
    if [ "$tries" -gt 50 ] || ! kill -0 "$broadwayd_pid" 2>/dev/null; then
        echo "run-headless: gtk4-broadwayd did not start" >&2
        exit 1
    fi
    sleep 0.1
done

export GDK_BACKEND=broadway
export BROADWAY_DISPLAY=":$display_number"
status=0
"$@" || status=$?
exit "$status"
