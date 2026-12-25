#include <stdio.h>
#include <math.h>
#include <stdint.h>
#include <string.h>
int main(void) {
  /* deterministic sweep: bit patterns from an LCG plus special values */
  uint32_t x = 12345u;
  for (int i = 0; i < 6000; i++) {
    x = x * 1664525u + 1013904223u;
    uint32_t bits = x;
    /* keep exponents in a range where %.4f is interesting */
    if (i % 4) { bits = (bits & 0x807fffffu) | ((uint32_t)(100 + (x >> 9) % 60) << 23); }
    float f; memcpy(&f, &bits, 4);
    if (isnan(f)) continue;
    printf("%08x %.4f\n", bits, f);
  }
  float specials[] = {0.0f, -0.0f, 0.00004f, -0.00004f, 0.00005f, 0.00015f, 0.00025f, 0.00035f, 1.5f, -2.25f, 1e12f, 0.5f, 0.125f, 0.0625f, 0.03125f, 2.00005f, 1.00015f, 0.99995f, 3e38f, -3e38f, 1e-40f};
  for (unsigned i = 0; i < sizeof specials / sizeof *specials; i++) {
    uint32_t bits; memcpy(&bits, &specials[i], 4);
    printf("%08x %.4f\n", bits, specials[i]);
  }
  printf("7f800000 %.4f\nff800000 %.4f\n", INFINITY, -INFINITY);
  return 0;
}
