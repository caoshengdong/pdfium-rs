#!/bin/sh
# Builds the reference driver from PDFium's own
# core/fxge/dib/cfx_cmyk_to_srgb.cpp, unedited, and writes the expected
# values of crates/fxge/tests/cmyk_reference.rs.
#
# usage: build.sh <pdfium-src> <out-dir> [<data-dir>]
#
# With <data-dir> (crates/fxge/tests/data/cmyk), grid.bin, floats.bin and
# digests.txt are written there; without it the driver is only built.
#
# Only build/build_config.h is stubbed (stubs/): it is Chromium's and is not
# in PDFium's tree. NDEBUG, as in a release build: the DCHECKs of the
# original, which call FXSYS_roundf, are compiled out.
#
# -ffp-contract=off as in the reference build of crates/agg: Chromium's
# compiler configuration, with which PDFium is built, turns the contraction
# of a * b + c into a fused multiply-add off, and AdobeCmykToStandardRgbF
# computes `c * 255.f + kRoundingOffset`.
set -eu
SRC="$1"
OUT="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT"
FILES="$HERE/driver.cpp $SRC/core/fxge/dib/cfx_cmyk_to_srgb.cpp"
FLAGS="-std=c++20 -ffp-contract=off -DNDEBUG -I$HERE/stubs -I$SRC -Wno-deprecated"
clang++ $FLAGS -O2 -o "$OUT/driver" $FILES
# The same with the sanitizers, to see that no case relies on undefined
# behaviour of the original (a float that does not fit an int, an index
# outside the table).
clang++ $FLAGS -O1 -g -fsanitize=undefined,address,float-cast-overflow \
  -fno-sanitize-recover=all -o "$OUT/driver-san" $FILES
if [ $# -ge 3 ]; then
  DATA="$3"
  "$OUT/driver-san" grid "$OUT/grid-san.bin"
  "$OUT/driver-san" floats "$OUT/floats-san.bin"
  "$OUT/driver" grid "$DATA/grid.bin"
  "$OUT/driver" floats "$DATA/floats.bin"
  cmp "$OUT/grid-san.bin" "$DATA/grid.bin"
  cmp "$OUT/floats-san.bin" "$DATA/floats.bin"
  {
    echo "# FNV-1a 64 of red, green, blue of AdobeCmykToStandardRgb for every"
    echo "# c, m, y, k from 0 to 255 in steps of <step> (and 255), in order."
    echo "# <step> <digest>"
    echo "5 $("$OUT/driver" digest 5)"
    echo "1 $("$OUT/driver" digest 1)"
  } > "$DATA/digests.txt"
fi
