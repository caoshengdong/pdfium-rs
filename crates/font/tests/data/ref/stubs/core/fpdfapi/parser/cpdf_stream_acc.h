// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Stub: see cpdf_stream.h.
#ifndef CORE_FPDFAPI_PARSER_CPDF_STREAM_ACC_H_
#define CORE_FPDFAPI_PARSER_CPDF_STREAM_ACC_H_
#include <utility>

#include "core/fpdfapi/parser/cpdf_stream.h"
class CPDF_StreamAcc : public Retainable {
 public:
  CONSTRUCT_VIA_MAKE_RETAIN;
  void LoadAllDataFiltered() {}
  pdfium::span<const uint8_t> GetSpan() const { return stream_->data_; }

 private:
  explicit CPDF_StreamAcc(RetainPtr<const CPDF_Stream> stream)
      : stream_(std::move(stream)) {}
  RetainPtr<const CPDF_Stream> stream_;
};
#endif  // CORE_FPDFAPI_PARSER_CPDF_STREAM_ACC_H_
