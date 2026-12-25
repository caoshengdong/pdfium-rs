#!/usr/bin/env python3
"""Writes cases.txt, the cases the C++ reference driver (driver.cpp) and the
Rust test (crates/agg/tests/reference.rs) both run.

usage: gen_cases.py cases.txt

A case is a small program for both interpreters:

  case NAME WIDTH HEIGHT FILL FLIP    a gray buffer of that size, filled with
                                      FILL; FLIP makes its stride negative
  path                                a new, empty path_storage
  M x y / L x y / Z                   move_to, line_to, end_poly
  C x1 y1 x2 y2 x3 y3                 agg::curve4 from the last vertex, added
                                      with add_path as BuildAggPath does
  K x1 y1 x2 y2 x3 y3                 path_storage::curve4
  V x y cmd                           path_storage::add_vertex
  pathhash                            records the vertices of the path
  ras / rreset                        a new rasterizer / rasterizer.reset()
  clip x1 y1 x2 y2                    rasterizer.clip_box
  rule nz|eo                          rasterizer.filling_rule
  mv x y / ln x y / cl                rasterizer.move_to, line_to (24.8 fixed
                                      point), close_polygon
  av x y cmd                          rasterizer.add_vertex
  add                                 rasterizer.add_path(path)
  addt MATRIX                         rasterizer.add_path_transformed(path)
  stroke STROKE                       conv_stroke<path_storage>, added with
                                      add_path_transformed
  dstroke DASH STROKE                 conv_stroke<conv_dash<path_storage>>
  dashonly DASH                       conv_dash<path_storage>, added
  render smooth|nosmooth v a left top render_scanlines into the buffer with
                                      the color gray8(v, a), through the
                                      driver's RendererScanLineAaOffset
  rensl smooth|nosmooth               render_scanlines through
                                      renderer_scanline_aa
  hit x y                             navigate_scanline and scanline_hit_test
  clipi / clipf x1 y1 x2 y2 box       clip_liang_barsky<int> / <float>
  arcs n seed                         stroke_calc_arc and stroke_calc_cap, n
                                      times with made-up numbers
  curve x1 y1 x2 y2 x3 y3 x4 y4       curve4 and curve4_div on their own
  bh / bs                             renderer_base blend_hline /
                                      blend_solid_hspan
  pcp pbp pch pbh pbs pget            pixfmt_gray8 called directly
  end

  STROKE = width join cap miter_limit inner_join inner_miter_limit
           approximation_scale MATRIX
  DASH   = phase|nostart shorten n dash...
  MATRIX = none | a b c d e f

A float is decimal, or x followed by the eight hex digits of its bits.
"""

import math
import random
import struct
import sys

rng = random.Random(20261225)
cases = []


def f32(v):
    return struct.unpack("f", struct.pack("f", v))[0]


def F(v):
    """A float as text that reads back as the same float32."""
    if isinstance(v, str):
        return v
    if math.isnan(v):
        return "x7fc00000"
    if math.isinf(v):
        return "x7f800000" if v > 0 else "xff800000"
    s = "%.9g" % f32(v)
    return s


def FS(vals):
    return " ".join(F(v) for v in vals)


class Case:
    def __init__(self, name, w=40, h=40, fill=0, flip=0):
        self.name = name
        self.lines = ["case %s %d %d %d %d" % (name, w, h, fill, flip)]
        cases.append(self)

    def op(self, *parts):
        self.lines.append(" ".join(str(p) if not isinstance(p, float) else F(p) for p in parts))
        return self

    def path(self, pts, close=False, new=True):
        if new:
            self.op("path")
        for i, (x, y) in enumerate(pts):
            self.op("M" if i == 0 else "L", F(x), F(y))
        if close:
            self.op("Z")
        return self

    def sub(self, pts, close=False):
        return self.path(pts, close, new=False)

    def clip(self, x1, y1, x2, y2):
        return self.op("clip", F(x1), F(y1), F(x2), F(y2))

    def render(self, smooth=True, v=255, a=255, left=0, top=0):
        return self.op("render", "smooth" if smooth else "nosmooth", v, a, left, top)


def stroke_args(width, join="miter", cap="butt", miter=4.0, inner="miter",
                ilimit=1.01, scale=1.0, matrix=None):
    m = "none" if matrix is None else FS(matrix)
    return "%s %s %s %s %s %s %s %s" % (F(width), join, cap, F(miter), inner,
                                        F(ilimit), F(scale), m)


def dash_args(phase, dashes, shorten=0.0):
    p = phase if isinstance(phase, str) else F(phase)
    return "%s %s %d %s" % (p, F(shorten), len(dashes), FS(dashes))


JOINS = ["miter", "revert", "mround", "round", "bevel"]
CAPS = ["butt", "square", "round"]
INNERS = ["bevel", "miter", "jag", "round"]
K = 0.5522847498308


def circle_ops(c, cx, cy, r, close=True):
    c.op("path")
    c.op("M", F(cx + r), F(cy))
    c.op("C", F(cx + r), F(cy + r * K), F(cx + r * K), F(cy + r), F(cx), F(cy + r))
    c.op("C", F(cx - r * K), F(cy + r), F(cx - r), F(cy + r * K), F(cx - r), F(cy))
    c.op("C", F(cx - r), F(cy - r * K), F(cx - r * K), F(cy - r), F(cx), F(cy - r))
    c.op("C", F(cx + r * K), F(cy - r), F(cx + r), F(cy - r * K), F(cx + r), F(cy))
    if close:
        c.op("Z")


# ---------------------------------------------------------------- math

# This case is the first: where it does not give the same as in the
# reference, the math library differs from the one the reference was made
# with, and the test compares the cases that go through it less strictly.
c = Case("libm_probe", 1, 1)
c.op("arcs", 3000, 12345)

# ---------------------------------------------------------------- fills

def rect(x1, y1, x2, y2, ccw=False):
    pts = [(x1, y1), (x2, y1), (x2, y2), (x1, y2)]
    return pts[::-1] if ccw else pts


n = 0
fracs = [0.0, 0.25, 0.5, 0.75, 1.0 / 3.0, 0.1, 0.999, 0.001, 0.0039, 0.996]
for fx in fracs:
    for fy in (fracs[n % len(fracs)], fracs[(n * 3 + 1) % len(fracs)]):
        w = [7.0, 6.5, 0.3, 12.75, 1.0][n % 5]
        h = [5.0, 9.25, 14.5, 0.2, 1.0][n % 5]
        c = Case("rect_frac_%02d" % n)
        if n % 3 != 2:
            c.clip(0, 0, 40, 40)
        c.path(rect(10 + fx, 12 + fy, 10 + fx + w, 12 + fy + h, ccw=n % 2 == 1), close=True)
        c.op("add")
        c.op("rule", "eo" if n % 4 == 3 else "nz")
        c.render(smooth=n % 7 != 6)
        n += 1

