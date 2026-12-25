// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Stub: the table that cpdf_fontencoding.cpp uses. build.sh cuts it out of
// the original.
#ifndef CORE_FPDFAPI_PARSER_FPDF_PARSER_DECODE_H_
#define CORE_FPDFAPI_PARSER_FPDF_PARSER_DECODE_H_
#include <stdint.h>

#include <array>
extern const std::array<uint16_t, 256> kPDFDocEncoding;
#endif  // CORE_FPDFAPI_PARSER_FPDF_PARSER_DECODE_H_
