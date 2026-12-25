#!/bin/sh
# Builds the reference driver from PDFium's own core/fpdfapi/page (the colour
# spaces, functions, patterns, shadings, mesh streams and their caches), with
# all of core/fpdfapi/parser and core/fxcrt that they stand on, and the hashes
# of core/fdrm.
#
# usage: build.sh <pdfium-src> <out-dir>
#        <out-dir>/driver < ../cases.txt > ../expected.txt
#        <out-dir>/driver_images < ../cases_images.txt > ../expected_images.txt
#
# A second driver, driver_images, has the images: cpdf_dib.cpp and what it
# stands on, core/fxge/dib and the Flate, CCITT, run length, JBIG2 and JPEG
# decoders of core/fxcodec. With the name of a PDF file it loads every image
# of the file; compare_corpus.py runs it and the port over a directory.
#
# What is not PDFium's own:
# * stubs/: build/build_config.h (which comes with Chromium's //build), and
#   four headers of third party libraries that PDFium's tree does not hold
#   (ICU's character classes, two containers of abseil, fast_float::from_chars),
#   none of which decides a result of the cases;
# * zlib and libjpeg-turbo, which PDFium's tree does not hold: those of the
#   system (zlib) and of Homebrew (JPEG=, by default /opt/homebrew);
# * third_party/highway: the stub of the reference builds of crates/fxge,
#   which has the scalar code only;
# * CJPX_Decoder, defined in driver_images.cpp as the port has it for the time
#   being: no JPEG 2000 data can be decoded;
# * fxcodec::IccTransform, defined in case.h as the port has it for the
#   time being: no profile gets a transform.
#
# The fonts and forms that cpdf_docpagedata.cpp also keeps are not built: the
# symbols they would define stay undefined (-undefined dynamic_lookup) and are
# never reached, since no case has a font.
#
# -ffp-contract=off: PDFium is built with Chromium's compiler configuration,
# which turns the contraction of a * b + c into a fused multiply-add off so
# that floating point results are the same on every architecture. Apple's
# clang would contract by default on arm64. Rust never contracts.
set -eu
SRC="$1"
OUT="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT/obj"
JPEG="${JPEG:-/opt/homebrew}"
HIGHWAY="$HERE/../../../../fxge/tests/data/stretch/ref/stubs"
FLAGS="-ffp-contract=off -O1 -I$HERE/stubs -I$SRC -idirafter $HIGHWAY \
  -DUSE_SYSTEM_ZLIB -DUSE_SYSTEM_LIBJPEG -DPDF_USE_AGG \
  -DPDF_ENABLE_FONTATIONS -idirafter $JPEG/include \
  -I$SRC/third_party/libopenjpeg -w"

FILES="$SRC/core/fxge/dib/cfx_cmyk_to_srgb.cpp \
  $SRC/core/fxcodec/fx_codec.cpp $SRC/core/fxcrt/debug/alias.cc \
  $SRC/core/fdrm/fx_crypt.cpp $SRC/core/fdrm/fx_crypt_aes.cpp \
  $SRC/core/fdrm/fx_crypt_sha.cpp"
for name in cpdf_basedcs cpdf_colorspace cpdf_devicecs cpdf_docpagedata cpdf_expintfunc \
  cpdf_function cpdf_iccprofile cpdf_indexedcs cpdf_meshstream cpdf_pattern \
  cpdf_patterncs cpdf_psengine cpdf_psfunc cpdf_sampledfunc \
  cpdf_shadingpattern cpdf_stitchfunc cpdf_tilingpattern; do
  FILES="$FILES $SRC/core/fpdfapi/page/$name.cpp"
done
for file in "$SRC"/core/fxcrt/*.cpp "$SRC"/core/fpdfapi/parser/*.cpp; do
  case "$file" in
    *_unittest.cpp|*_embeddertest.cpp|*_test.cpp|*test_support*) ;;
    *cpdf_test_document*|*windows*|*_pa.cpp|*bidi*|*stream_write_utils*) ;;
    *) FILES="$FILES $file" ;;
  esac
done


for file in "$SRC"/core/fxge/dib/*.cpp "$SRC"/core/fxcodec/jbig2/*.cpp; do
  case "$file" in
    *_unittest.cpp|*_embeddertest.cpp|*/cfx_cmyk_to_srgb.cpp) ;;
    *) FILES="$FILES $file" ;;
  esac
done
for name in fxge/calculate_pitch.cpp fpdfapi/page/cpdf_dib.cpp \
  fpdfapi/page/cpdf_image.cpp fpdfapi/page/jpx_decode_conversion.cpp \
  fxcodec/cfx_codec_memory.cpp fxcodec/data_and_bytes_consumed.cpp \
  fxcodec/image_predictors.cpp fxcodec/scanlinedecoder.cpp \
  fxcodec/basic/basicmodule.cpp fxcodec/fax/faxmodule.cpp \
  fxcodec/flate/flatemodule.cpp fxcodec/jpeg/jpeg_common.c \
  fxcodec/jpeg/jpegmodule.cpp fxcodec/jpeg/libjpeg_scanline_decoder.cpp; do
  FILES="$FILES $SRC/core/$name"
done

OBJECTS=""
for file in $FILES $HERE/driver.cpp $HERE/driver_images.cpp; do
  object="$OUT/obj/$(echo "${file#"$SRC"/}" | tr '/' '_' | sed 's/\.c[cp]*$/.o/')"
  case "$file" in
    *.c) clang $FLAGS -c "$file" -o "$object" & ;;
    *) clang++ -std=c++20 $FLAGS -c "$file" -o "$object" & ;;
  esac
  case "$file" in
    "$HERE"/*) ;;
    *) OBJECTS="$OBJECTS $object" ;;
  esac
done
wait
for driver in driver driver_images; do
  object="$OUT/obj/$(echo "$HERE/$driver.o" | tr '/' '_')"
  clang++ -Wl,-undefined,dynamic_lookup -o "$OUT/$driver" "$object" $OBJECTS \
    -lz "$JPEG/lib/libjpeg.a"
done
