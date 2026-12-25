// Reference driver for the Rust port of PDFium's third_party/agg23.
//
// It is built from the original C++ of PDFium (see build.sh), reads the cases
// of cases.txt, runs each through AGG the way core/fxge/agg/
// cfx_agg_devicedriver.cpp does, and writes what came out to expected.bin.
// crates/agg/tests/reference.rs reads the same cases, runs them through the
// port and asserts the same bytes.
//
// usage: driver cases.txt expected.bin [case-to-trace]

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <memory>
#include <sstream>
#include <string>
#include <vector>

#include "core/fxcrt/numerics/safe_conversions.h"
#include "core/fxcrt/numerics/safe_math.h"

// The driver looks at the cells of the rasterizer, which are private.
#define private public
#include "third_party/agg23/agg_clip_liang_barsky.h"
#include "third_party/agg23/agg_conv_dash.h"
#include "third_party/agg23/agg_conv_stroke.h"
#include "third_party/agg23/agg_curves.h"
#include "third_party/agg23/agg_path_storage.h"
#include "third_party/agg23/agg_pixfmt_gray.h"
#include "third_party/agg23/agg_rasterizer_scanline_aa.h"
#include "third_party/agg23/agg_renderer_scanline.h"
#include "third_party/agg23/agg_scanline_u.h"
#undef private

namespace agg = pdfium::agg;

static bool g_trace = false;

static uint32_t Bits(float f) {
  uint32_t u;
  memcpy(&u, &f, 4);
  return u;
}

struct Hash {
  uint64_t h = 0xcbf29ce484222325ull;
  void Byte(uint8_t b) {
    h ^= b;
    h *= 0x100000001b3ull;
  }
  void U32(uint32_t v) {
    for (int i = 0; i < 4; ++i) Byte(uint8_t(v >> (8 * i)));
  }
};

struct Blob {
  std::vector<uint8_t> d;
  void U8(uint8_t v) { d.push_back(v); }
  void U32(uint32_t v) {
    for (int i = 0; i < 4; ++i) d.push_back(uint8_t(v >> (8 * i)));
  }
  void U64(uint64_t v) {
    for (int i = 0; i < 8; ++i) d.push_back(uint8_t(v >> (8 * i)));
  }
};

// Passes a vertex source on and hashes what goes through.
template <class VS>
struct Tee {
  explicit Tee(VS& s) : src(&s) {}
  void rewind(unsigned id) { src->rewind(id); }
  unsigned vertex(float* x, float* y) {
    unsigned cmd = src->vertex(x, y);
    if (!agg::is_stop(cmd)) {
      ++count;
      hash.U32(cmd);
      hash.U32(Bits(*x));
      hash.U32(Bits(*y));
      if (g_trace)
        fprintf(stderr, "  v %u %08x %08x (%g %g)\n", cmd, Bits(*x), Bits(*y),
                *x, *y);
    }
    return cmd;
  }
  void Record(Blob* blob) {
    blob->U32(count);
    blob->U64(hash.h);
    if (g_trace)
      fprintf(stderr, " vertices %u %016llx\n", count,
              (unsigned long long)hash.h);
  }
  VS* src;
  uint32_t count = 0;
  Hash hash;
};

// RendererScanLineAaOffset of core/fxge/agg/cfx_agg_devicedriver.cpp, which
// also hashes the spans it is given.
template <class BaseRenderer>
class RendererScanLineAaOffset {
 public:
  typedef BaseRenderer base_ren_type;
  typedef typename base_ren_type::color_type color_type;
  RendererScanLineAaOffset(base_ren_type& ren, unsigned left, unsigned top)
      : ren_(&ren), left_(left), top_(top) {}
  void color(const color_type& c) { color_ = c; }
  const color_type& color() const { return color_; }
  void prepare(unsigned) {}
  template <class Scanline>
  void render(const Scanline& sl) {
    int y = sl.y();
    unsigned num_spans = sl.num_spans();
    typename Scanline::const_iterator span = sl.begin();
    while (true) {
      int x = span->x;
      ++span_count;
      hash.U32(uint32_t(y));
      hash.U32(uint32_t(int32_t(span->x)));
      hash.U32(uint32_t(int32_t(span->len)));
      for (int i = 0; i < span->len; ++i) hash.Byte(span->covers[i]);
      if (g_trace) {
        fprintf(stderr, "  s y=%d x=%d len=%d:", y, span->x, span->len);
        for (int i = 0; i < span->len && i < 40; ++i)
          fprintf(stderr, " %u", span->covers[i]);
        fprintf(stderr, "\n");
      }
      if (span->len > 0) {
        ren_->blend_solid_hspan(x - left_, y - top_, (unsigned)span->len,
                                color_, span->covers);
      } else {
        ren_->blend_hline(x - left_, y - top_, (unsigned)(x - span->len - 1),
                          color_, *(span->covers));
      }
      if (--num_spans == 0) {
        break;
      }
      ++span;
    }
  }
  uint32_t span_count = 0;
  Hash hash;

