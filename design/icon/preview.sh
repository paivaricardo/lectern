#!/bin/sh
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Builds design/icon/preview.png: every app icon option at 128, 64, 32 and
# 16 px, its symbolic icon at 16 and 32 px, and both 16 px renderings enlarged
# four times, on a light and a dark background like the GNOME window colors.
#
# Needs ImageMagick 7 (magick) and Flatpak with the GNOME 51 SDK. The icons
# are always rendered by the SDK's rsvg-convert, so the sheet comes out the
# same on every machine. It is fed through stdin and stdout: the sandbox sees
# no file of ours and writes nothing to the shared /tmp.
#
# RSVG overrides that command explicitly (for example RSVG=rsvg-convert where
# it is installed), at the cost of a sheet that may differ from the committed
# one.

set -eu

here=$(cd "$(dirname "$0")" && pwd)
out="$here/preview.png"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM

regular=Noto-Sans-Regular
bold=Noto-Sans-Bold

# rsvg ARGS...: the SDK's rsvg-convert, or the RSVG override.
rsvg() {
    if [ -n "${RSVG:-}" ]; then
        # shellcheck disable=SC2086 # RSVG is a command line, split on purpose
        $RSVG "$@"
    else
        flatpak run --no-a11y-bus --command=rsvg-convert org.gnome.Sdk//51 "$@"
    fi
}

# render SIZE SVG PNG [COLOR]: render an SVG at SIZE px; a symbolic icon is
# recolored from #2e3436 to COLOR first, as GTK does with the text color.
render() {
    svg=$2
    if [ -n "${4:-}" ]; then
        svg="$tmp/recolored.svg"
        sed "s/#2e3436/$4/g" "$2" >"$svg"
        if ! grep -q -- "$4" "$svg"; then
            echo "preview.sh: could not recolor $2 to $4" >&2
            exit 1
        fi
    fi
    rsvg -w "$1" -h "$1" <"$svg" >"$3"
}

# cell WIDTH HEIGHT BG IMAGE OUT: centre an image in a cell.
cell() {
    magick "$4" -background "$3" -gravity center -extent "$1x$2" +repage "$5"
}

# zoom BG IMAGE OUT: enlarge a 16 px rendering four times, pixel for pixel.
zoom() {
    magick "$2" -background "$1" -flatten -filter point -resize 400% "$3"
}

# blank WIDTH HEIGHT BG OUT
blank() {
    magick -size "$1x$2" "xc:$3" "$4"
}

# caption WIDTH HEIGHT BG FG FONT POINTS TEXT OUT: centred text in a cell.
caption() {
    magick -size "$1x$2" "xc:$3" -fill "$4" -font "$5" -pointsize "$6" \
        -gravity center -annotate +0+0 "$7" "$8"
}

# Columns: the label, then three groups separated by gaps.
label_w=184
gap_w=24
row_h=160

