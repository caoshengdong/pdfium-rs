// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Stub: nothing that the driver calls reads floating point numbers.
#ifndef STUB_FAST_FLOAT_H_
#define STUB_FAST_FLOAT_H_
#include <stdlib.h>

#include <system_error>
namespace fast_float {
enum class chars_format { general = 0, allow_leading_plus = 1 };
constexpr chars_format operator|(chars_format a, chars_format b) {
  return static_cast<chars_format>(static_cast<int>(a) | static_cast<int>(b));
}
template <typename C>
struct from_chars_result_t {
  const C* ptr;
  std::errc ec;
};
template <typename C, typename T>
from_chars_result_t<C> from_chars(const C*, const C*, T&,
                                  chars_format = chars_format::general) {
  abort();
}
}  // namespace fast_float
#endif  // STUB_FAST_FLOAT_H_
