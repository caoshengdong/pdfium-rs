// Stub of core/fxcrt/fx_system.h for the reference build of third_party/agg23.
#ifndef CORE_FXCRT_FX_SYSTEM_H_
#define CORE_FXCRT_FX_SYSTEM_H_
#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
// As in PDFium.
#define FXSYS_PI 3.1415926535897932384626433832795f
// core/fxcrt/fx_system.cpp
inline float FXSYS_sqrt2(float a, float b) {
  return sqrtf(a * a + b * b);
}
#endif
