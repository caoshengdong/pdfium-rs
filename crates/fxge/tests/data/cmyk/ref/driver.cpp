// Reference values of PDFium's AdobeCmykToStandardRgb and
// AdobeCmykToStandardRgbF, from the original cfx_cmyk_to_srgb.cpp.
//
// usage: driver grid <out.bin>     the grid of kGrid^4 inputs, 3 bytes each
//        driver floats <out.bin>   kFloatCases records of 4 inputs and 3
//                                  results, as little-endian float bits
//        driver digest <step>      FNV-1a 64 of the results for every
//                                  c, m, y, k from 0 to 255 in steps of
//                                  <step> (255 always included), in order
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <vector>

#include "core/fxge/dib/cfx_cmyk_to_srgb.h"

namespace {

// The values of each of c, m, y and k in the grid: the ends, and the
// neighbourhood of the steps of 32 between which the table is interpolated.
const uint8_t kGrid[] = {0,   1,   15,  16,  17,  31,  32,  33,  64,  95,
                         96,  111, 112, 127, 128, 143, 144, 223, 254, 255};
const int kGridSize = sizeof(kGrid);
const int kFloatCases = 4000;

// The generator of the float cases: a 64-bit LCG (Knuth's MMIX constants).
uint64_t g_state = 0x243F6A8885A308D3ull;
uint32_t Next() {
  g_state = g_state * 6364136223846793005ull + 1442695040888963407ull;
  return static_cast<uint32_t>(g_state >> 32);
}

void PutFloat(FILE* f, float v) {
  uint32_t bits;
  memcpy(&bits, &v, 4);
  uint8_t b[4] = {static_cast<uint8_t>(bits), static_cast<uint8_t>(bits >> 8),
                  static_cast<uint8_t>(bits >> 16),
                  static_cast<uint8_t>(bits >> 24)};
  fwrite(b, 1, 4, f);
}

float FloatCase(int i, int component) {
  // The first cases are the special values of the unit test and of the
  // comment in the original, then values on the 255 steps, then random ones
  // in [0, 1], and at the end random ones in [-1, 2].
  static const float kSpecial[][4] = {
      {0.0f, 0.25f, 0.5f, 1.0f},
      {0.0f, 0.0f, 0.0f, 0.0f},
      {1.0f, 1.0f, 1.0f, 1.0f},
      {0.0019607842f, 0.0019607842f, 0.0019607842f, 0.0019607842f},
      {0.5f, 0.5f, 0.5f, 0.5f},
      {1.0f, 0.0f, 0.0f, 0.0f},
      {0.0f, 1.0f, 0.0f, 0.0f},
      {0.0f, 0.0f, 1.0f, 0.0f},
      {0.0f, 0.0f, 0.0f, 1.0f},
  };
  const int special = sizeof(kSpecial) / sizeof(kSpecial[0]);
  if (i < special) {
    return kSpecial[i][component];
  }
  uint32_t r = Next();
  if (i < 500) {
    // On a step, and half a step off.
    return static_cast<float>(r % 511) / 510.0f;
  }
  if (i < 3500) {
    return static_cast<float>(r >> 8) / 16777216.0f;
  }
  return static_cast<float>(r >> 8) / 16777216.0f * 3.0f - 1.0f;
}

}  // namespace

int main(int argc, char** argv) {
  if (argc == 3 && !strcmp(argv[1], "grid")) {
    FILE* f = fopen(argv[2], "wb");
    if (!f) {
      return 1;
    }
    for (int c = 0; c < kGridSize; ++c) {
      for (int m = 0; m < kGridSize; ++m) {
        for (int y = 0; y < kGridSize; ++y) {
          for (int k = 0; k < kGridSize; ++k) {
            FX_RGB_STRUCT<uint8_t> rgb = fxge::AdobeCmykToStandardRgb(
                kGrid[c], kGrid[m], kGrid[y], kGrid[k]);
            uint8_t b[3] = {rgb.red, rgb.green, rgb.blue};
            fwrite(b, 1, 3, f);
          }
        }
      }
    }
    fclose(f);
    return 0;
  }
  if (argc == 3 && !strcmp(argv[1], "floats")) {
    FILE* f = fopen(argv[2], "wb");
    if (!f) {
      return 1;
    }
    for (int i = 0; i < kFloatCases; ++i) {
      float in[4];
      for (int n = 0; n < 4; ++n) {
        in[n] = FloatCase(i, n);
      }
      FX_RGB_STRUCT<float> rgb =
          fxge::AdobeCmykToStandardRgbF(in[0], in[1], in[2], in[3]);
      for (int n = 0; n < 4; ++n) {
        PutFloat(f, in[n]);
      }
      PutFloat(f, rgb.red);
      PutFloat(f, rgb.green);
      PutFloat(f, rgb.blue);
    }
    fclose(f);
    return 0;
  }
  if (argc == 3 && !strcmp(argv[1], "digest")) {
    const int step = atoi(argv[2]);
    if (step < 1) {
      return 2;
    }
    std::vector<uint8_t> values;
    for (int v = 0; v < 255; v += step) {
      values.push_back(static_cast<uint8_t>(v));
    }
    values.push_back(255);
    uint64_t hash = 0xcbf29ce484222325ull;
    for (uint8_t c : values) {
      for (uint8_t m : values) {
        for (uint8_t y : values) {
          for (uint8_t k : values) {
            FX_RGB_STRUCT<uint8_t> rgb =
                fxge::AdobeCmykToStandardRgb(c, m, y, k);
            hash = (hash ^ rgb.red) * 0x100000001b3ull;
            hash = (hash ^ rgb.green) * 0x100000001b3ull;
            hash = (hash ^ rgb.blue) * 0x100000001b3ull;
          }
        }
      }
    }
    printf("%016llx\n", static_cast<unsigned long long>(hash));
    return 0;
  }
  fprintf(stderr, "usage: driver grid|floats <out.bin> | digest <step>\n");
  return 2;
}
