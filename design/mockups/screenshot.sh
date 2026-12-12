#!/bin/sh
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Render a mockup to PNG files with headless Firefox.
#
#   design/mockups/screenshot.sh <page.html> <out-dir> "<name> <W>x<H> [query]"...
#
# Each shot is one argument: the file name (without .png), the window size
# and the URL query, for example:
#
#   design/mockups/screenshot.sh design/mockups/shell.html design/screenshots/shell \
#     "shell-wide-light 1400x900 theme=light" \
#     "shell-narrow-reader-dark 400x800 theme=dark&page=reader"
#
# Notes:
# - The Firefox snap cannot read the host's /tmp, so the throwaway profile
#   lives in _build/ (git-ignored) and is removed at the end.
# - The profile asks for reduced motion, so no shot catches a transition.
# - Without Adwaita Sans on the host, the fonts are copied once from the
#   GNOME 51 runtime into design/mockups/fonts/ (git-ignored); see base.css.

set -eu

if [ "$#" -lt 3 ]; then
    sed -n '5,13p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
fi

root=$(git rev-parse --show-toplevel)
page=$(realpath "$1")
outdir=$2
shift 2

fonts="$root/design/mockups/fonts"
runtime_fonts=/var/lib/flatpak/runtime/org.gnome.Platform/x86_64/51/active/files/share/fonts/Adwaita
if ! fc-list | grep -q "Adwaita Sans" && [ ! -f "$fonts/AdwaitaSans-Regular.ttf" ]; then
    if [ -d "$runtime_fonts" ]; then
        mkdir -p "$fonts"
        cp "$runtime_fonts"/*.ttf "$fonts/"
    else
        echo "warning: Adwaita Sans not found; the shots use a fallback font" >&2
    fi
fi

mkdir -p "$root/_build" "$outdir"
outdir=$(realpath "$outdir")
profile=$(mktemp -d "$root/_build/firefox-profile.XXXXXX")
# Clean up on any exit; on Ctrl+C or a kill, clean up and stop there.
trap 'rm -rf "$profile"' EXIT
trap 'rm -rf "$profile"; exit 130' INT
trap 'rm -rf "$profile"; exit 143' TERM

cat > "$profile/user.js" <<'EOF'
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("ui.prefersReducedMotion", 1);
user_pref("layout.css.devPixelsPerPx", "1.0");
EOF

for shot in "$@"; do
    # shellcheck disable=SC2086 # split the shot into its three fields
    set -- $shot
    name=$1
    size=$2
    query=${3:-}
    width=${size%x*}
    height=${size#*x}
    url="file://$page"
    [ -n "$query" ] && url="$url?$query"
    firefox --headless --no-remote --profile "$profile" \
        --window-size="$width,$height" \
        --screenshot "$outdir/$name.png" "$url" >/dev/null 2>&1
    echo "$outdir/$name.png"
done
