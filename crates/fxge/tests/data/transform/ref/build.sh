#!/bin/sh
# Builds the reference driver of the image transformer from PDFium's own
# core/fxge/dib.
#
# usage: build.sh <pdfium-src> <out-dir>
#
# What is compiled is PDFium's, unedited: CFX_ImageTransformer
# (cfx_imagetransformer.cpp) and what it works with, CFX_ImageStretcher, the
# stretch engine (cstretchengine.cpp, cstretchengine_hwy.cpp),
# CFX_BitmapStorer, the bitmaps themselves (cfx_dibbase.cpp, cfx_dibitmap.cpp,
# fx_dib.cpp, calculate_pitch.cpp) with what those need to link
# (cfx_scanlinecompositor.cpp, blend.cpp and their Highway files), and of
# core/fxcrt the coordinates, FXSYS_roundf and the allocator in its malloc
# form.
#
# What PDFium's tree does not hold (Chromium's build/build_config.h, Highway
# with HWY_SCALAR as its only target, ICU's unicode/uchar.h) is stubbed, with
# the stubs of the stretch engine reference: see ../../stretch/ref/build.sh
# for what they are and for the defines.
#
# -ffp-contract=off as in the reference builds of crates/agg and of the
# stretch engine: Chromium's compiler configuration, with which PDFium is
# built, turns the contraction of a * b + c into a fused multiply-add off,
# and the transformer calculates where a pixel comes from as
# a * x + c * y + e in floating point.
set -eu
SRC="$1"
OUT="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
STUBS="$HERE/../../stretch/ref/stubs"
mkdir -p "$OUT"
DIB="$SRC/core/fxge/dib"
FXCRT="$SRC/core/fxcrt"
FILES="$HERE/driver.cpp $DIB/cfx_imagetransformer.cpp $DIB/cstretchengine.cpp \
  $DIB/cstretchengine_hwy.cpp $DIB/cfx_imagestretcher.cpp \
  $DIB/cfx_bitmapstorer.cpp $DIB/cfx_dibbase.cpp $DIB/cfx_dibitmap.cpp \
  $DIB/cfx_dibitmap_hwy.cpp $DIB/cfx_scanlinecompositor.cpp \
  $DIB/cfx_scanlinecompositor_hwy.cpp $DIB/blend.cpp $DIB/fx_dib.cpp \
  $SRC/core/fxge/calculate_pitch.cpp $FXCRT/fx_coordinates.cpp \
  $FXCRT/fx_system.cpp $FXCRT/fx_memory.cpp $FXCRT/fx_memory_malloc.cpp \
  $FXCRT/debug/alias.cc"
FLAGS="-std=c++20 -ffp-contract=off -DPDF_USE_AGG -DPDF_ENABLE_FONTATIONS \
  -I$STUBS -I$SRC -Wno-deprecated"
clang++ $FLAGS -O2 -o "$OUT/driver" $FILES
# The same with the sanitizers, to see that no case relies on undefined
# behaviour of the original or has it read or write outside a buffer.
clang++ $FLAGS -O1 -g -fsanitize=undefined,address -fno-sanitize-recover=all \
  -o "$OUT/driver-san" $FILES
