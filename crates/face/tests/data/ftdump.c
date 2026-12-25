// Reference dump of what PDFium asks of FreeType, for comparison with the
// Rust `face` crate. Build:
//   cc -O2 -o ftdump ftdump.c $(pkg-config --cflags --libs freetype2)
// Usage: ftdump <label> <path> <face_index> <verbose 0|1>
#include <ft2build.h>
#include FT_FREETYPE_H
#include FT_FONT_FORMATS_H
#include FT_GLYPH_H
#include FT_MULTIPLE_MASTERS_H
#include FT_OUTLINE_H
#include FT_TRUETYPE_TABLES_H
#include FT_TRUETYPE_TAGS_H
#include FT_TYPE1_TABLES_H
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct { char* p; size_t len, cap; } Buf;
static void bput(Buf* b, const char* s) {
  size_t n = strlen(s);
  if (b->len + n + 1 > b->cap) { b->cap = (b->len + n + 1) * 2; b->p = realloc(b->p, b->cap); }
  memcpy(b->p + b->len, s, n + 1); b->len += n;
}
static void bfmt(Buf* b, const char* fmt, ...) {
  char tmp[256]; va_list ap; va_start(ap, fmt); vsnprintf(tmp, sizeof tmp, fmt, ap); va_end(ap); bput(b, tmp);
}
static uint32_t fnv(const char* s, size_t n) {
  uint32_t h = 2166136261u;
  for (size_t i = 0; i < n; i++) { h ^= (unsigned char)s[i]; h *= 16777619u; }
  return h;
}
static uint32_t fnv_step(uint32_t h, const char* s) {
  for (; *s; s++) { h ^= (unsigned char)*s; h *= 16777619u; }
  return h;
}

static int d_move(const FT_Vector* to, void* u) { bfmt((Buf*)u, " M%ld,%ld", to->x, to->y); return 0; }
static int d_line(const FT_Vector* to, void* u) { bfmt((Buf*)u, " L%ld,%ld", to->x, to->y); return 0; }
static int d_conic(const FT_Vector* c, const FT_Vector* to, void* u) { bfmt((Buf*)u, " Q%ld,%ld %ld,%ld", c->x, c->y, to->x, to->y); return 0; }
static int d_cubic(const FT_Vector* c1, const FT_Vector* c2, const FT_Vector* to, void* u) {
  bfmt((Buf*)u, " C%ld,%ld %ld,%ld %ld,%ld", c1->x, c1->y, c2->x, c2->y, to->x, to->y); return 0; }

static void outline_text(FT_Outline* o, Buf* b) {
  bfmt(b, "nc=%d np=%d |", (int)o->n_contours, (int)o->n_points);
  for (int i = 0; i < o->n_contours; i++) bfmt(b, i ? " %d" : "%d", (int)o->contours[i]);
  bput(b, "|");
  for (int i = 0; i < o->n_points; i++) {
    int t = FT_CURVE_TAG(o->tags[i]);
    char c = t == FT_CURVE_TAG_ON ? 'o' : t == FT_CURVE_TAG_CONIC ? 'q' : 'c';
    bfmt(b, i ? " %c%ld,%ld" : "%c%ld,%ld", c, o->points[i].x, o->points[i].y);
  }
}
static void decompose_text(FT_Outline* o, Buf* b) {
  FT_Outline_Funcs f = { d_move, d_line, d_conic, d_cubic, 0, 0 };
  bput(b, "|");
  if (FT_Outline_Decompose(o, &f, b)) bput(b, " !err");
}

// Text of a glyph loaded unscaled: metrics and outline. `dec` gets the decomposition.
static void glyph_text(FT_Face face, FT_UInt gid, Buf* b, Buf* dec) {
  if (FT_Load_Glyph(face, gid, FT_LOAD_NO_SCALE | FT_LOAD_NO_HINTING | FT_LOAD_IGNORE_GLOBAL_ADVANCE_WIDTH)) { bput(b, "err"); return; }
  FT_GlyphSlot g = face->glyph;
  bfmt(b, "adv=%ld bx=%ld by=%ld w=%ld h=%ld ", g->metrics.horiAdvance, g->metrics.horiBearingX, g->metrics.horiBearingY, g->metrics.width, g->metrics.height);
  if (g->format != FT_GLYPH_FORMAT_OUTLINE) { bput(b, "nooutline"); return; }
  outline_text(&g->outline, b);
  decompose_text(&g->outline, dec);
}

