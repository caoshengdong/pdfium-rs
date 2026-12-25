// Stub of Highway's hwy/highway.h for the reference build of
// core/fxge/dib/cfx_scanlinecompositor_hwy.cpp.
//
// It makes the one compiled target HWY_SCALAR. PDFium's kernels are written
// as a vector loop inside `#if HWY_TARGET != HWY_SCALAR` followed by a scalar
// tail that takes whatever the loop left; with the scalar target the loop is
// compiled out and the tail, PDFium's own scalar code, does every pixel. That
// is also what the real Highway does when it is built with
// HWY_COMPILE_ONLY_SCALAR. Nothing of PDFium is edited for this.
#ifndef REF_STUB_HWY_HIGHWAY_H_
#define REF_STUB_HWY_HIGHWAY_H_

#include <stddef.h>
#include <stdint.h>

#define HWY_SCALAR 1
#define HWY_TARGET HWY_SCALAR
// The set of compiled targets: only the scalar one. cstretchengine_hwy.cpp
// asks for it in StretchHorzSimdAvailable().
#define HWY_TARGETS HWY_SCALAR
#define HWY_NAMESPACE N_SCALAR
#define HWY_ONCE 1
#define HWY_INLINE inline
#define HWY_BEFORE_NAMESPACE() static_assert(true, "")
#define HWY_AFTER_NAMESPACE() static_assert(true, "")
// One target: nothing to export, and the dispatch is a direct call.
#define HWY_EXPORT(func) static_assert(true, "")
#define HWY_DYNAMIC_DISPATCH(func) N_SCALAR::func

// The two helper templates outside the `#if` (Div255, AlphaMergeLanes) name
// these; they are never instantiated for the scalar target, so declarations
// are enough for the names to be found.
namespace hwy {
namespace N_SCALAR {
template <class V>
struct DFromVStub {};
template <class V>
using DFromV = DFromVStub<V>;
template <int kBits, class V>
V ShiftRight(V v);
template <class V>
V Add(V a, V b);
template <class V>
V Sub(V a, V b);
template <class V>
V Mul(V a, V b);
template <class D, class T>
void Set(D d, T t);
}  // namespace N_SCALAR
}  // namespace hwy

#endif  // REF_STUB_HWY_HIGHWAY_H_
