// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// Prints what the real PDFium says about the text of a PDF file, for
// examples/corpus.rs, which starts it and compares.
//
//   reftext <max pages> <file.pdf>
//
// Build it with
//
//   clang++ -std=c++17 -O1 -I<headers of PDFium> reftext.cpp -L<library> \
//       -lpdfium -Wl,-rpath,<library> -o reftext
//
// With NOFONTS in the environment PDFium does not use the fonts of the
// computer, only those that are built in.
//
// The output is a list of records of 32 bit words, little-endian; a float is
// its bits and a string its length and then its UTF-16 units, one per word.
#include <unistd.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>

#include "fpdf_text.h"
#include "fpdfview.h"

using Str = std::vector<unsigned short>;

static void u(unsigned v) { fwrite(&v, 4, 1, stdout); }
static void f(double d) {
  float v = static_cast<float>(d);
  unsigned bits;
  memcpy(&bits, &v, 4);
  u(bits);
}
static void str(const Str& s) {
  u(s.size());
  for (unsigned c : s) u(c);
}
static void tag(const char* t) {
  unsigned v;
  memcpy(&v, t, 4);
  u(v);
}

static unsigned long long state;
static unsigned rnd(unsigned n) {
  state = state * 6364136223846793005ull + 1442695040888963407ull;
  return n ? static_cast<unsigned>(state >> 33) % n : 0;
}

static Str text_of(FPDF_TEXTPAGE text, int start, int count) {
  if (count <= 0) return {};
  Str w(count + 1);
  int got = FPDFText_GetText(text, start, count, w.data());
  w.resize(got > 0 ? got - 1 : 0);
  return w;
}

static void search(FPDF_TEXTPAGE text, Str what, unsigned flags, int start) {
  tag("find");
  str(what);
  u(flags);
  u(start);
  what.push_back(0);
  FPDF_SCHHANDLE find = FPDFText_FindStart(text, what.data(), flags, start);
  std::vector<unsigned> next, prev;
  for (int i = 0; i < 40 && FPDFText_FindNext(find); ++i) {
    next.push_back(FPDFText_GetSchResultIndex(find));
    next.push_back(FPDFText_GetSchCount(find));
  }
  for (int i = 0; i < 6 && FPDFText_FindPrev(find); ++i) {
    prev.push_back(FPDFText_GetSchResultIndex(find));
    prev.push_back(FPDFText_GetSchCount(find));
  }
  FPDFText_FindClose(find);
  for (const auto* list : {&next, &prev}) {
    u(list->size());
    for (unsigned v : *list) u(v);
  }
}

static bool is_space(unsigned c) { return c == ' ' || c == '\r' || c == '\n'; }

static void searches(FPDF_TEXTPAGE text, const Str& all) {
  // Words of the text, with the space after them and the next word.
  for (int i = 0; i < 10 && !all.empty(); ++i) {
    size_t at = rnd(all.size());
    while (at < all.size() && !is_space(all[at])) ++at;
    while (at < all.size() && is_space(all[at])) ++at;
    if (at == all.size()) at = 0;
    size_t end = at;
    while (end < all.size() && !is_space(all[end])) ++end;
    if (end == at || end - at > 60) continue;
    Str word(all.begin() + at, all.begin() + end);
    search(text, word, 0, 0);
    search(text, word, FPDF_MATCHCASE | FPDF_MATCHWHOLEWORD, rnd(all.size()));
    search(text, word, FPDF_CONSECUTIVE, -1);
    Str part(word.begin() + rnd(word.size()), word.end());
    search(text, part, FPDF_CONSECUTIVE, 0);
    search(text, part, FPDF_MATCHWHOLEWORD, 0);
    Str upper = word;
    for (auto& c : upper) if (c >= 'a' && c <= 'z') c -= 32;
    search(text, upper, 0, 0);
    search(text, upper, FPDF_MATCHCASE, 0);
    Str phrase = word;
    phrase.push_back(' ');
    search(text, phrase, 0, 0);
    size_t next = end;
    while (next < all.size() && is_space(all[next])) ++next;
    size_t next_end = next;
    while (next_end < all.size() && !is_space(all[next_end])) ++next_end;
    phrase.insert(phrase.end(), all.begin() + next, all.begin() + next_end);
    search(text, phrase, 0, 0);
    search(text, phrase, FPDF_MATCHWHOLEWORD, 0);
    // With a space before it PDFium can search for a whole word forever.
    phrase.insert(phrase.begin(), ' ');
    search(text, phrase, FPDF_MATCHCASE, 0);
  }
}