# Pixel-aligned and thinner-than-a-pixel rectangles, both rendering modes.
for i, (x1, y1, x2, y2) in enumerate([
        (0, 0, 40, 40), (1, 1, 39, 39), (0, 0, 1, 1), (39, 39, 40, 40),
        (5.5, 5.5, 5.6, 30.5), (5.5, 5.5, 30.5, 5.6), (10.49, 10.49, 10.51, 10.51),
        (3, 3, 3, 30), (3, 3, 30, 3), (20, 20, 20, 20), (-5, -5, 45, 45),
        (-5, 10, 45, 20), (10, -5, 20, 45), (39.5, 0, 40.5, 40), (0, 39.5, 40, 40.5)]):
    for smooth in (True, False):
        c = Case("rect_edge_%02d_%s" % (i, "aa" if smooth else "bw"))
        c.clip(0, 0, 40, 40)
        c.path(rect(x1, y1, x2, y2), close=True)
        c.op("add")
        c.render(smooth=smooth)

# Random polygons under both rules, clipped and not.
for i in range(60):
    npts = rng.choice([3, 3, 4, 5, 6, 8, 12])
    pts = [(rng.uniform(-4, 44), rng.uniform(-4, 44)) for _ in range(npts)]
    if i % 5 == 0:
        pts = [(round(x), round(y)) for x, y in pts]
    c = Case("poly_rand_%02d" % i)
    if i % 2 == 0:
        c.clip(0, 0, 40, 40)
    else:
        pts = [(min(max(x, 0.0), 40.0), min(max(y, 0.0), 40.0)) for x, y in pts]
    c.path(pts, close=i % 4 != 3)
    c.op("add")
    c.op("rule", "eo" if i % 3 == 0 else "nz")
    c.render(smooth=i % 6 != 5)

# Self-intersecting shapes under both rules.
star = [(20 + 18 * math.sin(k * 4 * math.pi / 5), 20 - 18 * math.cos(k * 4 * math.pi / 5)) for k in range(5)]
star7 = [(20 + 18 * math.sin(k * 6 * math.pi / 7), 20 - 18 * math.cos(k * 6 * math.pi / 7)) for k in range(7)]
bowtie = [(4.3, 6.1), (35.2, 33.7), (35.2, 6.1), (4.3, 33.7)]
spiral = []
for k in range(40):
    ang = k * 0.9
    rad = 1.5 + k * 0.45
    spiral.append((20 + rad * math.cos(ang), 20 + rad * math.sin(ang)))
for name, pts in [("star5", star), ("star7", star7), ("bowtie", bowtie), ("spiral", spiral)]:
    for rule in ("nz", "eo"):
        for smooth in (True, False):
            c = Case("self_%s_%s_%s" % (name, rule, "aa" if smooth else "bw"))
            c.clip(0, 0, 40, 40)
            c.path(pts, close=True)
            c.op("add")
            c.op("rule", rule)
            c.render(smooth=smooth)

# Several figures in one path: nested and overlapping, same and opposite
# winding, and winding numbers beyond one.
for i, (a_ccw, b_ccw) in enumerate([(False, False), (False, True), (True, False), (True, True)]):
    for rule in ("nz", "eo"):
        c = Case("nest_%d_%s" % (i, rule))
        c.clip(0, 0, 40, 40)
        c.path(rect(4.25, 4.25, 35.75, 35.75, a_ccw), close=True)
        c.sub(rect(10.5, 10.5, 29.5, 29.5, b_ccw), close=True)
        c.sub(rect(15.1, 2.2, 24.9, 37.8, a_ccw), close=True)
        c.op("add")
        c.op("rule", rule)
        c.render()
for rule in ("nz", "eo"):
    for reps in (2, 3, 5, 200):
        c = Case("wind_%s_%d" % (rule, reps))
        c.clip(0, 0, 40, 40)
        c.op("path")
        for r in range(reps):
            c.sub(rect(6.3 + (r % 3) * 0.2, 7.7, 30.2, 31.9 - (r % 2) * 0.4), close=True)
        c.op("add")
        c.op("rule", rule)
        c.render()

# Figures left open, paths that start with a line, empty paths and figures
# of one or two vertices.
c = Case("open_fig_0")
c.path([(5, 5), (30, 8), (18, 33)])
c.op("add")
c.render()
c = Case("open_fig_1")
c.path([(5, 5), (30, 8), (18, 33)])
c.sub([(10, 20), (35, 22), (20, 38)])
c.op("add")
c.render()
c = Case("open_fig_clip")
c.clip(0, 0, 40, 40)
c.path([(5, 5), (30, 8), (18, 33)])
c.sub([(10, 20), (35, 22), (20, 38)])
c.sub([(-10, 20), (50, 22), (20, 60)])
c.op("add")
c.render()
c = Case("line_first")
c.op("path")
c.op("L", 5.0, 5.0).op("L", 30.0, 8.0).op("L", 18.0, 33.0).op("Z")
c.sub([(10, 20), (35, 22), (20, 38)], close=True)
c.op("add")
c.render()
c = Case("empty_path")
c.op("path").op("add")
c.render()
c.op("Z").op("pathhash")
c = Case("move_only")
c.path([(5, 5)])
c.op("add")
c.render()
c = Case("two_points")
c.clip(0, 0, 40, 40)
c.path([(5, 5), (30, 30)], close=True)
c.op("add")
c.render()
c = Case("moves_between")
c.clip(0, 0, 40, 40)
c.op("path")
c.op("M", 3.0, 3.0).op("M", 6.0, 6.0).op("L", 30.0, 7.0).op("M", 9.0, 9.0)
c.op("L", 20.0, 30.0).op("L", 8.0, 25.0).op("Z").op("Z").op("L", 39.0, 39.0).op("L", 1.0, 39.0)
c.op("add")
c.op("pathhash")
c.render()

# End-of-polygon commands with every flag, and vertices of every command.
for i, cmd in enumerate([0x4F, 0x5F, 0x6F, 0x0F, 0x1F, 0x2F, 0xCF, 0x8F, 0x7F]):
    c = Case("endpoly_flags_%d" % i)
    c.clip(0, 0, 40, 40)
    c.path([(5.5, 5.5), (30.5, 8.5), (18.5, 33.5)])
    c.op("V", 0.0, 0.0, cmd)
    c.op("L", 35.0, 35.0).op("L", 10.0, 38.0)
    c.op("add")
    c.op("pathhash")
    c.render()
