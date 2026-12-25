// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Stub: nothing that the driver calls asks for the case of a character.
#ifndef STUB_UCHAR_H_
#define STUB_UCHAR_H_
#include <stdint.h>
#include <stdlib.h>
typedef int32_t UChar32;
typedef int8_t UBool;
inline UChar32 u_tolower(UChar32) { abort(); }
inline UChar32 u_toupper(UChar32) { abort(); }
inline UBool u_islower(UChar32) { abort(); }
inline UBool u_isupper(UChar32) { abort(); }
inline UBool u_isalpha(UChar32) { abort(); }
inline UBool u_isalnum(UChar32) { abort(); }
inline UBool u_isspace(UChar32) { abort(); }
#endif  // STUB_UCHAR_H_