# panel NAME BG FG SYMBOLIC_COLOR: one background's table.
panel() {
    name=$1 bg=$2 fg=$3 sym=$4
    p="$tmp/$name"
    mkdir "$p"

    # Group headers, then size headers.
    blank "$label_w" 28 "$bg" "$p/g0.png"
    caption 392 28 "$bg" "$fg" "$bold" 14 "Full color" "$p/g1.png"
    blank "$gap_w" 28 "$bg" "$p/g2.png"
    caption 144 28 "$bg" "$fg" "$bold" 14 "Symbolic" "$p/g3.png"
    blank "$gap_w" 28 "$bg" "$p/g4.png"
    caption 192 28 "$bg" "$fg" "$bold" 14 "16 px, enlarged 4x" "$p/g5.png"
    magick "$p/g0.png" "$p/g1.png" "$p/g2.png" "$p/g3.png" "$p/g4.png" \
        "$p/g5.png" +append "$p/groups.png"

    blank "$label_w" 24 "$bg" "$p/s0.png"
    caption 152 24 "$bg" "$fg" "$regular" 13 "128 px" "$p/s1.png"
    caption 96 24 "$bg" "$fg" "$regular" 13 "64 px" "$p/s2.png"
    caption 72 24 "$bg" "$fg" "$regular" 13 "32 px" "$p/s3.png"
    caption 72 24 "$bg" "$fg" "$regular" 13 "16 px" "$p/s4.png"
    blank "$gap_w" 24 "$bg" "$p/s5.png"
    caption 72 24 "$bg" "$fg" "$regular" 13 "16 px" "$p/s6.png"
    caption 72 24 "$bg" "$fg" "$regular" 13 "32 px" "$p/s7.png"
    blank "$gap_w" 24 "$bg" "$p/s8.png"
    caption 96 24 "$bg" "$fg" "$regular" 13 "full color" "$p/s9.png"
    caption 96 24 "$bg" "$fg" "$regular" 13 "symbolic" "$p/s10.png"
    magick "$p/s0.png" "$p/s1.png" "$p/s2.png" "$p/s3.png" "$p/s4.png" \
        "$p/s5.png" "$p/s6.png" "$p/s7.png" "$p/s8.png" "$p/s9.png" \
        "$p/s10.png" +append "$p/sizes.png"

    # The positional parameters collect the row images.
    set --
    for option in a b c; do
        case $option in
            a) title="Option A" idea="Lectern" ;;
            b) title="Option B" idea="Book cradle" ;;
            c) title="Option C" idea="Reading easel" ;;
        esac
        r="$p/$option"
        mkdir "$r"
        for size in 128 64 32 16; do
            render "$size" "$here/option-$option.svg" "$r/c$size.png"
        done
        for size in 16 32; do
            render "$size" "$here/option-$option-symbolic.svg" \
                "$r/s$size.png" "$sym"
        done
        zoom "$bg" "$r/c16.png" "$r/cz.png"
        zoom "$bg" "$r/s16.png" "$r/sz.png"

        magick -size "${label_w}x$row_h" "xc:$bg" -fill "$fg" \
            -font "$bold" -pointsize 18 -gravity west -annotate +24-12 "$title" \
            -font "$regular" -pointsize 15 -annotate +24+14 "$idea" "$r/0.png"
        cell 152 "$row_h" "$bg" "$r/c128.png" "$r/1.png"
        cell 96 "$row_h" "$bg" "$r/c64.png" "$r/2.png"
        cell 72 "$row_h" "$bg" "$r/c32.png" "$r/3.png"
        cell 72 "$row_h" "$bg" "$r/c16.png" "$r/4.png"
        blank "$gap_w" "$row_h" "$bg" "$r/5.png"
        cell 72 "$row_h" "$bg" "$r/s16.png" "$r/6.png"
        cell 72 "$row_h" "$bg" "$r/s32.png" "$r/7.png"
        blank "$gap_w" "$row_h" "$bg" "$r/8.png"
        cell 96 "$row_h" "$bg" "$r/cz.png" "$r/9.png"
        cell 96 "$row_h" "$bg" "$r/sz.png" "$r/10.png"
        magick "$r/0.png" "$r/1.png" "$r/2.png" "$r/3.png" "$r/4.png" \
            "$r/5.png" "$r/6.png" "$r/7.png" "$r/8.png" "$r/9.png" \
            "$r/10.png" +append "$r/row.png"
        set -- "$@" "$r/row.png"
    done

    magick "$p/groups.png" "$p/sizes.png" "$@" -background "$bg" -append \
        -bordercolor "$bg" -border 16 "$tmp/$name.png"
}

panel light "#fafafa" "#2e3436" "#2e3436"
panel dark "#242424" "#ffffff" "#ffffff"

width=$(magick identify -format %w "$tmp/light.png")
caption "$width" 56 "#fafafa" "#2e3436" "$bold" 20 \
    "Lectern app icon options (TAR-027)" "$tmp/title.png"
magick "$tmp/title.png" "$tmp/light.png" "$tmp/dark.png" -append \
    -depth 8 -strip "$out"
echo "wrote $out"
