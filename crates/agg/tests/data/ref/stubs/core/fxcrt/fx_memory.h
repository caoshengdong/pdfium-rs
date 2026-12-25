// Stub of core/fxcrt/fx_memory.h for the reference build of third_party/agg23.
#ifndef CORE_FXCRT_FX_MEMORY_H_
#define CORE_FXCRT_FX_MEMORY_H_
#include <stdlib.h>
#include <string.h>
// FX_Alloc returns cleared memory, FX_AllocUninit does not; neither returns
// null.
inline void* RefCalloc(size_t n, size_t size) {
  void* p = calloc(n ? n : 1, size);
  if (!p) abort();
  return p;
}
inline void* RefMalloc(size_t n, size_t size) {
  void* p = malloc((n ? n : 1) * size);
  if (!p) abort();
  return p;
}
#define FX_Alloc(type, size) static_cast<type*>(RefCalloc(size, sizeof(type)))
#define FX_Alloc2D(type, w, h) \
  static_cast<type*>(RefCalloc(size_t(w) * size_t(h), sizeof(type)))
#define FX_AllocUninit(type, size) \
  static_cast<type*>(RefMalloc(size, sizeof(type)))
#define FX_Free(ptr) free(ptr)
#endif
