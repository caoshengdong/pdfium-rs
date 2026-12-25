// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Loads the glyphs of a TrueType font with FreeType the way
// CFX_Face::RenderGlyph() does, with the font's own instructions, as a
// reference for tests/hinting.rs. make_reference.sh builds and runs this.
//
// Usage: hinted <font> <face index>
//
// Prints for each size and matrix: width, height, xx, xy, yx, yy, whether the
// instructions are taken pedantically, how many glyphs were loaded, how many
// of them were not, and FNV-1a of the outlines and metrics, and of what the
// outlines say about drop-out control and overlaps.
#include <ft2build.h>
#include FT_FREETYPE_H
#include FT_MODULE_H
#include FT_OUTLINE_H
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static uint32_t hash;

static void add(long value) {
  for (int i = 0; i < 4; i++) {
    hash ^= ((uint32_t)value >> (8 * i)) & 255;
    hash *= 16777619u;
  }
}

static int has_scan_type(FT_Outline* outline) {
  for (int n = 0, start = 0; n < outline->n_contours; n++) {
    if (outline->tags[start] & FT_CURVE_TAG_HAS_SCANMODE) return 1;
    start = outline->contours[n] + 1;
  }
  return 0;
}

int main(int argc, char** argv) {
  static const long kConfigs[][7] = {
      {64, 64, 65536, 0, 0, 65536, 1},
      {64, 64, 12288, 0, 0, 12288, 1},
      {64, 64, 20000, -7000, 9000, 18000, 1},
      {64, 64, 65536, 0, 0, 65536, 0},
      {6, 6, 65536, 0, 0, 65536, 1},
      {9, 9, 65536, 0, 0, 65536, 1},
      {12, 12, 65536, 0, 0, 65536, 1},
      {17, 17, 65536, 0, 0, 65536, 1},
      {24, 24, 65536, 0, 0, 65536, 0},
      {40, 24, 65536, 0, 0, 65536, 1},
      {24, 40, 65536, 0, 0, 65536, 0},
      {60, 60, 65536, 0, 0, 65536, 1},
  };
  if (argc != 3) return 2;
  FT_Library lib;
  FT_Face face;
  FT_UInt version = 40;
  if (FT_Init_FreeType(&lib) ||
      FT_Property_Set(lib, "truetype", "interpreter-version", &version) ||
      FT_New_Face(lib, argv[1], atol(argv[2]), &face)) {
    return 1;
  }
  long stride = (face->num_glyphs + 999) / 1000;
  for (size_t i = 0; i < sizeof kConfigs / sizeof kConfigs[0]; i++) {
    const long* c = kConfigs[i];
    FT_Matrix matrix = {c[2], c[3], c[4], c[5]};
    FT_Set_Pixel_Sizes(face, c[0], c[1]);
    FT_Set_Transform(face, &matrix, 0);
    long loaded = 0, errors = 0;
    hash = 2166136261u;
    for (long gid = 0; gid < face->num_glyphs; gid += stride) {
      loaded++;
      // PDFium's FreeType has no auto-hinter.
      int flags = FT_LOAD_NO_BITMAP | FT_LOAD_NO_AUTOHINT | (c[6] ? FT_LOAD_PEDANTIC : 0);
      if (FT_Load_Glyph(face, gid, flags)) {
        errors++;
        add(-1);
        continue;
      }
      if (!has_scan_type(&face->glyph->outline)) {
        // FreeType takes the drop-out control of a glyph without instructions
        // from the glyph it loaded before it. The port does not: here the
        // size is set again, which makes it the one of the font.
        FT_Set_Pixel_Sizes(face, 1, 1);
        FT_Set_Pixel_Sizes(face, c[0], c[1]);
        if (FT_Load_Glyph(face, gid, flags)) return 1;
      }
      FT_Glyph_Metrics* m = &face->glyph->metrics;
      add(m->horiAdvance);
      add(m->horiBearingX);
      add(m->horiBearingY);
      add(m->width);
      add(m->height);
      FT_Outline* outline = &face->glyph->outline;
      add(!!(outline->flags & FT_OUTLINE_OVERLAP));
      for (int p = 0; p < outline->n_points; p++) {
        add(outline->points[p].x);
        add(outline->points[p].y);
        add(FT_CURVE_TAG(outline->tags[p]) == FT_CURVE_TAG_ON);
      }
      // As the monochrome rasterizer finds the mode of each contour.
      int scan_type = outline->flags & FT_OUTLINE_IGNORE_DROPOUTS ? 2
                      : (outline->flags & FT_OUTLINE_SMART_DROPOUTS ? 4 : 0) |
                            (outline->flags & FT_OUTLINE_INCLUDE_STUBS ? 0 : 1);
      for (int n = 0, start = 0; n < outline->n_contours; n++) {
        unsigned char tag = start < outline->n_points ? outline->tags[start] : 0;
        if (tag & FT_CURVE_TAG_HAS_SCANMODE) scan_type = tag >> 5;
        // Those that are none of FreeType's.
        add(scan_type == 0 || scan_type == 1 || scan_type == 4 || scan_type == 5 ? scan_type : 2);
        add(outline->contours[n]);
        start = outline->contours[n] + 1;
      }
    }
    for (int k = 0; k < 7; k++) printf("%ld ", c[k]);
    printf("%ld %ld %08x\n", loaded, errors, hash);
  }
  return 0;
}