c = Case("vertex_cmds")
c.clip(0, 0, 40, 40)
c.op("path")
c.op("V", 4.0, 4.0, 1)
for i, cmd in enumerate([2, 3, 4, 5, 6, 7, 0x82, 0x83, 0x84, 8, 14]):
    c.op("V", 6.0 + i * 2.7, 5.0 + (i % 3) * 14.3, cmd)
c.op("K", 30.0, 30.0, 20.0, 38.0, 10.0, 30.0)
c.op("V", 0.0, 0.0, 0x4F)
c.op("add")
c.op("pathhash")
c.render()
# A stop in the middle of the path ends it for every reader.
c = Case("vertex_stop")
c.path([(5, 5), (30, 8), (18, 33)])
c.op("V", 0.0, 0.0, 0)
c.op("L", 35.0, 35.0).op("L", 10.0, 38.0).op("Z")
c.op("add")
c.op("pathhash")
c.render()
c = Case("vertex_stop_jr")
c.path([(5, 5), (30, 8), (18, 33)])
c.op("V", 0.0, 0.0, 0x80)
c.op("L", 35.0, 35.0).op("L", 10.0, 38.0).op("Z")
c.op("stroke", stroke_args(2.0))
c.render()

# ---------------------------------------------------------------- curves

for i in range(40):
    if i < 30:
        pts = [rng.uniform(1, 39) for _ in range(8)]
    elif i < 34:
        pts = [rng.uniform(-300, 300) for _ in range(8)]
    else:
        pts = [rng.uniform(-1e4, 1e4) for _ in range(8)]
    c = Case("curve_rand_%02d" % i)
    c.op("curve", FS(pts))
    c.clip(0, 0, 40, 40)
    c.op("path")
    c.op("M", pts[0], pts[1])
    c.op("C", FS(pts[2:]))
    if i % 2 == 0:
        c.op("Z")
        c.op("add")
    else:
        c.op("stroke", stroke_args([0.5, 1.0, 2.5, 6.0][i % 4], JOINS[i % 5], CAPS[i % 3]))
    c.op("pathhash")
    c.op("rule", "eo" if i % 3 == 0 else "nz")
    c.render()

degenerate_curves = [
    [10, 10, 10, 10, 10, 10, 10, 10],
    [5, 5, 15, 15, 25, 25, 35, 35],
    [5, 5, 35, 35, 5, 5, 35, 35],
    [5, 20, 60, 20, -20, 20, 35, 20],
    [5, 5, 5, 5, 35, 35, 35, 35],
    [5, 5, 35, 5, 35, 35, 5, 5],
    [5, 5, 100, 5, -60, 5.001, 35, 5],
    [0, 0, 0, 1e-20, 1e-20, 0, 0, 0],
    [20, 20, 1e6, 1e6, -1e6, 1e6, 20, 21],
    [20, 20, 3e9, -3e9, -3e9, 3e9, 21, 20],
    [1e30, 1e30, 1e30, -1e30, -1e30, 1e30, -1e30, -1e30],
    [3e38, 3e38, -3e38, 3e38, 3e38, -3e38, -3e38, -3e38],
    [5, 5, float("inf"), 5, 5, 20, 30, 30],
    [5, 5, 10, float("nan"), 5, 20, 30, 30],
    [float("nan")] * 8,
    [5, 5, 12, 30, 28, 30, 35, 5.5],
    [0.1, 0.1, 0.2, 0.3, 0.3, 0.3, 0.4, 0.1],
    [10, 10, 10.0000001, 10, 10, 10.0000001, 10.0000002, 10.0000002],
]
for i, pts in enumerate(degenerate_curves):
    c = Case("curve_edge_%02d" % i)
    c.op("curve", FS(pts))
    c.clip(0, 0, 40, 40)
    c.op("path")
    c.op("M", pts[0], pts[1])
    c.op("C", FS(pts[2:]))
    c.op("Z")
    c.op("pathhash")
    c.op("add")
    c.render()

for i, (cx, cy, r) in enumerate([(20, 20, 15), (20.5, 20.5, 15.25), (20, 20, 0.4), (20, 20, 1),
                                 (20, 20, 3.3), (13.37, 24.2, 9.9), (20, 20, 30), (20, 20, 200),
                                 (0, 0, 20), (40, 40, 12.5)]):
    for mode in ("fill", "stroke"):
        c = Case("circle_%s_%d" % (mode, i))
        c.clip(0, 0, 40, 40)
        circle_ops(c, cx, cy, r)
        c.op("pathhash")
        if mode == "fill":
            c.op("add")
        else:
            c.op("stroke", stroke_args([1.0, 0.3, 2.0, 4.5][i % 4], JOINS[i % 5], CAPS[i % 3]))
        c.render()

# ---------------------------------------------------------------- strokes

zigzag = [(5, 30), (13.5, 8.25), (22, 30.5), (30.5, 8.75), (36, 22)]
triangle = [(6.5, 33.25), (20.25, 5.5), (34.75, 31.5)]
square = [(8.3, 8.6), (31.7, 8.6), (31.7, 31.4), (8.3, 31.4)]
spike = [(4, 20), (36, 21.5), (4, 23)]
shapes = [("zigzag", zigzag, False), ("triangle", triangle, True),
          ("square", square, True), ("spike", spike, False)]

for sname, pts, closed in shapes:
    for join in JOINS:
        for cap in CAPS:
            for width in (0.5, 2.5, 7.3):
                c = Case("stroke_%s_%s_%s_%s" % (sname, join, cap, str(width).replace(".", "p")))
                c.clip(0, 0, 40, 40)
                c.path(pts, close=closed)
                c.op("stroke", stroke_args(width, join, cap))
                c.render()

# Hairlines and other widths, with the miter limit the PDF default of 10.
for i, width in enumerate([0.0, 0.01, 0.1, 0.25, 1.0, 1.5, 3.0, 12.0, 40.0, 500.0, -2.0, 1e-9, 1e9,
                           float("inf"), float("nan")]):
    for sname, pts, closed in shapes[:2]:
        c = Case("stroke_width_%s_%02d" % (sname, i))
        c.clip(0, 0, 40, 40)
        c.path(pts, close=closed)
        c.op("stroke", stroke_args(width, JOINS[i % 5], CAPS[i % 3], miter=10.0))
        c.render(smooth=i % 4 != 3)

# Inner joins matter where a wide stroke turns sharply.
for inner in INNERS:
    for sname, pts, closed in shapes:
        for width, ilimit in ((6.0, 1.01), (14.0, 1.01), (9.0, 3.0)):
            c = Case("stroke_inner_%s_%s_%s_%s" % (inner, sname, str(width).replace(".", "p"),
                                                   str(ilimit).replace(".", "p")))
            c.clip(0, 0, 40, 40)
            c.path(pts, close=closed)
            c.op("stroke", stroke_args(width, "round" if inner == "round" else "miter", "butt",
                                       inner=inner, ilimit=ilimit))
            c.render()