static int g_verbose;

// Dumps a glyph section: per-glyph hash lines (sampled when not verbose), an
// overall hash, and detail lines when verbose and `detail_mod` divides gid.
static void glyph_section(FT_Face face, const char* tag, int detail_mod) {
  long n = face->num_glyphs;
  long stride = 1;
  if (!g_verbose && n > 1200) stride = (n + 1199) / 1200;
  uint32_t all = 2166136261u, allm = 2166136261u; long errs = 0;
  Buf b = {0}, d = {0};
  for (long gid = 0; gid < n; gid++) {
    b.len = 0; d.len = 0; if (b.p) b.p[0] = 0; if (d.p) d.p[0] = 0;
    glyph_text(face, (FT_UInt)gid, &b, &d);
    if (!strcmp(b.p, "err")) errs++;
    uint32_t h = fnv(b.p, b.len);
    if (d.p) h = fnv_step(h, d.p);
    char hs[16]; snprintf(hs, sizeof hs, "%08x", h);
    all = fnv_step(all, hs);
    // metrics-only hash: the text up to " nc="
    const char* cut = strstr(b.p, " nc=");
    uint32_t hm = fnv(b.p, cut ? (size_t)(cut - b.p) : b.len);
    snprintf(hs, sizeof hs, "%08x", hm);
    allm = fnv_step(allm, hs);
    if (gid % stride == 0) printf("%s %ld %08x %08x\n", tag, gid, hm, h);
    if (g_verbose && detail_mod > 0 && gid % detail_mod == 0) printf("%sd %ld %s\n", tag, gid, b.p);
  }
  printf("%s_all count=%ld errs=%ld metrics=%08x full=%08x\n", tag, n, errs, allm, all);
  free(b.p); free(d.p);
}

static void tag4(char* out, unsigned long t) {
  if (!t) { strcpy(out, "none"); return; }
  for (int i = 0; i < 4; i++) { unsigned char c = (t >> (24 - 8 * i)) & 0xff; out[i] = (c >= 33 && c < 127) ? c : '?'; }
  out[4] = 0;
}

static void styled_section(FT_Face face, int skew, int level, int vertical, int tricky_hint) {
  long n = face->num_glyphs;
  long stride = 1;
  if (!g_verbose && n > 300) stride = (n + 299) / 300;
  if (g_verbose && n > 2000) stride = (n + 1999) / 2000;
  FT_Set_Pixel_Sizes(face, 0, 64);
  FT_Matrix m = { 65536, 0, 0, 65536 };
  if (skew) { if (vertical) m.yx += m.yy * skew / 100; else m.xy -= m.xx * skew / 100; }
  FT_Set_Transform(face, &m, NULL);
  printf("styled skew=%d level=%d vertical=%d\n", skew, level, vertical);
  uint32_t all = 2166136261u; Buf b = {0}; long cnt = 0;
  for (long gid = 0; gid < n; gid += stride) {
    b.len = 0; if (b.p) b.p[0] = 0;
    int flags = FT_LOAD_NO_BITMAP;
    if (!tricky_hint) flags |= FT_LOAD_NO_HINTING;
    if (FT_Load_Glyph(face, (FT_UInt)gid, flags) || face->glyph->format != FT_GLYPH_FORMAT_OUTLINE) bput(&b, "err");
    else {
      if (level > 0) FT_Outline_Embolden(&face->glyph->outline, level);
      outline_text(&face->glyph->outline, &b);
    }
    uint32_t h = fnv(b.p, b.len);
    char hs[16]; snprintf(hs, sizeof hs, "%08x", h); all = fnv_step(all, hs); cnt++;
    printf("s %ld %08x\n", gid, h);
    if (g_verbose && (gid / stride) % 16 == 0) printf("sd %ld %s\n", gid, b.p);
  }
  printf("styled_all count=%ld full=%08x\n", cnt, all);
  FT_Matrix id = { 65536, 0, 0, 65536 };
  FT_Set_Transform(face, &id, NULL);
  free(b.p);
}

