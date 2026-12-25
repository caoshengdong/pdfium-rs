// Stub of absl/container/flat_hash_set.h for the reference build:
// bytestring_pool.cpp keeps the names of a document in one, which
// std::unordered_set does as well.
#ifndef STUB_ABSL_CONTAINER_FLAT_HASH_SET_H_
#define STUB_ABSL_CONTAINER_FLAT_HASH_SET_H_
#include <unordered_set>
namespace absl {
template <typename T>
using flat_hash_set = std::unordered_set<T>;
}  // namespace absl
#endif  // STUB_ABSL_CONTAINER_FLAT_HASH_SET_H_