for i, miter in enumerate([0.0, 0.5, 1.0, 1.001, 1.5, 2.0, 4.0, 10.0, 100.0, 1e9, -1.0, float("nan")]):
    for join in ("miter", "revert", "mround"):
        c = Case("stroke_miter_%02d_%s" % (i, join))
        c.clip(0, 0, 40, 40)
        c.path(zigzag if i % 2 == 0 else spike, close=i % 3 == 0)
        c.op("stroke", stroke_args(3.0, join, "butt", miter=miter))
        c.render()

for i, scale in enumerate([0.01, 0.1, 0.5, 1.0, 2.0, 10.0, 1000.0, 1e9, 0.0, -1.0]):
    for join, cap in (("round", "round"), ("mround", "butt")):
        c = Case("stroke_scale_%02d_%s" % (i, join))
        c.clip(0, 0, 40, 40)
        c.path(zigzag, close=i % 2 == 1)
        c.op("stroke", stroke_args(5.0, join, cap, miter=1.2, scale=scale))
        c.render()

# Vertices that coincide, lie on one line, or turn back on themselves.
odd_paths = [
    ("dup", [(5, 5), (5, 5), (20, 30), (20, 30), (35, 5), (35, 5)], False),
    ("dup_closed", [(5, 5), (20, 30), (35, 5), (5, 5)], True),
    ("collinear", [(4, 20), (12, 20), (20, 20), (36, 20)], False),
    ("back", [(4, 20), (30, 20), (10, 20), (36, 20)], False),
    ("back_closed", [(4, 20), (30, 20), (10, 20)], True),
    ("segment", [(6.5, 7.25), (33.25, 30.5)], False),
    ("segment_closed", [(6.5, 7.25), (33.25, 30.5)], True),
    ("hseg", [(6, 20.5), (34, 20.5)], False),
    ("vseg", [(20.5, 6), (20.5, 34)], False),
    ("point", [(20, 20)], False),
    ("point_twice", [(20, 20), (20, 20)], False),
    ("point_plus1", [(20, 20), (21, 20)], False),
    ("tiny", [(20, 20), (20.0000001, 20)], False),
    ("tiny2", [(20, 20), (20 + 1e-5, 20 + 1e-5), (20 + 2e-5, 20)], True),
    ("near_dup", [(5, 5), (5 + 1e-7, 5), (30, 30), (30, 30 + 1e-6), (5, 30)], True),
    ("right_angles", [(8, 8), (32, 8), (32, 32), (8, 32), (8, 16), (24, 16), (24, 24)], False),
    ("many", [(20 + 15 * math.cos(k * 0.5), 20 + 15 * math.sin(k * 0.7)) for k in range(70)], False),
    ("many_closed", [(20 + 15 * math.cos(k * 0.3), 20 + 12 * math.sin(k * 0.45)) for k in range(150)], True),
]
for sname, pts, closed in odd_paths:
    for i, (join, cap, width) in enumerate([("miter", "butt", 1.0), ("revert", "square", 3.5),
                                            ("round", "round", 6.0), ("bevel", "butt", 0.2),
                                            ("mround", "round", 2.0)]):
        c = Case("stroke_odd_%s_%d" % (sname, i))
        c.clip(0, 0, 40, 40)
        c.path(pts, close=closed)
        c.op("stroke", stroke_args(width, join, cap, miter=10.0))
        c.render()

# Vertices flagged as coming from a curve (path_flags_jr) are joined with
# miter_join_round whatever the join.
for i, join in enumerate(JOINS):
    c = Case("stroke_jr_%d" % i)
    c.clip(0, 0, 40, 40)
    c.op("path")
    c.op("V", 5.0, 30.0, 1)
    c.op("V", 13.5, 8.25, 0x82)
    c.op("V", 22.0, 30.5, 2)
    c.op("V", 30.5, 8.75, 0x82)
    c.op("V", 36.0, 22.0, 0x82)
    if i % 2 == 1:
        c.op("V", 0.0, 0.0, 0x4F)
    c.op("stroke", stroke_args(4.0, join, "butt", miter=1.5))
    c.render()

# Several figures and the transform of add_path_transformed.
matrices = [None, (1, 0, 0, 1, 0, 0), (1, 0, 0, 1, 3.5, -2.25), (0.5, 0, 0, 0.5, 10, 10),
            (0.8, 0.6, -0.6, 0.8, 12, -4), (1, 0, 0.5, 1, -8, 0), (-1, 0, 0, 1, 40, 0),
            (1.5, 0.25, -0.75, 2.0, 5, -20), (0, 0, 0, 0, 20, 20), (1e-3, 0, 0, 1e3, 20, -20000)]
for i, m in enumerate(matrices):
    c = Case("stroke_matrix_%d" % i)
    c.clip(0, 0, 40, 40)
    c.path(zigzag)
    c.sub(square, close=True)
    c.sub([(2, 2), (38, 3)])
    c.op("stroke", stroke_args(2.0, JOINS[i % 5], CAPS[i % 3], matrix=m))
    c.render()
    c = Case("fill_matrix_%d" % i)
    c.clip(0, 0, 40, 40)
    c.path(triangle, close=True)
    c.sub(square, close=True)
    c.op("addt", "none" if m is None else FS(m))
    c.op("rule", "eo")
    c.render()

# Random polylines with random parameters.
for i in range(80):
    npts = rng.choice([2, 3, 3, 4, 5, 7, 10])
    pts = [(rng.uniform(-2, 42), rng.uniform(-2, 42)) for _ in range(npts)]
    if i % 6 == 0:
        pts = [(round(x * 2) / 2, round(y * 2) / 2) for x, y in pts]
    c = Case("stroke_rand_%02d" % i)
    c.clip(0, 0, 40, 40)
    c.path(pts, close=rng.random() < 0.4)
    c.op("stroke", stroke_args(rng.choice([0.2, 0.75, 1.0, 1.9, 3.3, 8.0, 15.0]), rng.choice(JOINS),
                               rng.choice(CAPS), miter=rng.choice([1.0, 2.0, 4.0, 10.0]),
                               inner=rng.choice(INNERS), ilimit=rng.choice([1.01, 1.0, 2.0]),
                               scale=rng.choice([1.0, 1.0, 0.25, 4.0])))
    c.render(smooth=i % 9 != 8)

# ---------------------------------------------------------------- dashes

