// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Draws all glyphs of a font with FreeType the way CFX_Face::RenderGlyph()
// does, as a reference for tests/glyph_bitmap_reference.rs.
// make_glyph_bitmaps.sh builds and runs this.
//
// Usage: glyph_bitmaps <font> <configurations> <output> <hinted 0|1>
//
// The configurations are lines of "xx xy yx yy level": the matrix that
// ComputeFTMatrix() returns and the emboldening level. The output has, for
// each configuration, mode (0 gray, 1 mono, 2 LCD) and glyph: left, top,
// width and rows as 32-bit numbers, then the rows without padding. Width and
// rows are 0 where there is no bitmap.
//
// FreeType is mostly built without its LCD filter, so for LCD the outline is
// drawn at three times the width and the filter is what PDFium's own source
// has for it.
#include <ft2build.h>
#include FT_FREETYPE_H
#include FT_OUTLINE_H
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void put(FILE* f, int left, int top, int width, int rows) {
  int32_t header[4] = {left, top, width, rows};
  fwrite(header, 4, 4, f);
}

static int render_lcd(FT_Library lib, FT_Outline* outline, FILE* f) {
  if (outline->n_points == 0) return 1;
  FT_BBox box;
  FT_Outline_Get_CBox(outline, &box);
  long x_min = (box.xMin - 43) >> 6, x_max = (box.xMax + 43 + 63) >> 6;
  long y_min = box.yMin >> 6, y_max = (box.yMax + 63) >> 6;
  int width = (int)(x_max - x_min) * 3, rows = (int)(y_max - y_min);
  if (width <= 0 || rows <= 0 || width > 2048 || rows > 2048) return 1;
  FT_Outline_Translate(outline, -x_min * 64, -y_min * 64);
  for (int i = 0; i < outline->n_points; i++) outline->points[i].x *= 3;
  unsigned char* raw = calloc(rows, width);
  unsigned char* out = calloc(rows, width);
  FT_Bitmap bitmap = {0};
  bitmap.rows = rows;
  bitmap.width = width;
  bitmap.pitch = width;
  bitmap.buffer = raw;
  bitmap.num_grays = 256;
  bitmap.pixel_mode = FT_PIXEL_MODE_GRAY;
  int error = FT_Outline_Get_Bitmap(lib, outline, &bitmap);
  if (!error) {
    static const int kWeights[5] = {8, 77, 86, 77, 8};
    for (int y = 0; y < rows; y++) {
      for (int x = 0; x < width; x++) {
        int coverage = raw[y * width + x];
        for (int i = 0; coverage && i < 5; i++) {
          int to = x + i - 2;
          if (to < 0 || to >= width) continue;
          int value = out[y * width + to] + ((coverage * kWeights[i] + 85) >> 8);
          out[y * width + to] = value > 255 ? 255 : value;
        }
      }
    }
    put(f, (int)x_min, (int)y_max, width, rows);
    fwrite(out, width, rows, f);
  }
  free(raw);
  free(out);
  return error;
}

static int has_scan_type(const FT_Outline* outline) {
  for (int n = 0, start = 0; n < outline->n_contours; n++) {
    if (outline->tags[start] & FT_CURVE_TAG_HAS_SCANMODE) return 1;
    start = outline->contours[n] + 1;
  }
  return 0;
}

int main(int argc, char** argv) {
  if (argc != 5) return 2;
  FT_Library lib;
  FT_Face face;
  if (FT_Init_FreeType(&lib) || FT_New_Face(lib, argv[1], 0, &face)) return 1;
  FILE* configs = fopen(argv[2], "r");
  FILE* out = fopen(argv[3], "wb");
  if (!configs || !out) return 1;
  FT_Set_Pixel_Sizes(face, 64, 64);
  FT_Matrix m;
  long level;
  // PDFium's FreeType has no auto-hinter.
  int flags = FT_LOAD_NO_BITMAP | FT_LOAD_NO_AUTOHINT | FT_LOAD_PEDANTIC;
  if (!atoi(argv[4])) flags |= FT_LOAD_NO_HINTING;
  while (fscanf(configs, "%ld %ld %ld %ld %ld", &m.xx, &m.xy, &m.yx, &m.yy, &level) == 5) {
    FT_Set_Transform(face, &m, 0);
    for (int mode = 0; mode < 3; mode++) {
      for (FT_Long gid = 0; gid < face->num_glyphs; gid++) {
        FT_GlyphSlot glyph = face->glyph;
        int failed = FT_Load_Glyph(face, gid, flags);
        if (!failed && mode == 1 && !has_scan_type(&glyph->outline)) {
          // FreeType takes the drop-out control of a glyph without
          // instructions from the glyph before it, the port does not. After a
          // change of the size it is that of the font.
          FT_Set_Pixel_Sizes(face, 1, 1);
          FT_Set_Pixel_Sizes(face, 64, 64);
          failed = FT_Load_Glyph(face, gid, flags);
        }
        if (failed) failed = FT_Load_Glyph(face, gid, FT_LOAD_NO_BITMAP | FT_LOAD_NO_HINTING);
        if (!failed && level > 0) FT_Outline_Embolden(&glyph->outline, level);
        if (!failed && mode == 2) {
          failed = render_lcd(lib, &glyph->outline, out);
        } else if (!failed) {
          failed = FT_Render_Glyph(glyph, mode == 1 ? FT_RENDER_MODE_MONO : FT_RENDER_MODE_NORMAL);
          FT_Bitmap* b = &glyph->bitmap;
          if (!failed && (!b->width || !b->rows || b->width > 2048 || b->rows > 2048)) failed = 1;
          if (!failed) {
            put(out, glyph->bitmap_left, glyph->bitmap_top, b->width, b->rows);
            size_t bytes = mode == 1 ? (b->width + 7) / 8 : b->width;
            for (unsigned y = 0; y < b->rows; y++) fwrite(b->buffer + (long)y * b->pitch, 1, bytes, out);
          }
        }
        if (failed) put(out, 0, 0, 0, 0);
      }
    }
  }
  fclose(out);
  return 0;
}
