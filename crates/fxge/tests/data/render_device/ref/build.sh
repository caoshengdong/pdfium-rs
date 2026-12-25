#!/bin/sh
# Builds the reference driver from PDFium's own CFX_RenderDevice.
#
# usage: build.sh <pdfium-src> <out-dir>
#
# What is compiled is PDFium's, unedited: the render device
# (cfx_renderdevice.cpp), CFX_Color (cfx_color.cpp), and under them all that
# the reference of the AGG device is built from (see
# ../../agg_device/ref/build.sh): the AGG device, Anti-Grain Geometry, the
# interface of the driver, paths and graph states, core/fxge/dib and of
# core/fxcrt the coordinates, FXSYS_round and the allocator in its malloc
# form. The flags and the stubs (../../agg_device/ref/stubs: Chromium's
# build_config.h, Highway with its scalar target only, ICU's uchar.h) are
# those of that build, for the reasons given there. With that
# build_config.h the platform is not Apple's, so that the bitmap that
# CreateCompatibleBitmap() makes for a device without alpha is kBgr.
#
# What is not compiled: the fonts. DrawNormalText() and DrawTextPath() of
# the device are never called; what they call is defined in font_stubs.cpp,
# to link.
set -eu
SRC="$1"
OUT="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
STUBS="$HERE/../../agg_device/ref/stubs"
mkdir -p "$OUT"
FXGE="$SRC/core/fxge"
DIB="$FXGE/dib"
AGG="$SRC/third_party/agg23"
FXCRT="$SRC/core/fxcrt"
FILES="$HERE/driver.cpp $HERE/font_stubs.cpp \
  $FXGE/cfx_renderdevice.cpp $FXGE/cfx_color.cpp \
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
  -DPDF_ENABLE_FONTATIONS -I$STUBS -I$SRC -Wno-deprecated"
clang++ $FLAGS -O2 -o "$OUT/driver" $FILES
# The same with the sanitizers, to see which cases rely on undefined
# behaviour of the original or have it read or write outside a buffer.
clang++ $FLAGS -O1 -g -fsanitize=undefined,address -fno-sanitize-recover=all \
  -o "$OUT/driver-san" $FILES
