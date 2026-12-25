// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Stub: a stream is its decoded data.
#ifndef CORE_FPDFAPI_PARSER_CPDF_STREAM_H_
#define CORE_FPDFAPI_PARSER_CPDF_STREAM_H_
#include <stdint.h>

#include <vector>

#include "core/fxcrt/retain_ptr.h"
#include "core/fxcrt/span.h"
class CPDF_Stream : public Retainable {
 public:
  CONSTRUCT_VIA_MAKE_RETAIN;
  std::vector<uint8_t> data_;

 private:
  explicit CPDF_Stream(pdfium::span<const uint8_t> data)
      : data_(data.begin(), data.end()) {}
};
#endif  // CORE_FPDFAPI_PARSER_CPDF_STREAM_H_
