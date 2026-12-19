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
# The test sandbox has no network, so Broadway's TCP port is private as well,
# but the displays of one sandbox share it: HEADLESS_DISPLAY (default 5) gives
# each run of the same sandbox a number of its own.
#
# A small "browser" (broadway-client.py) is connected to the display. Without
# one nobody acknowledges a frame, and the frame clock ticks once a second.
# The same client types the keys that tests append to the file named by
# LECTERN_KEYS_FILE.

set -u

here=$(dirname "$0")
runtime_dir=$(mktemp -d /tmp/broadway.XXXXXX) || exit 1
export XDG_RUNTIME_DIR="$runtime_dir"
display_number=${HEADLESS_DISPLAY:-5}
# gtk4-broadwayd serves display :N on the socket broadway(N+1).socket, and on
# the TCP port 8080+N.
socket="$runtime_dir/broadway$((display_number + 1)).socket"

gtk4-broadwayd ":$display_number" >"$runtime_dir/broadwayd.log" 2>&1 &
broadwayd_pid=$!
# Whoever runs under this display can ask whether it is still there.
export HEADLESS_BROADWAYD_PID="$broadwayd_pid"
client_pid=
trap 'kill $client_pid "$broadwayd_pid" 2>/dev/null || true; rm -rf "$runtime_dir"' EXIT

tries=0
while [ ! -S "$socket" ]; do
    tries=$((tries + 1))
    if [ "$tries" -gt 50 ] || ! kill -0 "$broadwayd_pid" 2>/dev/null; then
        echo "run-headless: gtk4-broadwayd did not start" >&2
        exit 1
    fi
    sleep 0.1
done

keys_file="$runtime_dir/keys"
: >"$keys_file"
export LECTERN_KEYS_FILE="$keys_file"
python3 -B "$here/broadway-client.py" "$((8080 + display_number))" "$keys_file" \
    >"$runtime_dir/client.log" 2>&1 &
client_pid=$!

export GDK_BACKEND=broadway
export BROADWAY_DISPLAY=":$display_number"
status=0
"$@" || status=$?
# A display that died under the tests says why.
if ! kill -0 "$broadwayd_pid" 2>/dev/null; then
    echo "run-headless: gtk4-broadwayd stopped while the command ran:" >&2
    cat "$runtime_dir/broadwayd.log" "$runtime_dir/client.log" >&2
fi
exit "$status"