patterns = [[3, 2], [5, 2, 1], [1], [0.5, 0.5], [10, 3, 2, 3], [0.1, 4], [4, 0.1], [0, 3], [3, 0],
            [100, 1], [1, 100], [2.5, 1.5, 0, 1.5], [7], [1, 2, 3, 4, 5, 6, 7],
            [0.3 + (k % 5) * 0.4 for k in range(32)], [0.3 + (k % 5) * 0.4 for k in range(40)]]
phases = [0.0, 1.0, 2.5, 5.0, 7.75, 100.0, -1.0, -6.5, -1000.25, 0.0001]
n = 0
for pi, pattern in enumerate(patterns):
    for sname, pts, closed in shapes[:3]:
        phase = phases[n % len(phases)]
        join = JOINS[n % 5]
        cap = CAPS[n % 3]
        width = [1.0, 2.0, 0.5, 3.5][n % 4]
        c = Case("dash_%02d_%s" % (pi, sname))
        c.clip(0, 0, 40, 40)
        c.path(pts, close=closed)
        c.op("dstroke", dash_args(phase, pattern), stroke_args(width, join, cap, miter=10.0))
        c.render()
        n += 1

for i, phase in enumerate(phases + ["nostart", 3.0e7, -3.0e7, 1e-30, -1e-30, 6.0, 12.0, -12.0]):
    for pattern in ([4, 2], [5, 2, 1]):
        c = Case("dash_phase_%02d_%d" % (i, len(pattern)))
        c.clip(0, 0, 40, 40)
        c.path(zigzag)
        c.sub(square, close=True)
        c.op("dstroke", dash_args(phase, pattern), stroke_args(1.5, "revert", "butt", miter=10.0))
        c.render()

# Dashes on their own, as polygons, and with the path shortened.
for i, shorten in enumerate([0.0, 0.5, 3.0, 10.0, 26.0, 60.0, 1000.0, -1.0]):
    for sname, pts, closed in shapes[:3]:
        c = Case("dash_only_%d_%s" % (i, sname))
        c.clip(0, 0, 40, 40)
        c.path(pts, close=closed)
        c.op("dashonly", dash_args(phases[i % len(phases)], [6, 3], shorten))
        c.render()
        c = Case("dash_shorten_%d_%s" % (i, sname))
        c.clip(0, 0, 40, 40)
        c.path(pts, close=closed)
        c.op("dstroke", dash_args(1.0, [4, 1.5], shorten), stroke_args(2.0, "round", "round"))
        c.render()

# Dashed curves and odd paths.
for i in range(10):
    c = Case("dash_circle_%d" % i)
    c.clip(0, 0, 40, 40)
    circle_ops(c, 20, 20, 4 + i * 1.7, close=i % 2 == 0)
    c.op("dstroke", dash_args(i * 0.7 - 2, [[2, 1], [3, 1, 1], [0.5, 2]][i % 3]),
         stroke_args([1.0, 2.5][i % 2], JOINS[i % 5], CAPS[i % 3], miter=10.0))
    c.render()
for sname, pts, closed in odd_paths:
    c = Case("dash_odd_%s" % sname)
    c.clip(0, 0, 40, 40)
    c.path(pts, close=closed)
    c.op("dstroke", dash_args(0.5, [2.5, 1.25]), stroke_args(1.5, "miter", "square", miter=10.0))
    c.render()
for i in range(30):
    npts = rng.choice([2, 3, 4, 6, 9])
    pts = [(rng.uniform(0, 40), rng.uniform(0, 40)) for _ in range(npts)]
    pattern = [rng.choice([0.2, 0.5, 1, 2, 3.3, 6]) for _ in range(rng.choice([1, 2, 2, 3, 4, 6]))]
    c = Case("dash_rand_%02d" % i)
    c.clip(0, 0, 40, 40)
    c.path(pts, close=rng.random() < 0.4)
    c.op("dstroke", dash_args(rng.uniform(-10, 10), pattern, rng.choice([0, 0, 0, 2.0])),
         stroke_args(rng.choice([0.5, 1.0, 2.0, 4.0]), rng.choice(JOINS), rng.choice(CAPS),
                     miter=rng.choice([1.0, 4.0, 10.0])))
    c.render()

# ---------------------------------------------------------------- clipping

big_shapes = [
    [(-100, -100), (140, -100), (140, 140), (-100, 140)],
    [(-100, 20), (20, -100), (140, 20), (20, 140)],
    [(20, -1000), (1000, 1000), (-1000, 1000)],
    [(-1e4, 10.5), (1e4, 12.25), (1e4, 30.75), (-1e4, 28.5)],
    [(10.5, -1e5), (12.25, 1e5), (30.75, 1e5), (28.5, -1e5)],
    [(-1e6, -1e6), (1e6, -1e6 + 3), (20.5, 1e6)],
    [(-8388607, 5), (8388607, 6), (8388607, 30), (-8388607, 31)],
    [(-8388609, 5), (8388609, 6), (8388609, 30), (-8388609, 31)],
    [(-1e9, -1e9), (1e9, -1e9), (1e9, 1e9), (-1e9, 1e9)],
    [(-1e9, 5.5), (1e9, 5.5), (1e9, 30.5), (-1e9, 30.5)],
    [(3e9, 3e9), (20, 20), (-3e9, 3e9)],
    [(1e20, -1e20), (20, 20), (-1e20, -1e20)],
    [(3.4e38, 0), (0, 3.4e38), (-3.4e38, 0), (0, -3.4e38)],
    [(float("inf"), 5), (5, float("inf")), (float("-inf"), 5), (5, float("-inf"))],
    [(5, 5), (float("nan"), 20), (35, 35), (5, 35)],
    [(float("nan"), float("nan")), (30, 5), (30, 30)],
    [(5, 5), (35, 5), (35, float("inf"))],
    [(41, 5), (60, 5), (60, 35), (41, 35)],
    [(-20, 5), (-1, 5), (-1, 35), (-20, 35)],
    [(5, 41), (35, 41), (35, 60), (5, 60)],
    [(5, -20), (35, -20), (35, -1), (5, -1)],
    [(40, 40), (80, 40), (80, 80), (40, 80)],
    [(-10, 20), (20, -10), (50, 20), (20, 50)],
    [(-1, -1), (41, -1), (41, 41), (-1, 41), (-1, 20), (20, 20)],
    [(0, 0), (40, 0), (40, 40), (0, 40)],
    [(0, 0), (40, 40), (40, 0), (0, 40)],
    [(-0.001, -0.001), (40.001, -0.001), (40.001, 40.001), (-0.001, 40.001)],
    [(20, -30), (70, 20), (20, 70), (-30, 20)],
]
clip_boxes = [(0, 0, 40, 40), (10.5, 8.25, 30.75, 33.1), (40, 40, 0, 0), (5, 5, 5, 5),
              (-10, -10, 50, 50), (0, 0, 1e9, 1e9)]
