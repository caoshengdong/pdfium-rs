#!/bin/sh
# Builds the reference driver from PDFium's own core/fxge/dib.
#
# usage: build.sh <pdfium-src> <out-dir>
#
# What is compiled is PDFium's, unedited: cfx_scanlinecompositor.cpp,
# blend.cpp, cfx_scanlinecompositor_hwy.cpp, and core/fxcrt's allocator in
# its malloc form. Two things PDFium's tree does not hold are stubbed in
# stubs/:
#
# - build/build_config.h, Chromium's, for the few macros core/fxcrt asks of
#   it.
# - third_party/highway (fetched by gclient, not in the tree). The compositor
#   calls three Highway kernels without a build switch: for BGRA onto BGRA
#   with the normal blend and no clip, for kBgrx onto BGRA likewise, and for
#   BGRA onto an 8bpp mask from 128 pixels on. Each kernel is a vector loop
#   inside `#if HWY_TARGET != HWY_SCALAR` followed by PDFium's scalar code for
#   what the loop left. The stub makes HWY_SCALAR the target, as Highway's own
#   HWY_COMPILE_ONLY_SCALAR does, so the scalar code runs for every pixel.
#
# PDF_USE_LIBYUV and PDF_USE_SKIA are not defined: libyuv and Skia are not in
# the tree either, and the port is of the rows without them. (With libyuv one
# row differs from the scalar one: kBgr onto kBgrx, normal blend, no clip,
# where libyuv writes 0xFF into the unused 4th byte of each pixel.)
#
# -ffp-contract=off as in the reference build of crates/agg: Chromium's
# compiler configuration, with which PDFium is built, turns the contraction
# of a * b + c into a fused multiply-add off. The compositor has no floating
# point, so it makes no difference here.
set -eu
SRC="$1"
OUT="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT"
DIB="$SRC/core/fxge/dib"
FXCRT="$SRC/core/fxcrt"
FILES="$HERE/driver.cpp $DIB/cfx_scanlinecompositor.cpp $DIB/blend.cpp \
  $DIB/cfx_scanlinecompositor_hwy.cpp $FXCRT/fx_memory.cpp \
  $FXCRT/fx_memory_malloc.cpp $FXCRT/debug/alias.cc"
FLAGS="-std=c++20 -ffp-contract=off -I$HERE/stubs -I$SRC -Wno-deprecated"
clang++ $FLAGS -O2 -o "$OUT/driver" $FILES
# The same with the sanitizers, to see that no case relies on undefined
# behaviour of the original or has it read or write outside a scanline.
clang++ $FLAGS -O1 -g -fsanitize=undefined,address -fno-sanitize-recover=all \
  -o "$OUT/driver-san" $FILES
