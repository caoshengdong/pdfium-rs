#!/bin/sh
# Copyright 2014 The PDFium Authors
# Use of this source code is governed by a BSD-style license that can be
# found in the LICENSE file.
#
# Builds the reference driver from PDFium's own files: the CMaps, the CMap
# parser, the ToUnicode and CID to Unicode maps, the encodings and the font
# globals of core/fpdfapi/font, with the strings of core/fxcrt, the simple
# parser and the embedded CMaps under them. What they need of the object
# model and of the font classes is in stubs/.
#
# usage: build.sh <pdfium-src> <out-dir>
#
# How to make the reference again and compare:
#
#   build.sh <pdfium-src> <out-dir>
#   FONT_CASES_OUT=<out-dir>/cases.bin cargo test -p pdfium-rs-font \
#       --test cxx_reference write_cases -- --ignored
#   <out-dir>/driver <out-dir>/cases.bin > ../cxx_reference.txt
#
# `driver <cases> <number>` prints all that goes into the checksum of a case.
set -eu
SRC="$1"
OUT="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT/gen"

cut_out() {
  # The lines of file $1 from the one that begins with $2 to the first that
  # ends with "};".
  awk -v begin="$2" 'index($0, begin) == 1 { on = 1 } on { print } on && /};$/ { exit }' "$1"
}
cut_out "$SRC/core/fpdfapi/font/cpdf_cidfont.h" "enum class CIDSet" > "$OUT/gen/cidset.inc"
{
  echo '#include "core/fpdfapi/parser/fpdf_parser_decode.h"'
  echo '#include "core/fpdfapi/parser/fpdf_parser_utility.h"'
  cut_out "$SRC/core/fpdfapi/parser/fpdf_parser_utility.cpp" "const char kPDFCharTypes"
  cut_out "$SRC/core/fpdfapi/parser/fpdf_parser_decode.cpp" "const std::array<uint16_t, 256> kPDFDocEncoding"
} > "$OUT/gen/tables.cpp"

FONT="$SRC/core/fpdfapi/font"
CMAPS="$SRC/core/fpdfapi/cmaps"
CRT="$SRC/core/fxcrt"
FILES="$HERE/driver.cpp $OUT/gen/tables.cpp \
  $FONT/cpdf_cid2unicodemap.cpp $FONT/cpdf_cmap.cpp $FONT/cpdf_cmapparser.cpp \
  $FONT/cpdf_fontencoding.cpp $FONT/cpdf_fontglobals.cpp \
  $FONT/cpdf_tounicodemap.cpp $SRC/core/fpdfapi/parser/cpdf_simple_parser.cpp \
  $CMAPS/fpdf_cmaps.cpp $CMAPS/CNS1/*.cpp $CMAPS/GB1/*.cpp \
  $CMAPS/Japan1/*.cpp $CMAPS/Korea1/*.cpp \
  $CRT/bytestring.cpp $CRT/widestring.cpp $CRT/string_template.cpp \
  $CRT/string_data_template.cpp $CRT/fx_string.cpp $CRT/fx_extension.cpp \
  $CRT/fx_system.cpp $CRT/fx_memory.cpp $CRT/fx_memory_malloc.cpp \
  $CRT/fx_codepage.cpp $CRT/code_point_view.cpp $CRT/debug/alias.cc"
FLAGS="-std=c++20 -I$HERE/stubs -I$OUT -I$SRC -w"
# With assertions, so that the DCHECKs of the original take part.
clang++ $FLAGS -O2 -o "$OUT/driver" $FILES
clang++ $FLAGS -O1 -g -fsanitize=undefined,address -fno-sanitize-recover=all \
  -o "$OUT/driver-san" $FILES
