// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Stub: the stock fonts are not looked at.
#ifndef CORE_FPDFAPI_FONT_CPDF_STOCKFONTARRAY_H_
#define CORE_FPDFAPI_FONT_CPDF_STOCKFONTARRAY_H_
#include "core/fpdfapi/font/cpdf_font.h"
#include "core/fxge/cfx_standardfont.h"
class CPDF_StockFontArray {
 public:
  RetainPtr<CPDF_Font> GetFont(CFX_StandardFont::Index) const { return nullptr; }
  void SetFont(CFX_StandardFont::Index, RetainPtr<CPDF_Font>) {}
};
#endif  // CORE_FPDFAPI_FONT_CPDF_STOCKFONTARRAY_H_
