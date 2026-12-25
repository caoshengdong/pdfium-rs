// Stub of fast_float for the reference build: from_chars() by strtof() and
// strtod(), which round correctly as fast_float does. The only numbers that
// are parsed in the reference run are the plain decimal constants of
// PostScript calculator programs.
#ifndef STUB_FAST_FLOAT_H_
#define STUB_FAST_FLOAT_H_
#include <errno.h>
#include <stdlib.h>
#include <string>
#include <system_error>
namespace fast_float {
enum chars_format : int { general = 1, allow_leading_plus = 2 };
template <typename CharT>
struct from_chars_result_t {
  const CharT* ptr;
  std::errc ec;
};
template <typename CharT, typename T>
from_chars_result_t<CharT> from_chars(const CharT* first,
                                      const CharT* last,
                                      T& value,
                                      chars_format = chars_format::general) {
  std::string text;
  for (const CharT* p = first; p != last; ++p) {
    text.push_back(static_cast<char>(*p));
  }
  char* end = nullptr;
  errno = 0;
  if (sizeof(T) == sizeof(float)) {
    value = static_cast<T>(strtof(text.c_str(), &end));
  } else {
    value = static_cast<T>(strtod(text.c_str(), &end));
  }
  if (end == text.c_str()) {
    return {first, std::errc::invalid_argument};
  }
  return {first + (end - text.c_str()),
          errno == ERANGE ? std::errc::result_out_of_range : std::errc()};
}
}  // namespace fast_float
#endif  // STUB_FAST_FLOAT_H_
