#!/bin/sh
# Copyright 2019 The PDFium Authors
# Use of this source code is governed by a BSD-style license that can be
# found in the LICENSE file.
#
# Makes the reference data of the tests of this crate with FreeType:
#
#   ft/<font>.txt          what FreeType says about each of the 16 fonts PDFium
#                          embeds (crates/fontdata/data/fonts), in full, and
#                          about the sfnt fonts the tests make by hand
#   ft-system/<key>.txt    the same for some fonts of macOS, without the lines
#                          for single glyphs (their checksums stay), since
#                          those fonts are not in this repository
#   ft-system/manifest.txt where each of those fonts is, with its size and a
#                          checksum: a test leaves out a font that is not
#                          there or is another version
#
# It needs a C compiler, FreeType with its headers (here: Homebrew's, found
# with pkg-config) and cargo. Run it from anywhere:
#
#   sh crates/face/tests/data/make_reference.sh
#
# FreeType's answers depend on its version in small ways; the data in the
# repository was made with the version in ft-system/manifest.txt.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
fonts=$here/../../../fontdata/data/fonts
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cc -O1 -o "$work/ftdump" "$here/ftdump.c" $(pkg-config --cflags --libs freetype2)

for f in "$fonts"/*.cff "$fonts"/*.pfb; do
  name=$(basename "$f")
  "$work/ftdump" "$name" "$f" 0 1 > "$here/ft/$name.txt"
done

# The sfnt fonts the tests make by hand (tests/common/mod.rs).
(cd "$here/../.." && cargo run --offline -q --example facedump -- --write-synthetic "$work")
"$work/ftdump" synthetic.ttf "$work/synthetic.ttf" 0 1 > "$here/ft/synthetic.ttf.txt"
"$work/ftdump" synthetic.otf "$work/synthetic.otf" 0 1 > "$here/ft/synthetic.otf.txt"
for i in 0 1 2; do
  "$work/ftdump" synthetic.ttc "$work/synthetic.ttc" $i 1 > "$here/ft/synthetic.ttc.$i.txt"
done

cat > "$work/fnv.c" <<'C'
#include <stdio.h>
int main(int argc, char **argv) {
  FILE *f = fopen(argv[1], "rb");
  unsigned h = 2166136261u; unsigned long n = 0; int c;
  if (!f) return 1;
  while ((c = getc(f)) != EOF) { h ^= (unsigned)c; h *= 16777619u; n++; }
  printf("%lu\t%08x", n, h);
  return 0;
}
C
cc -O2 -o "$work/fnv" "$work/fnv.c"

cat > "$work/ftver.c" <<'C'
#include <stdio.h>
#include <ft2build.h>
#include FT_FREETYPE_H
int main(void) {
  FT_Library lib; FT_Int a, b, c;
  if (FT_Init_FreeType(&lib)) return 1;
  FT_Library_Version(lib, &a, &b, &c);
  printf("%d.%d.%d", a, b, c);
  return 0;
}
C
cc -o "$work/ftver" "$work/ftver.c" $(pkg-config --cflags --libs freetype2)

rm -f "$here"/ft-system/*.txt
manifest=$here/ft-system/manifest.txt
printf '# FreeType %s\n# key\tface index\tsize\tFNV-1a of the file\tpath\n' \
  "$("$work/ftver")" > "$manifest"
system() {
  key=$1; index=$2; path=$3
  [ -f "$path" ] || { echo "missing: $path" >&2; return 0; }
  "$work/ftdump" "$(basename "$path")" "$path" "$index" 0 |
    grep -v -e '^g ' -e '^s ' -e '^ni ' > "$here/ft-system/$key.txt"
  printf '%s\t%s\t%s\t%s\n' "$key" "$index" "$("$work/fnv" "$path")" "$path" >> "$manifest"
}
S=/System/Library/Fonts
system arial              0 "$S/Supplemental/Arial.ttf"                # TrueType
system times-new-roman    0 "$S/Supplemental/Times New Roman.ttf"      # TrueType
system courier-new        0 "$S/Supplemental/Courier New.ttf"          # TrueType, fixed pitch
system wingdings          0 "$S/Supplemental/Wingdings.ttf"            # TrueType, MS Symbol character map
system symbol             0 "$S/Symbol.ttf"                            # TrueType, Apple character maps only
system zapfino            0 "$S/Supplemental/Zapfino.ttf"              # TrueType, italic
system helvetica-ttc-1    1 "$S/Helvetica.ttc"                         # collection; bold; ten character maps
system menlo-ttc-2        2 "$S/Menlo.ttc"                             # collection; italic, fixed pitch
system stixgeneral        0 "$S/Supplemental/STIXGeneral.otf"          # OpenType with CFF outlines
system noto-javanese      0 "$S/Supplemental/NotoSansJavanese-Regular.otf" # OpenType with CFF outlines
system lastresort         0 "$S/LastResort.otf"                        # OpenType with CFF outlines, cmap format 13
system hiragino-w3        0 "$S/ヒラギノ角ゴシック W3.ttc"                # CJK, CID-keyed CFF outlines, collection
system stheiti-light-1    1 "$S/STHeiti Light.ttc"                     # CJK, TrueType, 52268 glyphs, collection
system sfns               0 "$S/SFNS.ttf"                              # variable TrueType (gvar)
system skia               0 "$S/Supplemental/Skia.ttf"                 # variable TrueType (gvar), Apple's first
system sfindia-ttc-0      0 "$S/SFIndia.ttc"                           # variable OpenType with CFF2 outlines, collection
