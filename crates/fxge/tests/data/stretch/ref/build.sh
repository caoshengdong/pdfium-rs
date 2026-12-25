#!/bin/sh
# Builds the reference driver from PDFium's own core/fxge/dib.
#
# usage: build.sh <pdfium-src> <out-dir>
#
# What is compiled is PDFium's, unedited: the stretch engine
# (cstretchengine.cpp, cstretchengine_hwy.cpp), CFX_ImageStretcher,
# CFX_BitmapStorer, the bitmaps themselves (cfx_dibbase.cpp, cfx_dibitmap.cpp,
# fx_dib.cpp, calculate_pitch.cpp) with what those need to link
# (cfx_imagetransformer.cpp, cfx_scanlinecompositor.cpp, blend.cpp and their
# Highway files), and of core/fxcrt the coordinates, FXSYS_round and the
# allocator in its malloc form. What PDFium's tree does not hold is stubbed
# in stubs/:
#
# - build/build_config.h, Chromium's, for the few macros core/fxcrt asks of
#   it.
# - third_party/highway (fetched by gclient, not in the tree). The stub makes
#   HWY_SCALAR the only target, as Highway's own HWY_COMPILE_ONLY_SCALAR
#   does. StretchHorzSimdAvailable() is then false, PlanHorzGroups() plans no
#   group, and every destination column takes the per-column path of
#   ContinueStretchHorz(), which is the path the port has. (The kernels for
#   groups of four columns are stated, and tested by PDFium, to give the bytes
#   of that path.)
# - third_party/icu's unicode/uchar.h, which core/fxcrt/fx_extension.h wraps
#   inline; nothing compiled here calls it.
#
# -DPDF_USE_AGG -DPDF_ENABLE_FONTATIONS: core/fxge/cfx_gemodule.h, which
# cfx_dibitmap.cpp includes, wants a renderer and a font backend to be named;
# these two need no header from outside the tree. PDF_USE_LIBYUV and
# PDF_USE_SKIA are not defined.
#
# -ffp-contract=off as in the reference build of crates/agg: Chromium's
# compiler configuration, with which PDFium is built, turns the contraction
# of a * b + c into a fused multiply-add off, and the weights of the engine
# are calculated in floating point.
set -eu
SRC="$1"
OUT="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT"
DIB="$SRC/core/fxge/dib"
FXCRT="$SRC/core/fxcrt"
FILES="$HERE/driver.cpp $DIB/cstretchengine.cpp $DIB/cstretchengine_hwy.cpp \
  $DIB/cfx_imagestretcher.cpp $DIB/cfx_bitmapstorer.cpp $DIB/cfx_dibbase.cpp \
  $DIB/cfx_dibitmap.cpp $DIB/cfx_dibitmap_hwy.cpp $DIB/cfx_imagetransformer.cpp \
  $DIB/cfx_scanlinecompositor.cpp $DIB/cfx_scanlinecompositor_hwy.cpp \
  $DIB/blend.cpp $DIB/fx_dib.cpp $SRC/core/fxge/calculate_pitch.cpp \
  $FXCRT/fx_coordinates.cpp $FXCRT/fx_system.cpp $FXCRT/fx_memory.cpp \
  $FXCRT/fx_memory_malloc.cpp $FXCRT/debug/alias.cc"
FLAGS="-std=c++20 -ffp-contract=off -DPDF_USE_AGG -DPDF_ENABLE_FONTATIONS \
  -I$HERE/stubs -I$SRC -Wno-deprecated"
clang++ $FLAGS -O2 -o "$OUT/driver" $FILES
# The same with the sanitizers, to see that no case relies on undefined
# behaviour of the original or has it read or write outside a buffer.
clang++ $FLAGS -O1 -g -fsanitize=undefined,address -fno-sanitize-recover=all \
  -o "$OUT/driver-san" $FILES