 private:
  base_ren_type* ren_;
  color_type color_;
  unsigned left_;
  unsigned top_;
};

// A base renderer and a span generator for renderer_scanline_aa, which
// PDFium has none of.
struct TestBaseRenderer {
  typedef agg::gray8 color_type;
  explicit TestBaseRenderer(agg::pixfmt_gray8& pf)
      : ren(&pf),
        box(1, 2, int(pf.width()) - 3, int(pf.height()) - 2),
        passes(0) {}
  void first_clip_box() { passes = 0; }
  bool next_clip_box() { return false; }
  int xmin() const { return box.x1; }
  int ymin() const { return box.y1; }
  int xmax() const { return box.x2; }
  int ymax() const { return box.y2; }
  void blend_color_hspan_no_clip(int x,
                                 int y,
                                 unsigned len,
                                 const agg::gray8* colors,
                                 const agg::int8u* covers,
                                 agg::int8u cover) {
    for (unsigned i = 0; i < len; ++i) {
      ren->blend_pixel(x + int(i), y, colors[i], covers ? covers[i] : cover);
    }
  }
  agg::pixfmt_gray8* ren;
  agg::rect box;
  int passes;
};

struct TestSpanGenerator {
  typedef agg::gray8 color_type;
  void prepare(unsigned max_span_len) {
    colors.resize(max_span_len);
    prepared = max_span_len;
  }
  agg::gray8* generate(int x, int y, unsigned len) {
    for (unsigned i = 0; i < len; ++i) {
      colors[i] = agg::gray8(unsigned(x + int(i)) * 7u + unsigned(y) * 13u,
                             255u - (unsigned(x + int(i)) * 3u & 127u));
    }
    return colors.data();
  }
  std::vector<agg::gray8> colors;
  unsigned prepared = 0;
};

static void Fail(const std::string& what) {
  fprintf(stderr, "driver: %s\n", what.c_str());
  exit(2);
}

static float ParseFloat(const std::string& t) {
  if (!t.empty() && t[0] == 'x') {
    uint32_t u = uint32_t(strtoul(t.c_str() + 1, nullptr, 16));
    float f;
    memcpy(&f, &u, 4);
    return f;
  }
  char* end = nullptr;
  float f = strtof(t.c_str(), &end);
  if (*end) Fail("bad float " + t);
  return f;
}

static int ParseInt(const std::string& t) {
  char* end = nullptr;
  long long v = strtoll(t.c_str(), &end, 10);
  if (*end) Fail("bad int " + t);
  return int(v);
}

struct Args {
  std::vector<std::string> t;
  size_t i = 1;
  const std::string& Next() {
    if (i >= t.size()) Fail("missing argument in: " + t[0]);
    return t[i++];
  }
  float F() { return ParseFloat(Next()); }
  int I() { return ParseInt(Next()); }
  bool More() const { return i < t.size(); }
};

struct StrokeParams {
  float width;
  agg::line_join_e join;
  agg::line_cap_e cap;
  float miter;
  agg::inner_join_e inner;
  float inner_limit;
  float scale;
  bool has_matrix;
  CFX_Matrix matrix;
};

static void ReadMatrix(Args& a, bool* has, CFX_Matrix* m) {
  const std::string& first = a.Next();
  if (first == "none") {
    *has = false;
    return;
  }
  *has = true;
  m->a = ParseFloat(first);
  m->b = a.F();
  m->c = a.F();
  m->d = a.F();
  m->e = a.F();
  m->f = a.F();
}

