#!/bin/sh
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Copies the files of foliate-js that the reader uses into
# reader/vendor/foliate-js/, byte for byte, from one commit of upstream, and
# writes their SHA256SUMS. Run by hand, from anywhere, with a commit:
#
#   build-aux/update-foliate-js.sh COMMIT
#
# It needs sh, curl, tar, grep, sed and sha256sum, and no Node. Then edit UPSTREAM.md (the
# commit and its date) and run `make lint`. See reader/vendor/foliate-js/UPSTREAM.md.
#
# FILES is the whole list: the files that <foliate-view>, the paginator and the
# search load (TAR-084). Add a file here only with a reason in UPSTREAM.md.

set -eu

FILES="view.js paginator.js epubcfi.js progress.js overlayer.js text-walker.js search.js LICENSE"
URL=https://github.com/johnfactotum/foliate-js/archive

if [ $# -ne 1 ] || ! printf '%s' "$1" | grep -Eq '^[0-9a-f]{40}$'; then
    echo "usage: $0 COMMIT   (the full 40-character hash)" >&2
    exit 2
fi
commit=$1

root=$(cd "$(dirname "$0")/.." && pwd)
dest=$root/reader/vendor/foliate-js
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [ -n "${FOLIATE_JS_SOURCE:-}" ]; then
    # For trying the checks below on a tree made by hand: no download, no copy.
    mkdir "$work/src"
    cp -R "$FOLIATE_JS_SOURCE"/. "$work/src"
else
    curl --fail --silent --show-error --location "$URL/$commit.tar.gz" -o "$work/src.tar.gz"
    mkdir "$work/src"
    tar -xzf "$work/src.tar.gz" -C "$work/src" --strip-components=1
fi

# Every file is there, and the files import nothing that is not in the list. The
# imports are read by their form, and a form that this script does not know how
# to read stops it, so that a new file can never slip in unseen:
#   - a static import on one line, `import ... from './x.js'` with single quotes,
#     at the start of the line: its file must be in FILES;
#   - a dynamic import with a literal single-quoted path, `import('./x.js')`: its
#     file must be in FILES or in LEFT_OUT, the files that the reader leaves out
#     on purpose, because only the loaders of books reach them (UPSTREAM.md). A
#     later version could reach one of them with an article: reading the diff of
#     upstream, step 3 of UPSTREAM.md, is what finds that, not this script;
#   - anything else that starts an import or an `export ... from` (double quotes,
#     several lines, a re-export, a computed path) is an error.
LEFT_OUT="epub.js mobi.js fb2.js comic-book.js pdf.js fixed-layout.js tts.js vendor/zip.js vendor/fflate.js"
errors=$work/errors
: > "$errors"
for f in $FILES; do
    [ -f "$work/src/$f" ] || { echo "error: $f is not in commit $commit" >&2; exit 1; }
done
for f in $FILES; do
    case $f in *.js) ;; *) continue ;; esac
    src=$work/src/$f
    # Lines that start a static import or a re-export, but not in the form read
    grep -nE "^[[:space:]]*(import([[:space:]]+[^(.[:space:]]|[{*'\"]|[[:space:]]*\$)|export[[:space:]]*[{*]|export[[:space:]].*[[:space:]]from[[:space:]])" "$src" \
        | grep -vE "^[0-9]+:import .* from '\./[^']+'[[:space:];]*\$" \
        | sed "s|^|$f: an import that this script cannot read, line |" >> "$errors" || true
    # The static imports that were read
    sed -n "s/^import .* from '\.\/\([^']*\)'[[:space:];]*\$/\1/p" "$src" > "$work/deps"
    while read -r dep; do
        case " $FILES " in
            *" $dep "*) ;;
            *) echo "$f: imports ./$dep, which is not in the list" >> "$errors" ;;
        esac
    done < "$work/deps"
    # Dynamic imports: those with a literal path are checked, any other is an error
    grep -nE "(^|[^A-Za-z0-9_\$.])import[[:space:]]*\(" "$src" > "$work/dynamic" || true
    while IFS= read -r line; do
        rest=$(printf '%s' "$line" | sed "s/import('\.\/[^']*')//g")
        if printf '%s' "$rest" | grep -qE "(^|[^A-Za-z0-9_\$.])import[[:space:]]*\("; then
            echo "$f: a dynamic import that this script cannot read: $line" >> "$errors"
        fi
        printf '%s' "$line" | grep -oE "import\('\./[^']*'\)" | sed "s/^import('\.\/\(.*\)')\$/\1/" > "$work/targets" || true
        while read -r dep; do
            case " $FILES $LEFT_OUT " in
                *" $dep "*) ;;
                *) echo "$f: imports ./$dep dynamically, and it is neither in the list nor left out on purpose" >> "$errors" ;;
            esac
        done < "$work/targets"
    done < "$work/dynamic"
done
if [ -s "$errors" ]; then
    cat "$errors" >&2
    echo "error: nothing was copied; read the lines above, and change this script and UPSTREAM.md if the new import is wanted" >&2
    exit 1
fi

if [ -n "${FOLIATE_JS_SOURCE:-}" ]; then
    echo "the checks pass on $FOLIATE_JS_SOURCE; nothing was copied"
    exit 0
fi

mkdir -p "$dest"
for f in $FILES; do
    cp "$work/src/$f" "$dest/$f"
done
(cd "$dest" && sha256sum $FILES > SHA256SUMS)

echo "foliate-js $commit copied to ${dest#"$root"/}"
echo "now edit UPSTREAM.md (the commit and its date) and run make lint"
