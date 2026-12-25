#!/bin/sh
# Builds the reference driver from PDFium's own core/fxge/agg.
#
# usage: build.sh <pdfium-src> <out-dir>
#
# What is compiled is PDFium's, unedited: the AGG device
# (cfx_agg_devicedriver.cpp, cfx_agg_cliprgn.cpp, cfx_agg_bitmapcomposer.cpp,
# cfx_agg_imagerenderer.cpp), Anti-Grain Geometry (third_party/agg23), the
# interface of the device (renderdevicedriver_iface.cpp), paths and graph
# states (cfx_path.cpp, cfx_graphstatedata.cpp), all of core/fxge/dib that
# the device draws with (the bitmaps, the scanline compositor and the blend
# modes, the stretcher and its engine, the transformer, with their Highway
# files) and of core/fxcrt the coordinates, FXSYS_round and the allocator in
# its malloc form.
#
# What is not compiled:
#
# - The fonts. DrawDeviceText() of the device, as it is on the platforms
#   other than Apple's (see stubs/build/build_config.h), draws nothing.
# - CFX_RenderDevice. cfx_agg_devicedriver.cpp defines its AttachAggImpl(),
#   which is not called; the two functions that one calls are defined in
#   driver.cpp, to link.
#
# What PDFium's tree does not hold is stubbed in stubs/:
#
# - build/build_config.h, Chromium's, for the few macros core/fxcrt and
#   core/fxge ask of it.
# - third_party/highway (fetched by gclient, not in the tree). The stub makes
#   HWY_SCALAR the only target, as Highway's own HWY_COMPILE_ONLY_SCALAR
#   does: the scalar code is what the port has, and the kernels are stated,
#   and tested by PDFium, to give its bytes.
# - third_party/icu's unicode/uchar.h, which core/fxcrt/fx_extension.h wraps
#   inline; nothing compiled here calls it.
#
# -DPDF_USE_AGG -DPDF_ENABLE_FONTATIONS: core/fxge/cfx_gemodule.h, which
# cfx_dibitmap.cpp includes, wants a renderer and a font backend to be named;
# these two need no header from outside the tree. PDF_USE_LIBYUV and
# PDF_USE_SKIA are not defined: the rows of the compositor are PDFium's own.
#
# -DNDEBUG: a release build, in which DCHECK() checks nothing. The device is
# also given what a debug build refuses (8 bits per pixel with the red byte
# first), and the port has to do then what a release build does.
#
# -ffp-contract=off as in the reference build of crates/agg: Chromium's
# compiler configuration, with which PDFium is built, turns the contraction
# of a * b + c into a fused multiply-add off.
set -eu
SRC="$1"
OUT="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT"
FXGE="$SRC/core/fxge"
DIB="$FXGE/dib"
AGG="$SRC/third_party/agg23"
FXCRT="$SRC/core/fxcrt"
FILES="$HERE/driver.cpp \
  $FXGE/agg/cfx_agg_devicedriver.cpp $FXGE/agg/cfx_agg_cliprgn.cpp \
  $FXGE/agg/cfx_agg_bitmapcomposer.cpp $FXGE/agg/cfx_agg_imagerenderer.cpp \
  $AGG/agg_curves.cpp $AGG/agg_path_storage.cpp \
  $AGG/agg_rasterizer_scanline_aa.cpp $AGG/agg_vcgen_dash.cpp \
  $AGG/agg_vcgen_stroke.cpp \
  $FXGE/renderdevicedriver_iface.cpp $FXGE/cfx_path.cpp \
  $FXGE/cfx_graphstatedata.cpp $FXGE/calculate_pitch.cpp \
  $DIB/cstretchengine.cpp $DIB/cstretchengine_hwy.cpp \
  $DIB/cfx_imagestretcher.cpp $DIB/cfx_bitmapstorer.cpp $DIB/cfx_dibbase.cpp \
  $DIB/cfx_dibitmap.cpp $DIB/cfx_dibitmap_hwy.cpp $DIB/cfx_imagetransformer.cpp \
  $DIB/cfx_scanlinecompositor.cpp $DIB/cfx_scanlinecompositor_hwy.cpp \
  $DIB/blend.cpp $DIB/fx_dib.cpp \
  $FXCRT/fx_coordinates.cpp $FXCRT/fx_system.cpp $FXCRT/fx_memory.cpp \
  $FXCRT/fx_memory_malloc.cpp $FXCRT/debug/alias.cc"
FLAGS="-std=c++20 -ffp-contract=off -DNDEBUG -DPDF_USE_AGG \
  -DPDF_ENABLE_FONTATIONS -I$HERE/stubs -I$SRC -Wno-deprecated"
clang++ $FLAGS -O2 -o "$OUT/driver" $FILES
# The same with the sanitizers, to see which cases rely on undefined
# behaviour of the original or have it read or write outside a buffer.
clang++ $FLAGS -O1 -g -fsanitize=undefined,address -fno-sanitize-recover=all \
  -o "$OUT/driver-san" $FILES