static StrokeParams ReadStroke(Args& a) {
  StrokeParams p;
  p.width = a.F();
  const std::string& j = a.Next();
  if (j == "miter")
    p.join = agg::miter_join;
  else if (j == "revert")
    p.join = agg::miter_join_revert;
  else if (j == "mround")
    p.join = agg::miter_join_round;
  else if (j == "round")
    p.join = agg::round_join;
  else if (j == "bevel")
    p.join = agg::bevel_join;
  else
    Fail("bad join " + j);
  const std::string& c = a.Next();
  if (c == "butt")
    p.cap = agg::butt_cap;
  else if (c == "square")
    p.cap = agg::square_cap;
  else if (c == "round")
    p.cap = agg::round_cap;
  else
    Fail("bad cap " + c);
  p.miter = a.F();
  const std::string& ij = a.Next();
  if (ij == "bevel")
    p.inner = agg::inner_bevel;
  else if (ij == "miter")
    p.inner = agg::inner_miter;
  else if (ij == "jag")
    p.inner = agg::inner_jag;
  else if (ij == "round")
    p.inner = agg::inner_round;
  else
    Fail("bad inner join " + ij);
  p.inner_limit = a.F();
  p.scale = a.F();
  ReadMatrix(a, &p.has_matrix, &p.matrix);
  return p;
}

template <class Stroke>
static void SetStroke(Stroke& s, const StrokeParams& p) {
  s.line_join(p.join);
  s.line_cap(p.cap);
  s.miter_limit(p.miter);
  s.inner_join(p.inner);
  s.inner_miter_limit(p.inner_limit);
  s.approximation_scale(p.scale);
  s.width(p.width);
}

template <class Dash>
static void ReadDash(Args& a, Dash& d) {
  const std::string phase = a.Next();
  float shorten = a.F();
  int n = a.I();
  for (int i = 0; i < n; ++i) d.add_dash(a.F());
  d.shorten(shorten);
  if (phase != "nostart") d.dash_start(ParseFloat(phase));
}

