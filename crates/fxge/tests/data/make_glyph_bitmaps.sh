#!/bin/sh
# Copyright 2019 The PDFium Authors
# Use of this source code is governed by a BSD-style license that can be
# found in the LICENSE file.
#
# Draws the glyphs for tests/glyph_bitmap_reference.rs with FreeType into the
# given folder, one file per font. To compare byte by byte:
#
#   sh crates/fxge/tests/data/make_glyph_bitmaps.sh /tmp/bitmaps
#   GLYPH_BITMAPS=/tmp/bitmaps cargo test -p pdfium-rs-fxge --test glyph_bitmap_reference -- --nocapture
#
# It needs a C compiler and FreeType with its headers, found with pkg-config.
set -eu
out=$1
here=$(cd "$(dirname "$0")" && pwd)
fonts=$here/../../../fontdata/data/fonts
mkdir -p "$out"
cc -O2 -o "$out/glyph_bitmaps" "$here/glyph_bitmaps.c" $(pkg-config --cflags --libs freetype2)
index=0
for name in Fixed FixedBold FixedBoldItalic FixedItalic \
    Sans SansBold SansBoldItalic SansItalic \
    Serif SerifBold SerifBoldItalic SerifItalic Symbol Dingbats; do
  "$out/glyph_bitmaps" "$fonts/Foxit$name.cff" "$here/glyph_bitmaps_configs.txt" "$out/$index" 0 &
  index=$((index + 1))
done
"$out/glyph_bitmaps" "$fonts/FoxitSerifMM.pfb" "$here/glyph_bitmaps_configs.txt" "$out/14" 0 &
"$out/glyph_bitmaps" "$fonts/FoxitSansMM.pfb" "$here/glyph_bitmaps_configs.txt" "$out/15" 0 &
# TrueType outlines, for the curves they have.
"$out/glyph_bitmaps" "$here/../resources/fonts/roboto.ttf" "$here/glyph_bitmaps_configs.txt" "$out/16" 0 &
# TrueType fonts with their instructions; the first has overlapping contours.
"$out/glyph_bitmaps" "$here/../resources/fonts/bug_377948405.ttf" "$here/glyph_bitmaps_configs.txt" "$out/17" 1 &
"$out/glyph_bitmaps" "/System/Library/Fonts/Supplemental/Arial.ttf" "$here/glyph_bitmaps_configs.txt" "$out/18" 1 &
wait