int main(int argc, char** argv) {
  if (argc < 5) { fprintf(stderr, "usage\n"); return 2; }
  const char* label = argv[1]; const char* path = argv[2]; long index = atol(argv[3]); g_verbose = atoi(argv[4]);
  FT_Library lib; FT_Init_FreeType(&lib);
  FT_Face face;
  printf("FONT %s index=%ld\n", label, index);
  if (FT_New_Face(lib, path, index, &face)) { printf("open fail\n"); return 0; }
  printf("open ok\n");
  FT_Set_Pixel_Sizes(face, 64, 64);
  printf("faces %ld\n", face->num_faces);
  const char* fmt = FT_Get_Font_Format(face);
  printf("format %s\n", fmt ? fmt : "(null)");
  long ff = face->face_flags, sf = face->style_flags;
  printf("flags scalable=%d sfnt=%d fixed=%d names=%d tricky=%d mm=%d cid=%d bold=%d italic=%d\n",
         !!(ff & FT_FACE_FLAG_SCALABLE), !!(ff & FT_FACE_FLAG_SFNT), !!(ff & FT_FACE_FLAG_FIXED_WIDTH),
         !!(ff & FT_FACE_FLAG_GLYPH_NAMES), !!(ff & FT_FACE_FLAG_TRICKY), !!(ff & FT_FACE_FLAG_MULTIPLE_MASTERS),
         !!(ff & FT_FACE_FLAG_CID_KEYED), !!(sf & FT_STYLE_FLAG_BOLD), !!(sf & FT_STYLE_FLAG_ITALIC));
  printf("family %s\n", face->family_name ? face->family_name : "(null)");
  printf("style %s\n", face->style_name ? face->style_name : "(null)");
  const char* ps = FT_Get_Postscript_Name(face);
  printf("psname %s\n", ps ? ps : "(null)");
  printf("metrics upem=%d asc=%d desc=%d height=%d ul_pos=%d ul_thick=%d\n", face->units_per_EM, face->ascender,
         face->descender, face->height, face->underline_position, face->underline_thickness);
  printf("bbox %ld %ld %ld %ld\n", face->bbox.xMin, face->bbox.yMin, face->bbox.xMax, face->bbox.yMax);
  printf("glyphs %ld\n", face->num_glyphs);
  TT_OS2* os2 = (TT_OS2*)FT_Get_Sfnt_Table(face, FT_SFNT_OS2);
  if (!os2) printf("os2 none\n");
  else {
    printf("os2 version=%u weight=%u fstype=%u fssel=%u panose=", os2->version, os2->usWeightClass, os2->fsType, os2->fsSelection);
    for (int i = 0; i < 10; i++) printf("%02x", os2->panose[i]);
    printf(" ur=%08lx,%08lx,%08lx,%08lx cpr=%08lx,%08lx\n", (unsigned long)os2->ulUnicodeRange1, (unsigned long)os2->ulUnicodeRange2,
           (unsigned long)os2->ulUnicodeRange3, (unsigned long)os2->ulUnicodeRange4, (unsigned long)os2->ulCodePageRange1, (unsigned long)os2->ulCodePageRange2);
  }
  printf("fstype %u\n", FT_Get_FSType_Flags(face));
  static const char* tags[] = { "head", "hhea", "maxp", "OS/2", "name", "cmap", "post", "GSUB", "hmtx", "loca", "glyf", "CFF ", "CFF2", "kern", "zzzz" };
  for (size_t i = 0; i < sizeof tags / sizeof tags[0]; i++) {
    FT_ULong tag = FT_MAKE_TAG(tags[i][0], tags[i][1], tags[i][2], tags[i][3]);
    FT_ULong len = 0;
    if (FT_Load_Sfnt_Table(face, tag, 0, NULL, &len) || !len) { printf("table %s none\n", tags[i]); continue; }
    unsigned char* buf = malloc(len);
    FT_ULong l2 = len;
    if (FT_Load_Sfnt_Table(face, tag, 0, buf, &l2) || l2 != len) printf("table %s readfail\n", tags[i]);
    else printf("table %s %lu %08x\n", tags[i], len, fnv((char*)buf, len));
    free(buf);
  }
  // charmaps
  int cur = -1;
  for (int i = 0; i < face->num_charmaps; i++) if (face->charmaps[i] == face->charmap) cur = i;
  printf("charmaps %d current=%d\n", face->num_charmaps, cur);
  for (int i = 0; i < face->num_charmaps; i++) {
    char t[5]; tag4(t, face->charmaps[i]->encoding);
    printf("charmap %d pid=%d eid=%d enc=%s\n", i, face->charmaps[i]->platform_id, face->charmaps[i]->encoding_id, t);
  }
  FT_CharMap orig = face->charmap;
  static const FT_Encoding encs[] = { FT_ENCODING_UNICODE, FT_ENCODING_MS_SYMBOL, FT_ENCODING_APPLE_ROMAN, FT_ENCODING_ADOBE_STANDARD,
    FT_ENCODING_ADOBE_EXPERT, FT_ENCODING_ADOBE_CUSTOM, FT_ENCODING_ADOBE_LATIN_1, FT_ENCODING_SJIS, FT_ENCODING_PRC, FT_ENCODING_BIG5,
    FT_ENCODING_WANSUNG, FT_ENCODING_JOHAB, FT_ENCODING_OLD_LATIN_2, FT_ENCODING_NONE };
  for (size_t e = 0; e < sizeof encs / sizeof encs[0]; e++) {
    // Each test starts from the state the previous one left, as it would in PDFium.
    int r = FT_Select_Charmap(face, encs[e]);
    int idx = -1;
    for (int i = 0; i < face->num_charmaps; i++) if (face->charmaps[i] == face->charmap) idx = i;
    char t[5]; tag4(t, encs[e]);
    printf("select %s %s now=%d\n", t, r ? "fail" : "ok", idx);
  }
  for (int i = 0; i < face->num_charmaps; i++) {
    if (FT_Set_Charmap(face, face->charmaps[i])) { printf("cmap %d set=fail\n", i); continue; }
    printf("cmap %d set=ok\n", i);
    uint32_t h = 2166136261u; char tmp[32];
    for (unsigned long c = 0; c < 0x30000; c++) { snprintf(tmp, sizeof tmp, "%u,", FT_Get_Char_Index(face, c)); h = fnv_step(h, tmp); }
    printf("lookup %08x\n", h);
    if (g_verbose) for (unsigned long c = 0; c < 0x180; c++) { FT_UInt g = FT_Get_Char_Index(face, c); if (g) printf("l %lu %u\n", c, g); }
    h = 2166136261u; long count = 0; FT_UInt gid;
    FT_ULong code = FT_Get_First_Char(face, &gid);
    printf("first %lu %u\n", code, gid);
    while (gid != 0) {
      snprintf(tmp, sizeof tmp, "%lu:%u,", code, gid); h = fnv_step(h, tmp); count++;
      if (g_verbose && count <= 400) printf("e %lu %u\n", code, gid);
      code = FT_Get_Next_Char(face, code, &gid);
    }
    printf("enum %ld %08x\n", count, h);
  }
  if (orig) FT_Set_Charmap(face, orig);
  // glyph names
  if (FT_HAS_GLYPH_NAMES(face)) {
    uint32_t h = 2166136261u; char name[256];
    long stride = (!g_verbose && face->num_glyphs > 300) ? (face->num_glyphs + 299) / 300 : 1;
    for (long g = 0; g < face->num_glyphs; g++) {
      name[0] = 0;
      int err = FT_Get_Glyph_Name(face, (FT_UInt)g, name, sizeof name);
      if (err) strcpy(name, "<err>");
      h = fnv_step(h, name); h = fnv_step(h, "\n");
      if (g_verbose) printf("n %ld %s\n", g, name);
      if (g % stride == 0 && !err && name[0]) printf("ni %s %u\n", name, FT_Get_Name_Index(face, name));
    }
    printf("names %ld %08x\n", face->num_glyphs, h);
  } else printf("names none\n");
  static const char* probe[] = { ".notdef", "space", "A", "a", "Aacute", "uni0041", "nonexistent.glyph", "a1", "alpha", "" };
  for (size_t i = 0; i < sizeof probe / sizeof probe[0]; i++) printf("nprobe [%s] %u\n", probe[i], FT_Get_Name_Index(face, (char*)probe[i]));
  // glyphs
  glyph_section(face, "g", 1);
  // multiple masters (Type 1 only)
  FT_MM_Var* mm = NULL;
  if (!(ff & FT_FACE_FLAG_SFNT) && !FT_Get_MM_Var(face, &mm) && mm) {
    printf("mm axes=%u designs=%u\n", mm->num_axis, mm->num_designs);
    for (unsigned i = 0; i < mm->num_axis; i++)
      printf("axis %u %s min=%ld def=%ld max=%ld\n", i, mm->axis[i].name ? mm->axis[i].name : "(null)", mm->axis[i].minimum, mm->axis[i].def, mm->axis[i].maximum);
    static const long sets[][2] = { {50, 50}, {1450, 1450}, {400, 500}, {700, 600}, {900, 300}, {250, 1000}, {0, 0}, {2000, 3000}, {400, 0}, {123, 777} };
    for (size_t s = 0; s < sizeof sets / sizeof sets[0]; s++) {
      FT_Long coords[2] = { sets[s][0], sets[s][1] };
      int r = FT_Set_MM_Design_Coordinates(face, 2, coords);
      printf("mmset %ld %ld %s\n", coords[0], coords[1], r ? "fail" : "ok");
      glyph_section(face, "m", 16);
    }
    // PDFium's CFX_Face::AdjustVariationParams, as it is in cfx_face.cpp.
    static const int adj[][3] = { {36, 0, 0}, {36, 0, 400}, {36, 500, 400}, {36, 722, 700}, {68, 300, 900}, {68, 1200, 300}, {3, 250, 0}, {90, 2000, 500}, {1, 10, 100}, {50, 600, 1900} };
    for (size_t a = 0; a < sizeof adj / sizeof adj[0]; a++) {
      FT_UInt gid = (FT_UInt)adj[a][0]; int dest_width = adj[a][1]; int weight = adj[a][2];
      FT_Pos coords[2];
      if (weight == 0) coords[0] = mm->axis[0].def / 65536; else coords[0] = weight;
      int early = 0;
      if (dest_width == 0) coords[1] = mm->axis[1].def / 65536;
      else {
        FT_Long min_param = mm->axis[1].minimum / 65536, max_param = mm->axis[1].maximum / 65536;
        coords[1] = min_param;
        FT_Set_MM_Design_Coordinates(face, 2, coords);
        FT_Load_Glyph(face, gid, FT_LOAD_NO_SCALE | FT_LOAD_IGNORE_GLOBAL_ADVANCE_WIDTH);
        FT_Pos min_width = face->glyph->metrics.horiAdvance * 1000 / face->units_per_EM;
        coords[1] = max_param;
        FT_Set_MM_Design_Coordinates(face, 2, coords);
        FT_Load_Glyph(face, gid, FT_LOAD_NO_SCALE | FT_LOAD_IGNORE_GLOBAL_ADVANCE_WIDTH);
        FT_Pos max_width = face->glyph->metrics.horiAdvance * 1000 / face->units_per_EM;
        if (max_width == min_width) early = 1;
        else coords[1] = min_param + (max_param - min_param) * (dest_width - min_width) / (max_width - min_width);
      }
      if (!early) FT_Set_MM_Design_Coordinates(face, 2, coords);
      Buf b = {0}, d = {0};
      glyph_text(face, gid, &b, &d);
      printf("adjust gid=%u dest_width=%d weight=%d early=%d coords=%ld,%ld %s\n", gid, dest_width, weight, early, coords[0], coords[1], b.p);
      free(b.p); free(d.p);
    }
    // back to the font's own weight vector
    FT_Done_Face(face);
    if (FT_New_Face(lib, path, index, &face)) return 0;
    FT_Set_Pixel_Sizes(face, 64, 64);
  } else printf("mm none\n");
  // what CFX_Face::LoadGlyphPath does before it walks the outline
  styled_section(face, 0, 0, 0, 0);
  styled_section(face, 0, 70, 0, 0);
  styled_section(face, -21, 106, 0, 0);
  styled_section(face, -58, 14, 1, 0);
  styled_section(face, 0, 7, 0, 0);
  FT_Done_Face(face);
  FT_Done_FreeType(lib);
  return 0;
}