for i, pts in enumerate(big_shapes):
    box = clip_boxes[i % 4] if i % 3 else clip_boxes[0]
    for mode in ("fill", "stroke"):
        c = Case("clip_%s_%02d" % (mode, i))
        c.clip(*box)
        c.path(pts, close=True)
        if mode == "fill":
            c.op("add")
            c.op("rule", "eo" if i % 2 else "nz")
        else:
            c.op("stroke", stroke_args([1.0, 3.0, 0.5][i % 3], JOINS[i % 5], CAPS[i % 3], miter=10.0))
        c.render()
for i, box in enumerate(clip_boxes):
    c = Case("clip_box_%d" % i)
    c.clip(*box)
    c.path(star, close=True)
    c.sub([(-30, 12.5), (70, 14.5), (70, 17.5), (-30, 19.5)], close=True)
    c.op("add")
    c.render()

# The renderer's offset, as SetClipMask uses it for a mask the size of the
# path's bounds, and masks that only partly lie on the path.
for i, (left, top) in enumerate([(5, 5), (0, 0), (-5, -3), (12, 20), (39, 39), (40, 0), (100, 100),
                                 (-100, -100), (2147483647, 3), (-2147483648, 3)]):
    c = Case("offset_%d" % i, 30, 25)
    c.clip(0, 0, 40, 40)
    c.path(star, close=True)
    c.op("add")
    c.render(left=left, top=top)

# No clip box at all, on and off the buffer.
for i, pts in enumerate([star, bowtie, [(-10, -10), (50, 20), (20, 50)], [(-300, 5), (300, 7), (5, 300)],
                         [(-30000, 10), (30000, 12), (30000, 14), (-30000, 16)],
                         [(10, -30000), (12, 30000), (14, 30000), (16, -30000)]]):
    c = Case("noclip_%d" % i)
    c.path(pts, close=True)
    c.op("add")
    c.op("rule", "eo" if i % 2 else "nz")
    c.render()
    c = Case("noclip_stroke_%d" % i)
    c.path(pts, close=i % 2 == 0)
    c.op("stroke", stroke_args(2.0, JOINS[i % 5], CAPS[i % 3]))
    c.render()

# scanline_u keeps x and the length of a span in 16 bits.
c = Case("span_x_wrap")
c.path(rect(40000.25, 5.5, 40010.75, 20.5), close=True)
c.sub(rect(65530.5, 22.5, 65560.5, 30.5), close=True)
c.sub(rect(-40010.75, 5.5, -40000.25, 20.5), close=True)
c.op("add")
c.render()
c = Case("span_len_wrap")
c.path(rect(-10.5, 5.5, 70000.25, 9.5), close=True)
c.sub(rect(3.5, 12.5, 32780.5, 15.5), close=True)
c.sub(rect(3.5, 18.5, 65550.5, 20.5), close=True)
c.op("add")
c.render()
c = Case("span_len_wrap_clip")
c.clip(0, 0, 70000, 40)
c.path(rect(-10.5, 5.5, 70000.25, 9.5), close=True)
c.op("add")
c.render()

# ---------------------------------------------------------------- raw lines

def raw(c, pts, close=True):
    for i, (x, y) in enumerate(pts):
        c.op("mv" if i == 0 else "ln", int(x), int(y))
    if close:
        c.op("cl")


IMAX = 2147483647
IMIN = -2147483648
raw_shapes = [
    [(0, 0), (40 * 256, 0), (40 * 256, 40 * 256), (0, 40 * 256)],
    [(1, 1), (10239, 3), (10237, 10239), (3, 10237)],
    [(-5000000, 1280), (5000000, 1536), (5000000, 7680), (-5000000, 7424)],
    [(-4194304, 1280), (4194304, 1536), (4194303, 7680), (-4194305, 7424)],
    [(1280, -3000000), (1536, 3000000), (7680, 3000000), (7424, -3000000)],
    [(IMIN, 2560), (IMAX, 2560), (IMAX, 7680), (IMIN, 7680)],
    [(IMIN, 2560), (0, 5120), (IMAX, 7680)],
    [(-1073741824, 2560), (1073741823, 2570), (1073741823, 7680), (-1073741824, 7670)],
    [(-1073741825, 2560), (1073741824, 2570), (0, 7680)],
    [(IMAX, 2560), (IMAX, 7680), (IMAX - 2560, 5000)],
    [(IMIN, 2560), (IMIN, 7680), (IMIN + 2560, 5000)],
    [(2560, 2560), (2560, 2560), (2560, 2560)],
    [(2560, 2560), (7680, 2560)],
    [(2560, 2560), (2560, 7680)],
    [(2561, 2563), (2567, 2569), (2562, 2570)],
    [(2560, 2560), (2816, 2560), (2816, 2816), (2560, 2816)],
    [(255, 255), (256, 256), (255, 257)],
    [(-1, -1), (-1, 10000), (10000, -1)],
    [(-257, -255), (9999, -513), (5120, 9999)],
    [(5120, IMIN), (7680, IMIN), (6400, IMIN + 5000)],
    [(5120, IMAX), (7680, IMAX), (6400, IMAX - 5000)],
]
for i, pts in enumerate(raw_shapes):
    for clipped in (True, False):
        c = Case("raw_%02d_%s" % (i, "clip" if clipped else "open"))
        if clipped:
            c.clip(0, 0, 40, 40)
        raw(c, pts)
        c.op("rule", "eo" if i % 2 else "nz")
        c.render()
        c.op("hit", 20, 20)
        c.op("hit", 0, 6)
        c.op("hit", -1, 12)

# Lines whose ends are a whole coordinate range apart, clipped: the clip
# arithmetic is done in floats and saturates.
for i, pts in enumerate([
        [(IMIN, IMIN), (IMAX, IMAX), (IMIN, IMAX)],
        [(IMIN, IMAX), (IMAX, IMIN), (IMAX, IMAX)],
        [(IMIN, 5120), (IMAX, 5121), (IMAX, IMAX), (IMIN, IMAX)],
        [(5120, IMIN), (5121, IMAX), (IMIN, 0)],
        [(IMAX, IMAX), (IMIN, IMIN), (5120, 0)],
        [(0, 0), (IMAX, 1), (IMAX, IMAX), (1, IMAX)],
        [(IMIN, IMIN), (IMIN, IMAX), (IMAX, IMAX), (IMAX, IMIN)],
]):
    c = Case("raw_extreme_%d" % i)
    c.clip(0, 0, 40, 40)
    raw(c, pts)
    c.render()