static void RunCase(const std::vector<std::vector<std::string>>& lines,
                    Blob* blob) {
  Args head{lines[0]};  // the name, then the buffer
  unsigned w = unsigned(head.I());
  unsigned h = unsigned(head.I());
  int fill = head.I();
  int flip = head.I();
  std::vector<uint8_t> buf(size_t(w) * h + 1, uint8_t(fill));
  agg::rendering_buffer rbuf(buf.data(), w, h, flip ? -int(w) : int(w));
  agg::pixfmt_gray8 pixf(rbuf);
  agg::renderer_base<agg::pixfmt_gray8> base(pixf);

  auto path = std::make_unique<agg::path_storage>();
  auto ras = std::make_unique<agg::rasterizer_scanline_aa>();

  for (size_t li = 1; li < lines.size(); ++li) {
    Args a{lines[li]};
    const std::string& op = lines[li][0];
    if (g_trace) {
      fprintf(stderr, "%s", op.c_str());
      for (size_t k = 1; k < lines[li].size(); ++k)
        fprintf(stderr, " %s", lines[li][k].c_str());
      fprintf(stderr, "\n");
    }
    if (op == "path") {
      path = std::make_unique<agg::path_storage>();
    } else if (op == "M") {
      float x = a.F(), y = a.F();
      path->move_to(x, y);
    } else if (op == "L") {
      float x = a.F(), y = a.F();
      path->line_to(x, y);
    } else if (op == "C") {
      // As BuildAggPath does for a Bezier segment.
      float x0 = 0, y0 = 0;
      path->last_vertex(&x0, &y0);
      float x1 = a.F(), y1 = a.F(), x2 = a.F(), y2 = a.F(), x3 = a.F(),
            y3 = a.F();
      agg::curve4 curve(x0, y0, x1, y1, x2, y2, x3, y3);
      path->add_path(curve);
    } else if (op == "K") {
      float x1 = a.F(), y1 = a.F(), x2 = a.F(), y2 = a.F(), x3 = a.F(),
            y3 = a.F();
      path->curve4(x1, y1, x2, y2, x3, y3);
    } else if (op == "V") {
      float x = a.F(), y = a.F();
      path->add_vertex(x, y, unsigned(a.I()));
    } else if (op == "Z") {
      path->end_poly();
    } else if (op == "pathhash") {
      Hash hash;
      for (unsigned i = 0; i < path->total_vertices(); ++i) {
        float x, y;
        unsigned cmd = path->vertex(i, &x, &y);
        hash.U32(cmd);
        hash.U32(Bits(x));
        hash.U32(Bits(y));
        if (g_trace)
          fprintf(stderr, "  p %u %08x %08x (%g %g)\n", cmd, Bits(x), Bits(y),
                  x, y);
      }
      float lx = -1, ly = -1, px = -1, py = -1;
      unsigned lc = path->last_vertex(&lx, &ly);
      unsigned pc = path->prev_vertex(&px, &py);
      blob->U32(path->total_vertices());
      blob->U64(hash.h);
      blob->U32(lc);
      blob->U32(Bits(lx));
      blob->U32(Bits(ly));
      blob->U32(pc);
      blob->U32(Bits(px));
      blob->U32(Bits(py));
    } else if (op == "ras") {
      ras = std::make_unique<agg::rasterizer_scanline_aa>();
    } else if (op == "rreset") {
      ras->reset();
    } else if (op == "clip") {
      float x1 = a.F(), y1 = a.F(), x2 = a.F(), y2 = a.F();
      ras->clip_box(x1, y1, x2, y2);
    } else if (op == "rule") {
      ras->filling_rule(a.Next() == "eo" ? agg::fill_even_odd
                                         : agg::fill_non_zero);
    } else if (op == "mv") {
      int x = a.I(), y = a.I();
      ras->move_to(x, y);
    } else if (op == "ln") {
      int x = a.I(), y = a.I();
      ras->line_to(x, y);
    } else if (op == "cl") {
      ras->close_polygon();
    } else if (op == "av") {
      float x = a.F(), y = a.F();
      ras->add_vertex(x, y, unsigned(a.I()));
    } else if (op == "add") {
      Tee<agg::path_storage> tee(*path);
      ras->add_path(tee);
      tee.Record(blob);
    } else if (op == "addt") {
      bool has;
      CFX_Matrix m;
      ReadMatrix(a, &has, &m);
      Tee<agg::path_storage> tee(*path);
      ras->add_path_transformed(tee, has ? &m : nullptr);
      tee.Record(blob);
    } else if (op == "stroke") {
      StrokeParams p = ReadStroke(a);
      agg::conv_stroke<agg::path_storage> stroke(*path);
      SetStroke(stroke, p);
      Tee<agg::conv_stroke<agg::path_storage>> tee(stroke);
      ras->add_path_transformed(tee, p.has_matrix ? &p.matrix : nullptr);
      tee.Record(blob);
    } else if (op == "dstroke") {
      typedef agg::conv_dash<agg::path_storage> DashConverter;
      DashConverter dash(*path);
      ReadDash(a, dash);
      StrokeParams p = ReadStroke(a);
      typedef agg::conv_stroke<DashConverter> DashStroke;
      DashStroke stroke(dash);
      SetStroke(stroke, p);
      Tee<DashStroke> tee(stroke);
      ras->add_path_transformed(tee, p.has_matrix ? &p.matrix : nullptr);
      tee.Record(blob);
    } else if (op == "dashonly") {
      typedef agg::conv_dash<agg::path_storage> DashConverter;
      DashConverter dash(*path);
      ReadDash(a, dash);
      Tee<DashConverter> tee(dash);
      ras->add_path(tee);
      tee.Record(blob);
    } else if (op == "render" || op == "rensl") {
      bool no_smooth = a.Next() == "nosmooth";
      bool rewound = ras->rewind_scanlines();
      blob->U8(rewound ? 1 : 0);
      if (rewound) {
        Hash hash;
        uint32_t n = 0;
        for (int y = ras->min_y(); y <= ras->max_y(); ++y) {
          unsigned num = ras->m_outline.scanline_num_cells(unsigned(y));
          const agg::cell_aa* const* cells =
              ras->m_outline.scanline_cells(unsigned(y));
          for (unsigned k = 0; k < num; ++k) {
            const agg::cell_aa* c = cells[k];
            hash.U32(uint32_t(c->x));
            hash.U32(uint32_t(c->y));
            hash.U32(uint32_t(c->cover));
            hash.U32(uint32_t(c->area));
            ++n;
            if (g_trace && n < 4000)
              fprintf(stderr, "  c %d %d %d %d\n", c->x, c->y, c->cover,
                      c->area);
          }
        }
        blob->U32(ras->m_outline.total_cells());
        blob->U32(n);
        blob->U64(hash.h);
        blob->U32(uint32_t(ras->min_x()));
        blob->U32(uint32_t(ras->min_y()));
        blob->U32(uint32_t(ras->max_x()));
        blob->U32(uint32_t(ras->max_y()));
        if (g_trace)
          fprintf(stderr, " cells %u %u %016llx box %d %d %d %d\n",
                  ras->m_outline.total_cells(), n, (unsigned long long)hash.h,
                  ras->min_x(), ras->min_y(), ras->max_x(), ras->max_y());
      }
      agg::scanline_u8 scanline;
      if (op == "render") {
        unsigned v = unsigned(a.I());
        unsigned alpha = unsigned(a.I());
        int left = a.I();
        int top = a.I();
        RendererScanLineAaOffset<agg::renderer_base<agg::pixfmt_gray8>>
            final_render(base, unsigned(left), unsigned(top));
        final_render.color(agg::gray8(v, alpha));
        agg::render_scanlines(*ras, scanline, final_render, no_smooth);
        blob->U32(final_render.span_count);
        blob->U64(final_render.hash.h);
        if (g_trace)
          fprintf(stderr, " spans %u %016llx\n", final_render.span_count,
                  (unsigned long long)final_render.hash.h);
      } else {
        TestBaseRenderer test_base(pixf);
        TestSpanGenerator gen;
        agg::renderer_scanline_aa<TestBaseRenderer, TestSpanGenerator> ren(
            test_base, gen);
        agg::render_scanlines(*ras, scanline, ren, no_smooth);
        blob->U32(gen.prepared);
      }
    } else if (op == "hit") {
      int x = a.I(), y = a.I();
      bool hit = false;
      bool found = ras->navigate_scanline(y);
      if (found) {
        agg::scanline_hit_test sl(x);
        ras->sweep_scanline(sl, false);
        hit = sl.hit();
      }
      blob->U8(uint8_t((found ? 2 : 0) | (hit ? 1 : 0)));
    } else if (op == "clipi") {
      int x1 = a.I(), y1 = a.I(), x2 = a.I(), y2 = a.I();
      int bx1 = a.I(), by1 = a.I(), bx2 = a.I(), by2 = a.I();
      agg::rect_base<int> box(bx1, by1, bx2, by2);
      int cx[4] = {0, 0, 0, 0}, cy[4] = {0, 0, 0, 0};
      unsigned f1 = agg::clipping_flags(x1, y1, box);
      unsigned f2 = agg::clipping_flags(x2, y2, box);
      unsigned np = agg::clip_liang_barsky(x1, y1, x2, y2, box, cx, cy);
      blob->U32(f1);
      blob->U32(f2);
      blob->U32(np);
      for (unsigned i = 0; i < np; ++i) {
        blob->U32(uint32_t(cx[i]));
        blob->U32(uint32_t(cy[i]));
      }
    } else if (op == "clipf") {
      float x1 = a.F(), y1 = a.F(), x2 = a.F(), y2 = a.F();
      float bx1 = a.F(), by1 = a.F(), bx2 = a.F(), by2 = a.F();
      agg::rect_base<float> box(bx1, by1, bx2, by2);
      float cx[4] = {0, 0, 0, 0}, cy[4] = {0, 0, 0, 0};
      unsigned f1 = agg::clipping_flags(x1, y1, box);
      unsigned f2 = agg::clipping_flags(x2, y2, box);
      unsigned np = agg::clip_liang_barsky(x1, y1, x2, y2, box, cx, cy);
      blob->U32(f1);
      blob->U32(f2);
      blob->U32(np);
      for (unsigned i = 0; i < np; ++i) {
        blob->U32(Bits(cx[i]));
        blob->U32(Bits(cy[i]));
      }
    } else if (op == "curve") {
      float c[8];
      for (int i = 0; i < 8; ++i) c[i] = a.F();
      agg::curve4 curve(c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]);
      Tee<agg::curve4> tee(curve);
      float x = 0, y = 0;
      tee.rewind(0);
      while (!agg::is_stop(tee.vertex(&x, &y))) {
      }
      tee.Record(blob);
      // And the points with their flags, through curve4_div.
      agg::curve4_div div(agg::curve4_points(c[0], c[1], c[2], c[3], c[4],
                                             c[5], c[6], c[7]));
      Hash hash;
      for (unsigned i = 0; i < div.m_points.size(); ++i) {
        hash.U32(Bits(div.m_points[i].x));
        hash.U32(Bits(div.m_points[i].y));
        hash.U32(div.m_points[i].flag);
      }
      blob->U32(div.m_points.size());
      blob->U64(hash.h);
    } else if (op == "arcs") {
      // stroke_calc_arc and stroke_calc_cap on their own, with numbers that
      // need no math library to make. This is where sin, cos, atan2 and acos
      // are used, so the case tells whether those give what they gave when
      // the reference was made.
      int n = a.I();
      uint32_t state = uint32_t(a.I());
      auto next = [&state]() {
        state = state * 1664525u + 1013904223u;
        return float(state >> 8) / 16777216.0f;
      };
      Hash hash;
      uint32_t count = 0;
      agg::pod_deque<agg::point_type, 6> out;
      for (int i = 0; i < n; ++i) {
        float x = next() * 40.0f;
        float y = next() * 40.0f;
        float width = 0.1f + next() * 20.0f;
        float dx1 = (next() * 2.0f - 1.0f) * width;
        float dy1 = (next() * 2.0f - 1.0f) * width;
        float dx2 = (next() * 2.0f - 1.0f) * width;
        float dy2 = (next() * 2.0f - 1.0f) * width;
        float scale = 0.25f + next() * 4.0f;
        out.remove_all();
        agg::stroke_calc_arc(out, x, y, dx1, dy1, dx2, dy2, width, scale);
        for (unsigned k = 0; k < out.size(); ++k) {
          hash.U32(Bits(out[k].x));
          hash.U32(Bits(out[k].y));
          ++count;
        }
        agg::vertex_dist v0(x, y);
        agg::vertex_dist v1(x + dx1, y + dy1);
        float len = agg::calc_distance(v0.x, v0.y, v1.x, v1.y);
        agg::stroke_calc_cap(out, v0, v1, len, agg::round_cap, width, scale);
        for (unsigned k = 0; k < out.size(); ++k) {
          hash.U32(Bits(out[k].x));
          hash.U32(Bits(out[k].y));
          ++count;
        }
      }
      blob->U32(count);
      blob->U64(hash.h);
    } else if (op == "bh") {
      int x1 = a.I(), y = a.I(), x2 = a.I();
      unsigned v = unsigned(a.I()), alpha = unsigned(a.I());
      base.blend_hline(x1, y, x2, agg::gray8(v, alpha), agg::int8u(a.I()));
    } else if (op == "bs") {
      int x = a.I(), y = a.I();
      unsigned v = unsigned(a.I()), alpha = unsigned(a.I());
      int n = a.I();
      std::vector<agg::int8u> covers;
      for (int i = 0; i < n; ++i) covers.push_back(agg::int8u(a.I()));
      base.blend_solid_hspan(x, y, n, agg::gray8(v, alpha), covers.data());
    } else if (op == "pcp") {
      int x = a.I(), y = a.I();
      unsigned v = unsigned(a.I()), alpha = unsigned(a.I());
      pixf.copy_pixel(x, y, agg::gray8(v, alpha));
    } else if (op == "pbp") {
      int x = a.I(), y = a.I();
      unsigned v = unsigned(a.I()), alpha = unsigned(a.I());
      pixf.blend_pixel(x, y, agg::gray8(v, alpha), agg::int8u(a.I()));
    } else if (op == "pch") {
      int x = a.I(), y = a.I();
      unsigned len = unsigned(a.I());
      unsigned v = unsigned(a.I()), alpha = unsigned(a.I());
      pixf.copy_hline(x, y, len, agg::gray8(v, alpha));
    } else if (op == "pbh") {
      int x = a.I(), y = a.I();
      unsigned len = unsigned(a.I());
      unsigned v = unsigned(a.I()), alpha = unsigned(a.I());
      pixf.blend_hline(x, y, len, agg::gray8(v, alpha), agg::int8u(a.I()));
    } else if (op == "pbs") {
      int x = a.I(), y = a.I();
      unsigned v = unsigned(a.I()), alpha = unsigned(a.I());
      int n = a.I();
      std::vector<agg::int8u> covers;
      for (int i = 0; i < n; ++i) covers.push_back(agg::int8u(a.I()));
      pixf.blend_solid_hspan(x, y, unsigned(n), agg::gray8(v, alpha),
                             covers.data());
    } else if (op == "pget") {
      int x = a.I(), y = a.I();
      agg::gray8 c = pixf.pixel(x, y);
      blob->U8(c.v);
      blob->U8(c.a);
      agg::rendering_buffer::row_data row = pixf.row(x, y);
      blob->U32(uint32_t(row.x1));
      blob->U32(uint32_t(row.x2));
      blob->U8(*row.ptr);
    } else {
      Fail("unknown op " + op);
    }
  }
  blob->d.insert(blob->d.end(), buf.begin(), buf.begin() + size_t(w) * h);
}

