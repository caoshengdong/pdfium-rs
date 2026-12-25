// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Stub: the constant that the files compiled here take from CPDF_Font.
#ifndef CORE_FPDFAPI_FONT_CPDF_FONT_H_
#define CORE_FPDFAPI_FONT_CPDF_FONT_H_
#include <stdint.h>

#include "core/fpdfapi/parser/cpdf_dictionary.h"
#include "core/fpdfapi/parser/cpdf_stream.h"
#include "core/fpdfapi/parser/cpdf_stream_acc.h"
#include "core/fxcrt/fx_string.h"
#include "core/fxcrt/retain_ptr.h"
class CPDF_Font : public Retainable {
 public:
  static constexpr uint32_t kInvalidCharCode = static_cast<uint32_t>(-1);
};
#endif  // CORE_FPDFAPI_FONT_CPDF_FONT_H_