# Without a clip box such lines fail the overflow checks of render_line and
# render_hline, or are split in the middle.
for i, pts in enumerate([
        [(IMIN, 2560), (IMAX, 2600), (0, 7000)],
        [(-2000000000, 2560), (2000000000, 2600), (0, 7000)],
        [(IMIN, 2560), (IMAX, 2560), (0, 2700)],
        [(2560, 2560), (IMAX, 2561), (IMAX, 2815), (2560, 2814)],
        [(IMIN, 2561), (2560, 2560), (2560, 2814), (IMIN, 2815)],
]):
    c = Case("raw_overflow_%d" % i)
    raw(c, pts)
    c.render()

# Long lines in both directions without a clip box: they are split in the
# middle again and again, and fill the rasterizer up to its limit of cells.
for i, pts in enumerate([
        [(0, 0), (IMAX, IMAX), (0, IMAX)],
        [(IMIN, IMIN), (IMAX, IMAX), (IMIN, IMAX)],
        [(-1000000000, -900000000), (1000000000, 800000000), (-5000, 700000000)],
        [(0, 0), (100000000, 30000000), (2560, 20000000)],
        [(5120, -40000000), (7680, 40000000), (-30000000, 2560)],
]):
    c = Case("raw_diag_%d" % i)
    raw(c, pts)
    c.op("rule", "eo" if i % 2 else "nz")
    c.render(smooth=i != 2)
    c.op("hit", 5, 5)

# add_vertex with every kind of command, on the rasterizer itself.
c = Case("ras_add_vertex")
c.clip(0, 0, 40, 40)
c.op("av", 5.5, 5.5, 1).op("av", 30.5, 6.5, 2).op("av", 20.5, 30.5, 4).op("av", 0.0, 0.0, 0x4F)
c.op("av", 10.5, 20.5, 1).op("av", 35.5, 21.5, 0x82).op("av", 25.5, 38.5, 3).op("av", 0.0, 0.0, 0x0F)
c.op("av", 2.5, 30.5, 2).op("av", 0.0, 0.0, 0x6F).op("av", 1.0, 1.0, 0)
c.render()

# ---------------------------------------------------------------- reuse

# A rasterizer used again: reset, the reset a move_to makes after a sweep,
# and lines added after a sweep without one.
c = Case("reuse_reset")
c.clip(0, 0, 40, 40)
c.path(star, close=True)
c.op("add")
c.render(v=200, a=255)
c.op("rreset")
c.path(square, close=True)
c.op("add")
c.render(v=90, a=128)
c = Case("reuse_move_to")
c.clip(0, 0, 40, 40)
c.path(star, close=True)
c.op("add")
c.render(v=200, a=255)
c.path(square, close=True)
c.op("add")
c.render(v=90, a=128)
c = Case("reuse_move_to_noclip")
c.path(star, close=True)
c.op("add")
c.render(v=200, a=255)
c.path(square, close=True)
c.op("add")
c.render(v=90, a=128)
c = Case("reuse_line_after_sweep")
c.op("mv", 1280, 1280).op("ln", 7680, 1536).op("ln", 5120, 7680)
c.render(v=200, a=255)
c.op("ln", 9000, 9000).op("ln", 1280, 9500).op("cl")
c.render(v=90, a=128)
c = Case("reuse_line_after_sweep_clip")
c.clip(0, 0, 40, 40)
c.op("mv", 1280, 1280).op("ln", 7680, 1536).op("ln", 5120, 7680)
c.render(v=200, a=255)
c.op("ln", 9000, 9000).op("ln", 1280, 9500).op("cl")
c.render(v=90, a=128)
c = Case("reuse_rule_between")
c.clip(0, 0, 40, 40)
c.path(star, close=True)
c.op("add")
c.op("rule", "eo")
c.render(v=255, a=100)
c.op("rule", "nz")
c.render(v=40, a=100)
c = Case("reuse_clip_change")
c.clip(0, 0, 40, 40)
c.path(star, close=True)
c.op("add")
c.clip(10, 10, 30, 30)
c.path(square, close=True)
c.op("add")
c.render()
c = Case("two_paths_one_sweep")
c.clip(0, 0, 40, 40)
c.path(star, close=True)
c.op("add")
c.path(square, close=True)
c.op("stroke", stroke_args(3.0, "round", "round"))
c.path(triangle, close=True)
c.op("dstroke", dash_args(0.0, [3, 2]), stroke_args(1.0))
c.render()

# ---------------------------------------------------------------- blending

for i, (v, a, fill, flip) in enumerate([(255, 255, 0, 0), (0, 255, 255, 0), (128, 255, 30, 0),
                                        (255, 128, 0, 0), (255, 1, 0, 0), (255, 0, 77, 0),
                                        (0, 128, 255, 0), (17, 200, 240, 0), (255, 254, 0, 0),
                                        (255, 255, 0, 1), (60, 99, 180, 1), (300, 511, 7, 0)]):
    c = Case("blend_%02d" % i, 40, 40, fill, flip)
    c.clip(0, 0, 40, 40)
    circle_ops(c, 20.3, 19.6, 14.2)
    c.op("add")
    c.render(v=v, a=a)
    c.path(star, close=True)
    c.op("add")
    c.render(v=(v * 3 + 50) % 256, a=(a + 90) % 256, smooth=i % 2 == 0)
    c.op("pget", 20, 20)
    c.op("pget", 0, 39)

# renderer_base and pixfmt_gray8 on their own.
c = Case("base_ops", 24, 10, 50, 0)
for x1, y, x2, v, a, cover in [(2, 1, 9, 255, 255, 255), (9, 2, 2, 255, 255, 128), (-5, 3, 30, 200, 100, 255),
                               (30, 4, 40, 255, 255, 255), (-9, 4, -1, 255, 255, 255), (5, -1, 9, 255, 255, 255),
                               (5, 10, 9, 255, 255, 255), (0, 9, 23, 0, 255, 77), (23, 0, 23, 255, 255, 0),
                               (4, 5, 12, 255, 0, 255), (3, 6, 3, 9, 255, 254), (-2147483648, 7, 2147483647, 99, 255, 200),
                               (0, 2147483647, 5, 1, 1, 1), (0, -2147483648, 5, 1, 1, 1)]:
    c.op("bh", x1, y, x2, v, a, cover)
for x, y, v, a, covers in [(1, 0, 255, 255, [0, 1, 127, 128, 254, 255]), (-3, 8, 255, 255, [255] * 8),
                           (20, 8, 255, 200, [255, 200, 150, 100, 50, 25, 12, 6]), (-10, 5, 255, 255, [255] * 5),
                           (24, 5, 255, 255, [255] * 5), (23, 3, 0, 255, [255]), (0, -1, 255, 255, [255]),
                           (0, 10, 255, 255, [255]), (-2, 6, 10, 128, [255] * 30), (15, 7, 255, 0, [255] * 4)]:
    c.op("bs", x, y, v, a, len(covers), *covers)