int main(int argc, char** argv) {
  if (argc != 3) return 2;
  // PDFium does not end on every file.
  alarm(60);
  FPDF_LIBRARY_CONFIG config = {};
  config.version = 2;
  const char* no_fonts[] = {nullptr};
  if (getenv("NOFONTS")) config.m_pUserFontPaths = no_fonts;
  FPDF_InitLibraryWithConfig(&config);
  FPDF_DOCUMENT doc = FPDF_LoadDocument(argv[2], nullptr);
  if (!doc) { tag("none"); return 0; }
  int pages = FPDF_GetPageCount(doc), max_pages = atoi(argv[1]);
  for (int p = 0; p < pages && p < max_pages; ++p) {
    tag("page");
    FPDF_PAGE page = FPDF_LoadPage(doc, p);
    FPDF_TEXTPAGE text = page ? FPDFText_LoadPage(page) : nullptr;
    if (!text) { u(0xffffffff); continue; }
    int chars = FPDFText_CountChars(text);
    u(chars);
    Str all = text_of(text, 0, chars);
    str(all);
    for (int c = 0; c < chars; ++c) {
      double l = 0, r = 0, b = 0, t = 0, x = 0, y = 0;
      FS_RECTF loose{0, 0, 0, 0};
      FS_MATRIX m{0, 0, 0, 0, 0, 0};
      unsigned red = 0, green = 0, blue = 0, alpha = 0;
      FPDFText_GetCharBox(text, c, &l, &r, &b, &t);
      FPDFText_GetLooseCharBox(text, c, &loose);
      FPDFText_GetCharOrigin(text, c, &x, &y);
      FPDFText_GetMatrix(text, c, &m);
      FPDFText_GetFillColor(text, c, &red, &green, &blue, &alpha);
      u(FPDFText_GetUnicode(text, c));
      u(FPDFText_IsGenerated(text, c) | FPDFText_IsHyphen(text, c) << 1 |
        FPDFText_HasUnicodeMapError(text, c) << 2 |
        (FPDFText_GetTextObject(text, c) ? 8 : 0));
      f(l); f(b); f(r); f(t);
      f(loose.left); f(loose.bottom); f(loose.right); f(loose.top);
      f(x); f(y);
      f(m.a); f(m.b); f(m.c); f(m.d); f(m.e); f(m.f);
      f(FPDFText_GetFontSize(text, c));
      f(FPDFText_GetCharAngle(text, c));
      u(FPDFText_GetFontWeight(text, c));
      u(red | green << 8 | blue << 16 | alpha << 24);
    }
    state = chars + 1000003ull * p;
    for (int i = 0; i < 12; ++i) {
      int start = i ? rnd(chars + 2) : 0, count = i ? rnd(i < 6 ? 30 : chars + 5) : chars;
      int rects = FPDFText_CountRects(text, start, count);
      tag("rect");
      u(start); u(count); u(rects);
      for (int k = 0; k < rects; ++k) {
        double l = 0, t = 0, r = 0, b = 0;
        FPDFText_GetRect(text, k, &l, &t, &r, &b);
        f(l); f(b); f(r); f(t);
      }
      tag("text");
      u(start); u(count);
      int available = chars - start;
      str(start < chars ? text_of(text, start, count < available ? count : available) : Str());
    }
    for (int i = 0; i < 30 && chars; ++i) {
      double l = 0, r = 0, b = 0, t = 0;
      FPDFText_GetCharBox(text, rnd(chars), &l, &r, &b, &t);
      float x = l + (r - l) * (int(rnd(40)) - 10) / 20.0, y = b + (t - b) * (int(rnd(40)) - 10) / 20.0;
      float tolerance = rnd(3) * 6;
      tag("spot");
      f(x); f(y); f(tolerance);
      u(FPDFText_GetCharIndexAtPos(text, x, y, tolerance, tolerance));
      if (i % 5 == 0) {
        float right = x + rnd(300), top = y + rnd(80);
        tag("area");
        f(x); f(top); f(right); f(y);
        int need = FPDFText_GetBoundedText(text, x, top, right, y, nullptr, 0);
        // In UTF-16 it can be twice as long.
        Str w(2 * need + 1);
        int got = FPDFText_GetBoundedText(text, x, top, right, y, w.data(), w.size());
        w.resize(got > 0 && !w[got - 1] ? got - 1 : got);
        str(w);
      }
    }
    searches(text, all);
    FPDF_PAGELINK links = FPDFLink_LoadWebLinks(text);
    tag("webs");
    int count = FPDFLink_CountWebLinks(links);
    u(count);
    for (int i = 0; i < count; ++i) {
      Str w(FPDFLink_GetURL(links, i, nullptr, 0));
      FPDFLink_GetURL(links, i, w.data(), w.size());
      w.pop_back();
      str(w);
      int start = -1, length = -1;
      FPDFLink_GetTextRange(links, i, &start, &length);
      u(start); u(length);
      int rects = FPDFLink_CountRects(links, i);
      u(rects);
      for (int k = 0; k < rects; ++k) {
        double l = 0, t = 0, r = 0, b = 0;
        FPDFLink_GetRect(links, i, k, &l, &t, &r, &b);
        f(l); f(b); f(r); f(t);
      }
    }
    FPDFLink_CloseWebLinks(links);
    FPDFText_ClosePage(text);
    FPDF_ClosePage(page);
  }
  tag("done");
  return 0;
}