// Runs of 2 to 129 equal bytes are a count (126 more than the run, so 128 to
// 255) and the byte; other bytes are a count less one (0 to 127) and the
// bytes.
static std::vector<uint8_t> Pack(const std::vector<uint8_t>& in) {
  std::vector<uint8_t> out;
  size_t i = 0, n = in.size();
  while (i < n) {
    size_t run = 1;
    while (i + run < n && run < 129 && in[i + run] == in[i]) ++run;
    if (run >= 2) {
      out.push_back(uint8_t(run + 126));
      out.push_back(in[i]);
      i += run;
      continue;
    }
    size_t start = i;
    ++i;
    while (i < n && i - start < 128) {
      if (i + 1 < n && in[i + 1] == in[i]) break;
      ++i;
    }
    out.push_back(uint8_t(i - start - 1));
    out.insert(out.end(), in.begin() + start, in.begin() + i);
  }
  return out;
}

int main(int argc, char** argv) {
  if (argc < 3) Fail("usage: driver cases.txt expected.bin [case-to-trace]");
  std::string trace_case = argc > 3 ? argv[3] : "";
  FILE* in = fopen(argv[1], "r");
  if (!in) Fail("cannot open cases");
  std::vector<std::vector<std::vector<std::string>>> cases;
  std::vector<std::vector<std::string>> cur;
  char* line = nullptr;
  size_t cap = 0;
  while (getline(&line, &cap, in) > 0) {
    std::istringstream ss(line);
    std::vector<std::string> toks;
    std::string t;
    while (ss >> t) toks.push_back(t);
    if (toks.empty() || toks[0][0] == '#') continue;
    if (toks[0] == "case") {
      toks.erase(toks.begin());
      cur.clear();
      cur.push_back(toks);
    } else if (toks[0] == "end") {
      cases.push_back(cur);
      cur.clear();
    } else {
      cur.push_back(toks);
    }
  }
  fclose(in);

  Blob out;
  out.U32(0x52474741);  // "AGGR"
  out.U32(uint32_t(cases.size()));
  size_t raw_total = 0;
  for (const auto& c : cases) {
    const std::string& name = c[0][0];
    g_trace = name == trace_case;
    if (g_trace) fprintf(stderr, "case %s\n", name.c_str());
    Blob blob;
    RunCase(c, &blob);
    std::vector<uint8_t> packed = Pack(blob.d);
    raw_total += blob.d.size();
    out.U32(uint32_t(name.size()));
    out.d.insert(out.d.end(), name.begin(), name.end());
    out.U32(uint32_t(blob.d.size()));
    out.U32(uint32_t(packed.size()));
    out.d.insert(out.d.end(), packed.begin(), packed.end());
  }
  FILE* f = fopen(argv[2], "wb");
  if (!f) Fail("cannot write expected");
  fwrite(out.d.data(), 1, out.d.size(), f);
  fclose(f);
  fprintf(stderr, "%zu cases, %zu bytes raw, %zu bytes written\n", cases.size(),
          raw_total, out.d.size());
  return 0;
}
