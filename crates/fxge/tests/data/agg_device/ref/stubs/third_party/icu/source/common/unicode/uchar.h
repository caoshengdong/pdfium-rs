// Stub of ICU's unicode/uchar.h for the reference build of the stretch
// engine. core/fxcrt/fx_extension.h, which core/fxcrt/fx_coordinates.cpp
// includes, wraps a few of ICU's character functions inline; nothing that is
// compiled here calls them. ICU is fetched by gclient and is not in PDFium's
// tree.
#ifndef REF_STUB_UNICODE_UCHAR_H_
#define REF_STUB_UNICODE_UCHAR_H_

#include <stdint.h>
#include <wctype.h>

typedef int32_t UChar32;
typedef int8_t UBool;

inline UBool u_islower(UChar32 c) { return iswlower(static_cast<wint_t>(c)) != 0; }
inline UBool u_isupper(UChar32 c) { return iswupper(static_cast<wint_t>(c)) != 0; }
inline UChar32 u_tolower(UChar32 c) { return static_cast<UChar32>(towlower(static_cast<wint_t>(c))); }
inline UChar32 u_toupper(UChar32 c) { return static_cast<UChar32>(towupper(static_cast<wint_t>(c))); }
inline UBool u_isalpha(UChar32 c) { return iswalpha(static_cast<wint_t>(c)) != 0; }
inline UBool u_isalnum(UChar32 c) { return iswalnum(static_cast<wint_t>(c)) != 0; }
inline UBool u_isspace(UChar32 c) { return iswspace(static_cast<wint_t>(c)) != 0; }

#endif  // REF_STUB_UNICODE_UCHAR_H_
