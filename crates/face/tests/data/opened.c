/* Copyright 2019 The PDFium Authors
 * Use of this source code is governed by a BSD-style license that can be
 * found in the LICENSE file.
 *
 * Which damaged copies of a font FreeType opens. For make_reference.sh:
 *
 *   opened <font file> <number of copies>
 *
 * prints one bit for every copy, set if FreeType opens it, as hexadecimal
 * digits (the first copy is the highest bit of the first digit), and a
 * checksum of what the open ones say about themselves and their first
 * glyphs. tests/opened.rs damages the fonts in the same way.
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <ft2build.h>
#include FT_FREETYPE_H

static uint64_t state;

static uint64_t next(void) {
  state ^= state >> 12;
  state ^= state << 25;
  state ^= state >> 27;
  return state * 0x2545F4914F6CDD1Dull;
}
static size_t below(size_t n) { return n ? (size_t)(next() % n) : 0; }

static uint32_t hash;

static void add(long value) {
  uint32_t v = (uint32_t)value;
  for (int i = 0; i < 4; i++) {
    hash = (hash ^ (v >> (8 * i) & 0xFF)) * 16777619u;
  }
}

/* The cipher of the encrypted part of a Type 1 font. */
static void cipher(unsigned char* p, size_t n, int decrypt) {
  uint16_t r = 55665;
  for (size_t i = 0; i < n; i++) {
    unsigned char in = p[i];
    p[i] = in ^ (r >> 8);
    r = (uint16_t)(((decrypt ? in : p[i]) + r) * 52845 + 22719);
  }
}

int main(int argc, char** argv) {
  if (argc != 3) {
    return 2;
  }
  FILE* f = fopen(argv[1], "rb");
  FT_Library lib;
  if (!f || FT_Init_FreeType(&lib)) {
    return 1;
  }
  fseek(f, 0, SEEK_END);
  size_t size = (size_t)ftell(f);
  rewind(f);
  unsigned char* font = malloc(size);
  unsigned char* copy = malloc(size);
  if (!font || !copy || fread(font, 1, size, f) != size) {
    return 1;
  }
  int copies = atoi(argv[2]);
  int is_sfnt = font[0] == 0 || font[0] == 'O';
  int is_pfb = font[0] == 0x80;
  /* The encrypted segment of a PFB file. */
  size_t secret = 0, secret_size = 0;
  if (is_pfb) {
    secret = 6 + (font[2] | (size_t)font[3] << 8 | (size_t)font[4] << 16);
    secret_size = font[secret + 2] | (size_t)font[secret + 3] << 8 |
                  (size_t)font[secret + 4] << 16;
    secret += 6;
  }

  state = 0x9E3779B97F4A7C15ull;
  hash = 2166136261u;
  int digit = 0;
  for (int n = 0; n < copies; n++) {
    memcpy(copy, font, size);
    size_t length = size;
    size_t kind = below(4);
    if (kind == 0) {
      length = below(size);
    } else if (kind == 1 && is_sfnt) {
      /* Tables that are not there: another tag. */
      size_t count = 1 + below(3);
      for (size_t i = 0; i < count; i++) {
        copy[12 + 16 * below(font[5])] = '-';
      }
    } else {
      int is_secret = is_pfb && kind == 2;
      if (is_secret) {
        cipher(copy + secret, secret_size, 1);
      }
      size_t first = is_secret ? secret : 0;
      size_t windows[4] = {20, 300, 3000, is_secret ? secret_size : size};
      size_t window = windows[below(4)];
      size_t count = 1 + below(2);
      for (size_t i = 0; i < count; i++) {
        size_t at = first + below(window < size - first ? window : size - first);
        static const unsigned char likely[] = {0, 1, 128, 255, ' ', '/', '[', '(', '<', '0'};
        size_t value = below(20);
        copy[at] = value < 10 ? likely[value] : (unsigned char)below(256);
      }
      if (is_secret) {
        cipher(copy + secret, secret_size, 0);
      }
    }

    FT_Face face;
    int opened = !FT_New_Memory_Face(lib, copy, (FT_Long)length, 0, &face);
    if (opened) {
      add(face->num_glyphs);
      add(FT_IS_SCALABLE(face) != 0);
      add(face->num_charmaps);
      add(face->units_per_EM);
      add(face->ascender);
      add(face->descender);
      for (FT_Long g = 0; g < face->num_glyphs && g < 20; g++) {
        if (FT_Load_Glyph(face, (FT_UInt)g, FT_LOAD_NO_SCALE)) {
          add(-1);
          continue;
        }
        add(face->glyph->metrics.horiAdvance);
        FT_Outline* outline = &face->glyph->outline;
        add(outline->n_points);
        for (int i = 0; i < outline->n_points; i++) {
          add(outline->points[i].x);
          add(outline->points[i].y);
        }
      }
      FT_Done_Face(face);
    }
    digit = digit << 1 | opened;
    if (n % 4 == 3) {
      printf("%x", (unsigned)digit);
      digit = 0;
    }
  }
  printf("\t%08x\n", (unsigned)hash);
  return 0;
}
