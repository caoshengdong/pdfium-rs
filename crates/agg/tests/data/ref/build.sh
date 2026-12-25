#!/bin/sh
# Builds the reference driver from PDFium's own third_party/agg23.
#
# usage: build.sh <pdfium-src> <out-dir>
#
# -ffp-contract=off: PDFium is built with Chromium's compiler configuration,
# which turns the contraction of a * b + c into a fused multiply-add off so
# that floating point results are the same on every architecture. Apple's
# clang would contract by default on arm64.
set -eu
SRC="$1"
OUT="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT"
AGG="$SRC/third_party/agg23"
FILES="$HERE/driver.cpp $AGG/agg_curves.cpp $AGG/agg_path_storage.cpp \
  $AGG/agg_rasterizer_scanline_aa.cpp $AGG/agg_vcgen_dash.cpp \
  $AGG/agg_vcgen_stroke.cpp"
FLAGS="-std=c++20 -ffp-contract=off -I$HERE/stubs -I$SRC -Wno-deprecated"
# -ffp-contract=off: no fused multiply-add, as in Chromium's builds (and as
# Rust never fuses). -O2: clang then makes one call (__sincosf_stret on macOS)
# of each sinf and cosf of the same angle, which rustc does as well when it
# optimizes; that call and the two separate ones differ in the last bit for
# about one angle in a hundred. Unoptimized builds of both sides agree with
# each other too, but not with this one, in the vertices of some round joins.
clang++ $FLAGS -O2 -o "$OUT/driver" $FILES
# The same with the sanitizers, to see that no case relies on undefined
# behaviour of the original.
clang++ $FLAGS -O1 -g -fsanitize=undefined,address -fno-sanitize-recover=all \
  -o "$OUT/driver-san" $FILES
