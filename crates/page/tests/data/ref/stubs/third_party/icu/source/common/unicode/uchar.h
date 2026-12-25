// Stub of ICU's unicode/uchar.h for the reference build: the character
// classes that core/fxcrt/fx_extension.h wraps, from the C library. None of
// them is used by the code under test.
#ifndef STUB_UNICODE_UCHAR_H_
#define STUB_UNICODE_UCHAR_H_
#include <stdint.h>
#include <wctype.h>
typedef int32_t UChar32;
typedef int8_t UBool;
inline UBool u_islower(UChar32 c) { return iswlower(c) != 0; }
inline UBool u_isupper(UChar32 c) { return iswupper(c) != 0; }
inline UChar32 u_tolower(UChar32 c) { return towlower(c); }
inline UChar32 u_toupper(UChar32 c) { return towupper(c); }
inline UBool u_isalpha(UChar32 c) { return iswalpha(c) != 0; }
inline UBool u_isalnum(UChar32 c) { return iswalnum(c) != 0; }
inline UBool u_isspace(UChar32 c) { return iswspace(c) != 0; }
#endif  // STUB_UNICODE_UCHAR_H_
