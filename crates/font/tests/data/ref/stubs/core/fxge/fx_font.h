// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Stub: the name of a glyph is written as its Unicode value. The names
// themselves are checked in crates/fontdata.
#ifndef CORE_FXGE_FX_FONT_H_
#define CORE_FXGE_FX_FONT_H_
#include "core/fxcrt/bytestring.h"
inline ByteString AdobeNameFromUnicode(wchar_t unicode) {
  return ByteString::Format("u%x", static_cast<unsigned>(unicode));
}
#endif  // CORE_FXGE_FX_FONT_H_
