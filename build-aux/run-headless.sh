#!/bin/sh
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Run a command with a private, headless GTK display (the Broadway backend).
#
# `make test` uses it inside the GNOME SDK, which ships no X server. Each
# Flatpak sandbox has its own runtime directory and network namespace, so
# worktrees can run their tests at the same time without sharing a display.

set -eu

display_number="${BROADWAY_DISPLAY_NUMBER:-5}"
runtime_dir="${XDG_RUNTIME_DIR:-/tmp}"
# gtk4-broadwayd serves display :N on the socket broadway(N+1).socket.
socket="$runtime_dir/broadway$((display_number + 1)).socket"

gtk4-broadwayd ":$display_number" >/dev/null 2>&1 &
broadwayd_pid=$!
trap 'kill "$broadwayd_pid" 2>/dev/null || true' EXIT

tries=0
while [ ! -S "$socket" ]; do
    tries=$((tries + 1))
    if [ "$tries" -gt 50 ]; then
        echo "run-headless: gtk4-broadwayd did not start" >&2
        exit 1
    fi
    sleep 0.1
done

export GDK_BACKEND=broadway
export BROADWAY_DISPLAY=":$display_number"
"$@"