c = Case("pixf_ops", 24, 10, 100, 0)
c.op("pcp", 0, 0, 255, 255).op("pcp", 23, 9, 7, 0).op("pbp", 1, 1, 255, 255, 255)
c.op("pbp", 2, 1, 255, 255, 128).op("pbp", 3, 1, 0, 128, 255).op("pbp", 4, 1, 255, 0, 255)
c.op("pbp", 5, 1, 30, 255, 0).op("pch", 2, 3, 20, 200, 255).op("pch", 23, 4, 1, 1, 1)
c.op("pbh", 0, 5, 24, 255, 255, 255).op("pbh", 3, 6, 10, 255, 128, 255).op("pbh", 3, 7, 10, 0, 255, 128)
c.op("pbh", 3, 8, 10, 255, 0, 255).op("pbs", 0, 9, 255, 255, 6, 0, 1, 127, 128, 254, 255)
c.op("pbs", 10, 9, 20, 77, 4, 255, 254, 3, 0).op("pbs", 16, 9, 250, 0, 3, 255, 255, 255)
for x, y in [(0, 0), (23, 9), (2, 1), (3, 6), (12, 9)]:
    c.op("pget", x, y)
c = Case("pixf_ops_flip", 24, 10, 100, 1)
c.op("pcp", 0, 0, 255, 255).op("pch", 2, 3, 20, 200, 255).op("pbh", 3, 8, 10, 255, 77, 255)
c.op("pbs", 0, 9, 255, 255, 6, 0, 1, 127, 128, 254, 255)
c.op("bh", -5, 1, 30, 200, 100, 255).op("bs", -3, 2, 255, 255, 8, 255, 255, 255, 255, 255, 255, 255, 255)
for x, y in [(0, 0), (23, 9), (5, 3)]:
    c.op("pget", x, y)

# renderer_scanline_aa with a span generator.
for i, smooth in enumerate(["smooth", "nosmooth"]):
    c = Case("rensl_%d" % i, 40, 40, 20, 0)
    c.clip(0, 0, 40, 40)
    c.path(star, close=True)
    c.sub([(-5, 3.5), (45, 4.5), (45, 6.5), (-5, 5.5)], close=True)
    c.op("add")
    c.op("rensl", smooth)
c = Case("rensl_empty", 40, 40, 20, 0)
c.op("rensl", "smooth")
c = Case("rensl_noclip", 40, 40, 20, 0)
c.path([(-30, -30), (70, 20), (20, 70)], close=True)
c.op("add")
c.op("rensl", "smooth")

# ---------------------------------------------------------------- hit tests

for i, pts in enumerate([star, bowtie, square]):
    for rule in ("nz", "eo"):
        c = Case("hit_%d_%s" % (i, rule))
        c.clip(0, 0, 40, 40)
        c.path(pts, close=True)
        c.op("add")
        c.op("rule", rule)
        for y in range(-2, 43, 3):
            for x in range(-2, 43, 3):
                c.op("hit", x, y)
        c.render()

# ---------------------------------------------------------------- clip_liang_barsky

c = Case("liang_barsky_int", 1, 1)
boxes = [(0, 0, 10240, 10240), (2560, 2048, 7936, 8448), (5, 5, 5, 5), (0, 0, IMAX, IMAX),
         (IMIN, IMIN, IMAX, IMAX), (-100, -100, 100, 100)]
for box in boxes:
    for _ in range(40):
        lim = rng.choice([200, 12000, 12000, 100000, IMAX])
        c.op("clipi", rng.randint(-lim, lim), rng.randint(-lim, lim), rng.randint(-lim, lim),
             rng.randint(-lim, lim), *box)
    for x1, y1, x2, y2 in [(0, 0, 0, 0), (box[0], box[1], box[2], box[3]), (box[2], box[3], box[0], box[1]),
                           (box[0], box[1], box[0], box[3]), (box[0], box[3], box[2], box[3]),
                           (IMIN, IMIN, IMAX, IMAX), (IMAX, IMIN, IMIN, IMAX), (IMIN, 50, IMAX, 50),
                           (50, IMAX, 50, IMIN), (box[0] - 1, box[1] - 1, box[2], box[3]),
                           (box[0], box[1], box[0], box[1]), (IMAX, IMAX, IMAX, IMAX), (IMIN, 0, IMIN, 0)]:
        c.op("clipi", max(IMIN, min(IMAX, x1)), max(IMIN, min(IMAX, y1)), max(IMIN, min(IMAX, x2)),
             max(IMIN, min(IMAX, y2)), *box)
c = Case("liang_barsky_float", 1, 1)
fboxes = [(0, 0, 100, 100), (10.5, 20.25, 70.75, 90.125), (0, 0, 0, 0), (-1e30, -1e30, 1e30, 1e30),
          (0, 0, 3.4e38, 3.4e38), (0, 0, float("inf"), float("inf"))]
specials = [0.0, -0.0, 1e-40, 3.4e38, -3.4e38, float("inf"), float("-inf"), float("nan"), 50.0, 100.0]
for box in fboxes:
    for _ in range(30):
        lim = rng.choice([150.0, 150.0, 1e6, 1e30])
        c.op("clipf", FS([rng.uniform(-lim, lim) for _ in range(4)]), FS(box))
    for _ in range(30):
        c.op("clipf", FS([rng.choice(specials) for _ in range(4)]), FS(box))

# ---------------------------------------------------------------- limits

# More cells than the rasterizer takes (1024 blocks of 4096): the rest is
# dropped, and once the limit was reached a rasterizer takes none after a
# reset either. A cell is only kept when the line changes its cover, so the
# lines are steep: each crosses 4000 scanlines.
for name, count in (("cell_limit", 1100), ("cell_limit_below", 1000)):
    c = Case(name)
    c.op("mv", 0, 0)
    for k in range(count):
        c.op("ln", (k + 1) * 2 * 256, 4000 * 256 if k % 2 == 0 else 0)
    c.op("cl")
    c.render()
    c.op("hit", 20, 20)
    c.op("rreset")
    c.path(star, close=True)
    c.op("add")
    c.render()

with open(sys.argv[1], "w") as f:
    f.write("# Cases for the AGG reference comparison; written by gen_cases.py.\n")
    for c in cases:
        f.write("\n".join(c.lines))
        f.write("\nend\n")
names = [c.name for c in cases]
assert len(names) == len(set(names)), "duplicate case names"
print("%d cases" % len(cases))
