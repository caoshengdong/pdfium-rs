// Stub of absl/container/inlined_vector.h for the reference build:
// cpdf_sampledfunc.cpp uses InlinedVector as a vector of a given size, which
// std::vector is as well; where the elements are kept changes no result.
#ifndef STUB_ABSL_CONTAINER_INLINED_VECTOR_H_
#define STUB_ABSL_CONTAINER_INLINED_VECTOR_H_
#include <stddef.h>
#include <memory>
#include <vector>
namespace absl {
template <typename T, size_t N, typename A = std::allocator<T>>
using InlinedVector = std::vector<T, A>;
}  // namespace absl
#endif  // STUB_ABSL_CONTAINER_INLINED_VECTOR_H_
