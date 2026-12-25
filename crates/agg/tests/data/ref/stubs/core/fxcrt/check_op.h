// Stub of core/fxcrt/check_op.h for the reference build of third_party/agg23.
#ifndef CORE_FXCRT_CHECK_OP_H_
#define CORE_FXCRT_CHECK_OP_H_
#include <stdio.h>
#include <stdlib.h>
#define REF_CHECK(cond)                                     \
  do {                                                      \
    if (!(cond)) {                                          \
      fprintf(stderr, "CHECK failed: %s\n", #cond);         \
      abort();                                              \
    }                                                       \
  } while (0)
#define CHECK_GT(a, b) REF_CHECK((a) > (b))
#define CHECK_GE(a, b) REF_CHECK((a) >= (b))
#define DCHECK_GT(a, b) (void)0
#endif
