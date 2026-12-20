#!/bin/sh
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Download the six reading fonts of the reader, and the text of their licenses,
# as the catalog says (crates/lectern-core/src/reader/fonts/catalog.json): the
# address and the SHA-256 of every file. The files never enter the repository.
#
#   build-aux/fetch-fonts.sh [--check] [FOLDER]
#
# FOLDER is _build/fonts by default. Without --check, every file that is not
# there or whose sum does not match is downloaded; a file whose sum still does
# not match is deleted and the script fails. With --check nothing is downloaded
# or changed: it only says whether every file is there with its sum.
#
# It prints "OK <id>" for each font that is whole, and "FAIL <file> <why>" for
# each file that is not. The Flatpak manifests (build-aux/*.json) take the same
# files from the same catalog.

set -eu

check=0
if [ "${1:-}" = "--check" ]; then
    check=1
    shift
fi

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
catalog=${LECTERN_FONT_CATALOG:-$root/crates/lectern-core/src/reader/fonts/catalog.json}
dest=${1:-$root/_build/fonts}
# Only https, except in build-aux/fetch-fonts-selftest.py, which serves files.
proto=${LECTERN_FETCH_PROTO:-=https}

mkdir -p "$dest"
work=$(mktemp -d "${TMPDIR:-/tmp}/lectern-fonts.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'rm -rf "$work"; exit 130' INT
trap 'rm -rf "$work"; exit 143' TERM

# One row for each file: id|file|url|sha256|archive sha256|member, in the order
# of the catalog. A name that is not plain is refused, since it becomes a path.
python3 -B -I - "$catalog" > "$work/rows" <<'PY'
import json, re, sys

plain = re.compile(r"^[A-Za-z0-9][A-Za-z0-9.-]*$")
for font in json.load(open(sys.argv[1], encoding="utf-8"))["fonts"]:
    for entry in font["files"]:
        archive = entry.get("archive") or {}
        row = [font["id"], entry["file"], entry["url"], entry["sha256"],
               archive.get("sha256", ""), archive.get("member", "")]
        if not plain.match(row[1]) or any("|" in cell or "\n" in cell for cell in row):
            sys.exit("catalog: a name or an address that is not plain: " + row[1])
        print("|".join(row))
PY

# sum_ok <path> <sha256>
sum_ok() {
    printf '%s  %s\n' "$2" "$1" | sha256sum -c --quiet - > /dev/null 2>&1
}

failed=0
previous=
previous_bad=0

# end_font: say that the font that ended is whole, if it is.
end_font() {
    if [ -n "$previous" ] && [ "$previous_bad" = 0 ]; then
        echo "OK $previous"
    fi
}

# fetch_archive <url> <sha256>: the archive in $work, downloaded once.
fetch_archive() {
    cached="$work/archive-$2"
    if [ ! -f "$cached" ]; then
        curl -fsSL --proto "$proto" --retry 2 -o "$work/download" "$1" || return 1
        sum_ok "$work/download" "$2" || return 1
        mv "$work/download" "$cached"
    fi
    echo "$cached"
}

# get <url> <sha256> <archive sha256> <member> <target>: make <target>.
get() {
    if [ -n "$3" ]; then
        archive=$(fetch_archive "$1" "$3") || return 1
        unzip -p "$archive" "$4" > "$work/member" || return 1
        mv "$work/member" "$5"
    else
        curl -fsSL --proto "$proto" --retry 2 -o "$work/download" "$1" || return 1
        mv "$work/download" "$5"
    fi
}

while IFS='|' read -r id file url sum archive_sum member; do
    if [ "$id" != "$previous" ]; then
        end_font
        previous=$id
        previous_bad=0
    fi
    path="$dest/$file"
    if [ -f "$path" ] && sum_ok "$path" "$sum"; then
        continue
    fi
    if [ "$check" = 1 ]; then
        if [ -f "$path" ]; then why="wrong sum"; else why="missing"; fi
        echo "FAIL $file $why"
        previous_bad=1
        failed=1
        continue
    fi
    rm -f "$path"
    if get "$url" "$sum" "$archive_sum" "$member" "$path.partial" \
        && sum_ok "$path.partial" "$sum"; then
        mv "$path.partial" "$path"
    else
        rm -f "$path.partial" "$path"
        echo "FAIL $file did not download with the sum of the catalog"
        previous_bad=1
        failed=1
    fi
done < "$work/rows"
end_font

exit "$failed"
