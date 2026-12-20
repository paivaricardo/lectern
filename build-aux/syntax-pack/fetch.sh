#!/bin/sh
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Downloads the nine syntax files of sources.tsv (the rows that name a file), each
# at its commit, into the folder given, and checks the sha256 of each against the
# manifest:
#
#   build-aux/syntax-pack/fetch.sh FOLDER
#
# Needs sh, curl and sha256sum. A file that is already there with the right sum
# is not downloaded again; any other is downloaded, and the script stops if the
# sum of what came is not the manifest's.

set -eu

if [ $# -ne 1 ]; then
    echo "usage: $0 FOLDER" >&2
    exit 2
fi
folder=$1
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$folder"

tab=$(printf '\t')
grep -v '^\(#\|$\)' "$here/sources.tsv" | while IFS=$tab read -r name file repo commit path _license _copyright sum _note; do
    [ "$file" = "-" ] && continue
    target=$folder/$file
    if [ -f "$target" ] && [ "$(sha256sum "$target" | cut -d' ' -f1)" = "$sum" ]; then
        echo "$name: already there"
        continue
    fi
    url=https://raw.githubusercontent.com/$repo/$commit/$path
    # The path may hold a space or other characters of a URL: none does today,
    # and curl refuses a malformed address.
    curl --fail --silent --show-error --location "$url" -o "$target"
    got=$(sha256sum "$target" | cut -d' ' -f1)
    if [ "$got" != "$sum" ]; then
        echo "error: $name: sha256 is $got, the manifest says $sum" >&2
        exit 1
    fi
    echo "$name: downloaded"
done
