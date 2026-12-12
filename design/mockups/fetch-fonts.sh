#!/bin/sh
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Download the six embedded reading fonts for the mockups into
# design/mockups/fonts/reader/ (git-ignored). Font files are never committed.
#
#   design/mockups/fetch-fonts.sh [-f]     (-f downloads again)
#
# Sources, all official upstream repositories, pinned and checked by SHA-256:
#   Literata 3.103 (TypeTogether for Google Fonts), OFL-1.1:
#     https://github.com/googlefonts/literata (tag 3.103)
#   Source Serif 4 4.005 (Adobe), OFL-1.1, Reserved Font Name "Source":
#     https://github.com/adobe-fonts/source-serif (tag 4.005R)
#   Newsreader 1.003 (Production Type), OFL-1.1:
#     https://github.com/productiontype/Newsreader (commit cfcb4f7)
#   Charis 7.000 (SIL Global; called Charis SIL before 7.000), OFL-1.1,
#   Reserved Font Names "Charis" and "SIL":
#     https://github.com/silnrsi/font-charis (release v7.000)
#   Inter 4.1 (Rasmus Andersson), OFL-1.1:
#     https://github.com/rsms/inter (release v4.1)
#   Atkinson Hyperlegible Next 2.001 (Braille Institute), OFL-1.1:
#     https://github.com/googlefonts/atkinson-hyperlegible-next (commit 7925f50)
#
# Each family's license text is saved next to its files. Without the fonts,
# the mockups fall back to the stacks in base.css.

set -eu

root=$(git rev-parse --show-toplevel)
dest="$root/design/mockups/fonts/reader"

if [ "${1:-}" != "-f" ] && [ -f "$dest/.complete" ]; then
    echo "fonts already in $dest (use -f to download again)"
    exit 0
fi

mkdir -p "$root/_build" "$dest"
work=$(mktemp -d "$root/_build/fonts.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'rm -rf "$work"; exit 130' INT
trap 'rm -rf "$work"; exit 143' TERM
rm -f "$dest/.complete"

# fetch <url> <sha256> <name>: download one file, check it, keep it as <name>.
fetch() {
    curl -fsSL --proto '=https' --retry 2 -o "$work/download" "$1"
    echo "$2  $work/download" | sha256sum -c --quiet -
    mv "$work/download" "$dest/$3"
    echo "$dest/$3"
}

# unpack <url> <sha256> <member>=<name>...: download an archive into its own
# folder, check it, and copy only the named members out of it.
unpack() {
    url=$1
    sum=$2
    shift 2
    box=$(mktemp -d "$work/archive.XXXXXX")
    curl -fsSL --proto '=https' --retry 2 -o "$box/archive.zip" "$url"
    echo "$sum  $box/archive.zip" | sha256sum -c --quiet -
    for pair in "$@"; do
        member=${pair%%=*}
        name=${pair#*=}
        unzip -p "$box/archive.zip" "$member" > "$work/member"
        mv "$work/member" "$dest/$name"
        echo "$dest/$name"
    done
}

gh=https://raw.githubusercontent.com

literata=$gh/googlefonts/literata/3.103
fetch "$literata/fonts/variable/Literata%5Bopsz,wght%5D.ttf" \
    b41138c9373112f32abb589cc22e8674b06ed4048b0c513be922bdd26f274440 Literata-VF.ttf
fetch "$literata/fonts/variable/Literata-Italic%5Bopsz,wght%5D.ttf" \
    d483dfaeba9cbf4ce71d32a52ee65df82f7e35b15fff8d1011cdb242d1fcd465 Literata-Italic-VF.ttf
fetch "$literata/OFL.txt" \
    8742963604cd89dc81437811a850018fc03b2bfad686d7422c8235967c87614e Literata-OFL.txt

source_serif=$gh/adobe-fonts/source-serif/4.005R
fetch "$source_serif/WOFF2/VAR/SourceSerif4Variable-Roman.ttf.woff2" \
    940a76eda1388de39d38c8e7a79bf6ea058a387faee0a9f33c8d25c6ba05e1be SourceSerif4-VF.woff2
fetch "$source_serif/WOFF2/VAR/SourceSerif4Variable-Italic.ttf.woff2" \
    9d28b5749a1ad096a295cb607c521bd1af4cd9979b6f37332daf70143149fb44 SourceSerif4-Italic-VF.woff2
fetch "$source_serif/LICENSE.md" \
    75784a295293a8992f5a8d99210566e0064a012e6dab6731305e3787f15896c7 SourceSerif4-LICENSE.md

newsreader=$gh/productiontype/Newsreader/cfcb4f7af0e52c25e8df2a2431814c8e5fe2e155
fetch "$newsreader/fonts/variable/woff2/Newsreader%5Bopsz,wght%5D.woff2" \
    1faa3380ac0e87e057b180e03fd94bd708a612afb67d2590677be4508909fae9 Newsreader-VF.woff2
fetch "$newsreader/fonts/variable/woff2/Newsreader-Italic%5Bopsz,wght%5D.woff2" \
    d184d5e6a967ffea109d9f99fa245eccbff221e27f30bfd7d6fdb2940fcc6265 Newsreader-Italic-VF.woff2
fetch "$newsreader/OFL.txt" \
    fdfad38143ec470553cae82a1e45320bdd1b9ec70415d37bd0171051d8a4ded8 Newsreader-OFL.txt

atkinson=$gh/googlefonts/atkinson-hyperlegible-next/7925f50f649b3813257faf2f4c0b381011f434f1
fetch "$atkinson/fonts/variable/AtkinsonHyperlegibleNext%5Bwght%5D.ttf" \
    5a455d1cfa099b601ab70751bb9673e8fe1854dc4500c80e1a220d0d75e31745 AtkinsonHyperlegibleNext-VF.ttf
fetch "$atkinson/fonts/variable/AtkinsonHyperlegibleNext-Italic%5Bwght%5D.ttf" \
    ce9cffed32742ad2d9238c561a93220385e5934cdc02b8eb4097a50efa957dc6 AtkinsonHyperlegibleNext-Italic-VF.ttf
fetch "$atkinson/OFL.txt" \
    aca6a428580965d2297d1b718042dd427c2a9443ece3b0d02d758e161e0c4030 AtkinsonHyperlegibleNext-OFL.txt

unpack https://github.com/silnrsi/font-charis/releases/download/v7.000/Charis-7.000.zip \
    e3237b1303c5d31af8f59b1d1914886c5e873b77c71390e4742fb3bc1c187666 \
    Charis-7.000/web/Charis-Regular.woff2=Charis-Regular.woff2 \
    Charis-7.000/web/Charis-Italic.woff2=Charis-Italic.woff2 \
    Charis-7.000/web/Charis-SemiBold.woff2=Charis-SemiBold.woff2 \
    Charis-7.000/web/Charis-Bold.woff2=Charis-Bold.woff2 \
    Charis-7.000/web/Charis-BoldItalic.woff2=Charis-BoldItalic.woff2 \
    Charis-7.000/OFL.txt=Charis-OFL.txt

unpack https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip \
    9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e \
    web/InterVariable.woff2=Inter-VF.woff2 \
    web/InterVariable-Italic.woff2=Inter-Italic-VF.woff2 \
    LICENSE.txt=Inter-LICENSE.txt

touch "$dest/.complete"
